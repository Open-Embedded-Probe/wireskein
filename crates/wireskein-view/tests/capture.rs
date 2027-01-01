//! The capture panel's model driven only by commands, against the demo device (no hardware; never an OEP probe):
//! list → open → the form fitted to the caps → its problems on their fields → capture → the result opened → a loss
//! shown; a device that keeps its samples in memory, a stall within the budget, a firmware not there, a stop,
//! presets, saving, repeating the last.

use wireskein_capture::driver::Stage;
use wireskein_view::capture::{CaptureCmd as K, CaptureMode, Field, Length, RunState, TaskKind, Trigger};
use wireskein_view::command::Command;
use wireskein_view::overview::SpanKind;
use wireskein_view::{Lang, Outcome, Session};

fn demo() -> wireskein_capture::Registry {
    wireskein_capture::Registry::new().with(Box::new(wireskein_capture::demo::Demo))
}

fn session() -> Session {
    let mut s = Session::new();
    // captures one after another, each let go unsaved (the question is tested in tests/live.rs)
    s.ask_unsaved = false;
    s.set_capture_registry(demo());
    s
}

fn cap(s: &mut Session, c: K) -> Result<(), String> {
    s.apply(Command::Capture(c)).map(|_| ())
}

/// A device opened (its task run here) and the lines D0 and D3 taken as A and B.
fn open(s: &mut Session, source: &str) {
    cap(s, K::OpenDevice(source.into())).unwrap();
    s.step_capture_tasks();
    assert!(s.capture.open_error.is_none(), "{:?}", s.capture.open_error);
    assert_eq!(s.capture.device.as_ref().unwrap().source, source);
}

fn lines_a_b(s: &mut Session) {
    cap(s, K::AllLines(false)).unwrap();
    for (id, name) in [("D0", "A"), ("D3", "B")] {
        cap(
            s,
            K::SetLine {
                id: id.into(),
                on: true,
            },
        )
        .unwrap();
        cap(
            s,
            K::NameLine {
                id: id.into(),
                name: name.into(),
            },
        )
        .unwrap();
    }
}

#[cfg(feature = "native")]
fn scratch(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("wsk-view-cap-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn list_open_form_check_capture_and_a_loss_shown() {
    // nothing known: said, not a panic
    let mut s = Session::new();
    let e = cap(&mut s, K::Refresh).unwrap_err();
    assert!(e.contains("No kind"), "{e}");

    let mut s = session();
    assert_eq!(s.capture.kinds(), ["demo"]);
    cap(&mut s, K::Refresh).unwrap();
    assert!(s.capture.busy_with(TaskKind::List));
    s.step_capture_tasks();
    assert!(s.capture.listed && s.capture.failures.is_empty());
    assert_eq!(s.capture.devices[0].source, "demo:counter");

    // no device yet: the form says so on its device field, and Start is refused there
    let f = s.capture.form(Lang::En);
    assert_eq!(f.problem.unwrap().field, Field::Device);
    assert!(cap(&mut s, K::Start).is_err());
    assert_eq!(s.capture.refused.as_ref().unwrap().field, Field::Device);

    // opened: its facts and caps, the form fitted (its 8 lines by their ids, the first 8 on)
    open(&mut s, "demo:counter?lines=8&chunk=4096");
    let d = s.capture.device.clone().unwrap();
    assert_eq!(d.facts["model"], "demo counter");
    assert_eq!(d.caps.lines.len(), 8);
    let st = &s.capture.settings;
    assert_eq!(st.lines.len(), 8);
    assert_eq!(st.lines.iter().filter(|l| l.on).count(), 8);
    assert_eq!(st.lines[2].name, "D2");
    let f = s.capture.form(Lang::En);
    assert!(f.problem.is_none(), "{:?}", f.problem);
    assert_eq!(f.rate_max, Some(200_000_000));
    assert!(f.rate_free && f.rates.contains(&1_000_000) && f.rates.last() == Some(&200_000_000));
    assert_eq!(f.modes, CaptureMode::ALL);
    // a streaming demo's one-shot has its trigger too (as the web's DemoNow: the demo's form has the trigger's row)
    assert_eq!(f.triggers, ["rise", "fall", "high", "low"]);
    assert!(f.max_samples.is_none());

    // each problem on its field, the device's reasons as it gives them
    lines_a_b(&mut s);
    let problem = |s: &Session| s.capture.check(Lang::En).unwrap_err();
    cap(&mut s, K::SetRate(300_000_000)).unwrap();
    let p = problem(&s);
    assert_eq!(p.field, Field::Rate);
    assert!(p.text.contains("200000000 Hz at most"), "{}", p.text);
    cap(&mut s, K::SetRate(1_000_000)).unwrap();
    cap(&mut s, K::SetThreshold(Some(7.0))).unwrap();
    assert_eq!(problem(&s).field, Field::Threshold);
    cap(&mut s, K::SetThreshold(Some(3.3))).unwrap();
    cap(
        &mut s,
        K::SetTrigger(Some(Trigger {
            line: "D0".into(),
            kind: "both".into(),
        })),
    )
    .unwrap();
    let p = problem(&s);
    assert_eq!(p.field, Field::Trigger);
    assert!(p.text.contains("takes rise, fall, high, low"), "{}", p.text);
    cap(&mut s, K::SetTrigger(None)).unwrap();
    cap(
        &mut s,
        K::NameLine {
            id: "D3".into(),
            name: "A".into(),
        },
    )
    .unwrap();
    assert_eq!(problem(&s).field, Field::Lines);
    cap(
        &mut s,
        K::NameLine {
            id: "D3".into(),
            name: "B".into(),
        },
    )
    .unwrap();
    cap(&mut s, K::AllLines(false)).unwrap();
    let p = problem(&s);
    assert_eq!((p.field, p.text.as_str()), (Field::Lines, "Choose at least one line"));
    lines_a_b(&mut s);
    cap(&mut s, K::SetMode(CaptureMode::Repeat)).unwrap();
    cap(&mut s, K::SetSegments(0)).unwrap();
    assert_eq!(problem(&s).field, Field::Segments);
    cap(&mut s, K::SetMode(CaptureMode::OneShot)).unwrap();
    cap(&mut s, K::SetLength(Length::Samples(0))).unwrap();
    assert_eq!(problem(&s).field, Field::Length);
    // in Japanese, the form's own checks
    cap(&mut s, K::SetLength(Length::Samples(100_000))).unwrap();
    cap(&mut s, K::SetRate(0)).unwrap();
    assert_eq!(
        s.capture.check(Lang::Ja).unwrap_err().text,
        "サンプリングレートを指定してください"
    );
    cap(&mut s, K::SetRate(1_000_000)).unwrap();

    // a one-shot: taken, opened as the recording, nothing lost
    assert!(s.capture.form(Lang::En).problem.is_none());
    cap(&mut s, K::Start).unwrap();
    assert!(s.capture.capturing());
    assert_eq!(s.capture.run.as_ref().unwrap().state, RunState::Queued);
    assert!(cap(&mut s, K::Start).unwrap_err().contains("running"));
    assert!(s.step_capture_tasks());
    let r = s.capture.run.as_ref().unwrap();
    assert_eq!(r.state, RunState::Done { lost: 0 });
    let doc = s.doc.as_ref().unwrap();
    assert_eq!(
        doc.lines.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(),
        ["A", "B"]
    );
    assert_eq!(doc.n_ticks, 100_000);
    assert_eq!(doc.tick_hz, 1e6);
    assert!(!doc.failed());
    assert_eq!(doc.meta["source"], "demo:counter?lines=8&chunk=4096");
    // D3 is a square wave of 16 samples: its first changes at 8 and 16
    assert_eq!(&doc.io_lines[1].edges[..2], &[8, 16]);
    let p = s.capture.progress().unwrap();
    assert_eq!(p.fraction, Some(1.0));
    assert_eq!(p.losses, 0);
    assert!(p.bytes > 0 && p.budget > 0);

    // a stream through a device that drops chunk 3: the loss stops it, what came is kept and the recording is a
    // failure (the panel and the minimap show it)
    open(&mut s, "demo:counter?lines=8&chunk=4096&drop=3");
    assert_eq!(s.capture.settings.lines[3].name, "B", "names kept for the same ids");
    cap(&mut s, K::SetMode(CaptureMode::Stream)).unwrap();
    assert_eq!(s.capture.settings.length, Length::Seconds(0.1));
    cap(&mut s, K::SetLength(Length::Seconds(0.5))).unwrap();
    cap(&mut s, K::Start).unwrap();
    s.step_capture_tasks();
    let r = s.capture.run.as_ref().unwrap();
    assert_eq!(r.state, RunState::Done { lost: 1 });
    assert!(r.losses[0].stopped, "{:?}", r.losses);
    assert_eq!(s.capture.progress().unwrap().losses, 1);
    let doc = s.doc.as_ref().unwrap();
    assert!(doc.failed());
    assert_eq!(doc.n_ticks, 3 * 4096);
    let strip = s.part_strip(400.0).unwrap();
    assert!(
        strip.spans.iter().any(|x| matches!(x.kind, SpanKind::Loss { .. })),
        "the loss is on the minimap's strip"
    );
}

#[test]
fn a_memory_device_its_trigger_and_what_it_refuses() {
    let mut s = session();
    open(&mut s, "demo:?type=memory&lines=8&read=20M&chunk=8192");
    // a mode it does not have is fitted away; its memory and trigger are offered
    cap(&mut s, K::SetMode(CaptureMode::Stream)).unwrap();
    assert_eq!(s.capture.check(Lang::En).unwrap_err().field, Field::Mode);
    cap(&mut s, K::SetMode(CaptureMode::OneShot)).unwrap();
    lines_a_b(&mut s);
    let f = s.capture.form(Lang::En);
    assert_eq!(f.modes, [CaptureMode::OneShot, CaptureMode::Repeat]);
    assert!(f.triggers.contains(&"fall".to_string()) && f.pretrigger);
    assert_eq!(f.max_samples, Some(64 << 20));
    cap(&mut s, K::SetLength(Length::Samples(70_000_000))).unwrap();
    let p = s.capture.check(Lang::En).unwrap_err();
    assert_eq!(p.field, Field::Length);
    assert!(p.text.contains("keeps 67108864 at most"), "{}", p.text);
    // a pretrigger without a trigger, a trigger on a line not taken
    cap(&mut s, K::SetLength(Length::Samples(50_000))).unwrap();
    cap(&mut s, K::SetPretrigger(10)).unwrap();
    assert_eq!(s.capture.check(Lang::En).unwrap_err().field, Field::Pretrigger);
    cap(
        &mut s,
        K::SetTrigger(Some(Trigger {
            line: "D4".into(),
            kind: "fall".into(),
        })),
    )
    .unwrap();
    assert_eq!(s.capture.check(Lang::En).unwrap_err().field, Field::Trigger);
    cap(
        &mut s,
        K::SetLine {
            id: "D4".into(),
            on: true,
        },
    )
    .unwrap();
    cap(&mut s, K::Start).unwrap();
    s.step_capture_tasks();
    assert_eq!(s.capture.run.as_ref().unwrap().state, RunState::Done { lost: 0 });
    let p = s.capture.progress().unwrap();
    assert_eq!(p.stage, Some(Stage::Reading), "read out last");
    assert_eq!(p.of_bytes, Some(50_000));
    let doc = s.doc.as_ref().unwrap();
    assert_eq!(doc.n_ticks, 50_000);
    assert_eq!(doc.meta["trigger_sample"], 10);
    // D4 falls at the trigger's sample (10)
    let d4 = doc.line_index("D4").unwrap();
    assert!(doc.io_lines[d4].edges.contains(&10));
}

#[test]
fn a_stall_within_the_budget_loses_nothing_and_its_backlog_is_shown() {
    let mut s = session();
    // the spool held until 1 MiB waits behind it (an event, not a time: the same on a busy host)
    open(&mut s, "demo:?lines=8&chunk=16384&stall=backlog:1048576&budget=64");
    lines_a_b(&mut s);
    cap(&mut s, K::SetMode(CaptureMode::Stream)).unwrap();
    cap(&mut s, K::SetRate(4_000_000)).unwrap();
    cap(&mut s, K::SetLength(Length::Seconds(0.6))).unwrap();
    cap(&mut s, K::Start).unwrap();
    s.step_capture_tasks();
    assert_eq!(s.capture.run.as_ref().unwrap().state, RunState::Done { lost: 0 });
    let doc = s.doc.as_ref().unwrap();
    assert!(!doc.failed());
    let flow = &doc.meta["probe"]["link"]["flow"];
    assert!(flow["backlog_max"].as_u64().unwrap() >= 1 << 20, "{flow}");
}

#[test]
fn a_firmware_not_there_is_said_on_opening() {
    let mut s = session();
    cap(&mut s, K::OpenDevice("demo:?firmware=wsk-view-test-absent.bin".into())).unwrap();
    s.step_capture_tasks();
    let e = s.capture.open_error.clone().unwrap();
    assert!(
        e.contains("wsk-view-test-absent.bin") && e.contains("WIRESKEIN_FIRMWARE_DEMO"),
        "{e}"
    );
    assert!(s.capture.device.is_none());
    assert_eq!(s.capture.form(Lang::En).problem.unwrap().field, Field::Device);
    // a source that is no source
    assert!(cap(&mut s, K::OpenDevice("nothing".into())).is_err());
    cap(&mut s, K::OpenDevice("nope:x".into())).unwrap();
    s.step_capture_tasks();
    assert!(s.capture.open_error.as_ref().unwrap().contains("unknown source 'nope'"));
}

#[test]
fn trigger_now_for_a_capture_waiting_on_its_trigger() {
    let mut s = session();
    // a memory device at 1 kHz whose trigger (D20's first rise, 2^20 samples in) would come after 17 minutes
    open(&mut s, "demo:?type=memory&lines=24");
    cap(&mut s, K::AllLines(false)).unwrap();
    cap(
        &mut s,
        K::SetLine {
            id: "D20".into(),
            on: true,
        },
    )
    .unwrap();
    cap(&mut s, K::SetRate(1_000)).unwrap();
    cap(&mut s, K::SetLength(Length::Samples(20))).unwrap();
    assert!(!s.capture.can_force(), "nothing running");
    assert!(cap(&mut s, K::ForceTrigger).is_err());
    cap(
        &mut s,
        K::SetTrigger(Some(Trigger {
            line: "D20".into(),
            kind: "rise".into(),
        })),
    )
    .unwrap();
    cap(&mut s, K::Start).unwrap();
    let mut t = s.take_capture_task().unwrap();
    assert!(s.capture.can_force());
    assert!(matches!(
        s.command_for("capture.force"),
        Some(Command::Capture(K::ForceTrigger))
    ));
    let th = std::thread::spawn(move || {
        t.run();
        t
    });
    std::thread::sleep(std::time::Duration::from_millis(100));
    cap(&mut s, K::ForceTrigger).unwrap();
    let t = th.join().unwrap();
    assert!(s.finish_capture_task(t));
    assert_eq!(s.capture.run.as_ref().unwrap().state, RunState::Done { lost: 0 });
    let doc = s.doc.as_ref().unwrap();
    assert_eq!(doc.n_ticks, 20);
    // taken from where it had got to (about 100 samples in), not the trigger's
    let start = doc.meta["counter_start"].as_u64().unwrap();
    assert!((50..2000).contains(&start), "{start}");
}

#[test]
fn a_stream_stopped_ends_complete_and_is_opened() {
    let mut s = session();
    open(&mut s, "demo:?lines=8");
    lines_a_b(&mut s);
    cap(&mut s, K::SetMode(CaptureMode::Stream)).unwrap();
    cap(&mut s, K::SetLength(Length::Seconds(30.0))).unwrap();
    cap(&mut s, K::Start).unwrap();
    // the frontend's thread runs it; the panel stops it
    let mut t = s.take_capture_task().unwrap();
    assert_eq!(t.kind(), TaskKind::Capture);
    assert_eq!(s.capture.run.as_ref().unwrap().state, RunState::Running);
    let th = std::thread::spawn(move || {
        t.run();
        t
    });
    let t0 = std::time::Instant::now();
    while s.capture.progress().unwrap().stage.is_none() && t0.elapsed().as_secs() < 10 {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let p = s.capture.progress().unwrap();
    assert_eq!(p.stage, Some(Stage::Taking));
    assert!(p.fraction.is_some_and(|f| f < 0.5), "{p:?}");
    cap(&mut s, K::Stop).unwrap();
    assert!(s.capture.run.as_ref().unwrap().stopping);
    let t = th.join().unwrap();
    assert!(t0.elapsed().as_secs() < 10);
    assert!(s.finish_capture_task(t));
    assert_eq!(s.capture.run.as_ref().unwrap().state, RunState::Done { lost: 0 });
    assert!(!s.doc.as_ref().unwrap().failed());
}

#[test]
fn a_software_trigger_from_the_form_and_the_pattern_search() {
    use wireskein_view::capture::{SoftForm, SoftWhat};
    use wireskein_view::pattern::{Edge, Level, PatternCmd};
    let mut s = session();
    open(&mut s, "demo:?lines=8");
    lines_a_b(&mut s);
    // a one-shot has none to choose; a stream from a device that streams has
    cap(&mut s, K::SetMode(CaptureMode::OneShot)).unwrap();
    assert!(!s.capture.form(Lang::En).soft);
    cap(&mut s, K::SetMode(CaptureMode::Stream)).unwrap();
    assert!(s.capture.form(Lang::En).soft);
    // the pattern's pieces as the pattern panel's: B (D3) rising while A (D0) is low, first at sample 8
    let term = |line: &str, level, edge| {
        K::SoftPattern(PatternCmd::Term {
            line: line.into(),
            level,
            edge,
        })
    };
    cap(&mut s, term("B", Level::X, Edge::Rising)).unwrap();
    cap(&mut s, term("A", Level::Low, Edge::None)).unwrap();
    assert!(cap(&mut s, K::SoftPattern(PatternCmd::Run)).is_err());
    let mut f = *s.capture.settings.soft.clone().unwrap();
    assert_eq!(f.what.spec(), "A=0,B=rise");
    f.pre = Length::Samples(4);
    f.post = Length::Samples(20);
    f.count = 2;
    cap(&mut s, K::SetSoft(Some(f.clone()))).unwrap();
    // the length the longest it runs; 0 is until the windows are taken
    cap(&mut s, K::SetLength(Length::Seconds(0.0))).unwrap();
    let req = s.capture.check(Lang::En).unwrap();
    assert!(req.duration_s.is_none() && req.soft_trigger.as_ref().unwrap().count == Some(2));
    // a line not captured: the problem on the trigger's field
    let mut bad = f.clone();
    bad.what = SoftWhat::Spec("C=rise".into());
    cap(&mut s, K::SetSoft(Some(bad))).unwrap();
    let p = s.capture.check(Lang::En).unwrap_err();
    assert_eq!(p.field, Field::Trigger);
    assert!(p.text.contains("no line C"), "{}", p.text);
    cap(&mut s, K::SetSoft(Some(f))).unwrap();
    cap(&mut s, K::Start).unwrap();
    s.step_capture_tasks();
    assert_eq!(s.capture.run.as_ref().unwrap().state, RunState::Done { lost: 0 });
    // two segments around 8 and 40 (the next after the first window's end at 28), each its trigger 4 in
    let d = s.doc.as_ref().unwrap();
    assert_eq!(d.layout, "segments");
    let parts: Vec<(Option<i64>, i64, Option<i64>)> =
        d.parts.iter().map(|p| (p.tick0, p.ticks, p.trigger_tick)).collect();
    assert_eq!(parts, vec![(Some(4), 24, Some(4)), (Some(36), 24, Some(4))]);

    // the pattern search's pattern taken as it is (lines by name), its stages too
    let pc = |s: &mut Session, c: PatternCmd| s.apply(Command::Pattern(c)).map(|_| ()).unwrap();
    pc(&mut s, PatternCmd::Clear);
    pc(
        &mut s,
        PatternCmd::Term {
            line: "A".into(),
            level: Level::X,
            edge: Edge::Falling,
        },
    );
    pc(&mut s, PatternCmd::AddStage);
    pc(
        &mut s,
        PatternCmd::StageTerm {
            stage: 0,
            line: "B".into(),
            level: Level::High,
            edge: Edge::None,
        },
    );
    cap(&mut s, K::SoftFromPattern).unwrap();
    let f: SoftForm = *s.capture.settings.soft.clone().unwrap();
    assert_eq!(f.what.spec(), "A=fall; B=1");
    assert_eq!((f.pre, f.count), (Length::Samples(4), 2), "the window kept");
    // a stage's time after the stage before, set in the panel (its field), and taken away again
    cap(
        &mut s,
        K::SoftPattern(PatternCmd::StageWithin {
            stage: 0,
            within: Some(4e-6),
        }),
    )
    .unwrap();
    let spec = s.capture.settings.soft.as_ref().unwrap().what.spec();
    assert_eq!(spec, "A=fall; B=1,within=4us");
    assert!(wireskein_capture::soft::SoftTrigger::parse(&spec).is_ok());
    cap(
        &mut s,
        K::SoftPattern(PatternCmd::StageWithin { stage: 0, within: None }),
    )
    .unwrap();
    assert_eq!(s.capture.settings.soft.as_ref().unwrap().what.spec(), "A=fall; B=1");
    assert!(
        cap(
            &mut s,
            K::SoftPattern(PatternCmd::StageWithin { stage: 5, within: None })
        )
        .is_err()
    );
    let f: SoftForm = *s.capture.settings.soft.clone().unwrap();
    // the form's JSON as a frontend or the automation API sends it
    let j = serde_json::to_string(&K::SetSoft(Some(f.clone()))).unwrap();
    assert_eq!(serde_json::from_str::<K>(&j).unwrap(), K::SetSoft(Some(f)));
    // none asked of the pattern search: said
    pc(&mut s, PatternCmd::Clear);
    assert!(
        cap(&mut s, K::SoftFromPattern)
            .unwrap_err()
            .contains("asks for nothing")
    );
}

#[test]
fn a_ring_keeps_the_last_of_its_length_when_stopped() {
    let mut s = session();
    // a device that keeps its samples in memory has no ring (no stream to keep it over)
    open(&mut s, "demo:?type=memory&lines=8");
    assert!(!s.capture.form(Lang::En).modes.contains(&CaptureMode::Ring));
    open(&mut s, "demo:?lines=8");
    lines_a_b(&mut s);
    assert!(s.capture.form(Lang::En).modes.contains(&CaptureMode::Ring));
    cap(&mut s, K::SetRate(1_000_000)).unwrap();
    cap(&mut s, K::SetMode(CaptureMode::Ring)).unwrap();
    cap(&mut s, K::SetLength(Length::Seconds(0.002))).unwrap();
    // no software trigger of its own: the ring is one (until stopped, its window at the end)
    assert!(!s.capture.form(Lang::En).soft);
    let req = s.capture.check(Lang::En).unwrap();
    assert!(req.duration_s.is_none() && req.samples == 0);
    let t = req.soft_trigger.as_ref().unwrap();
    assert_eq!(t.condition.to_spec(), "end");
    assert_eq!(t.pre, wireskein_capture::soft::Len::Samples(2000));
    cap(&mut s, K::SetLength(Length::Seconds(0.0))).unwrap();
    assert_eq!(s.capture.check(Lang::En).unwrap_err().field, Field::Length);
    cap(&mut s, K::SetLength(Length::Seconds(0.002))).unwrap();
    cap(&mut s, K::Start).unwrap();
    let mut t = s.take_capture_task().unwrap();
    let th = std::thread::spawn(move || {
        t.run();
        t
    });
    let t0 = std::time::Instant::now();
    while s.capture.progress().unwrap().stage.is_none() && t0.elapsed().as_secs() < 10 {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    std::thread::sleep(std::time::Duration::from_millis(100));
    // the stream shown while it runs, as a stream's (more of it than the ring keeps)
    let t0 = std::time::Instant::now();
    while s.doc.as_ref().is_none_or(|d| d.n_ticks <= 20_000) && t0.elapsed().as_secs() < 10 {
        s.pump_live();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let d = s.doc.as_ref().unwrap();
    assert!(
        matches!(d.source, wireskein_view::document::Source::Live { .. }) && d.n_ticks > 20_000,
        "{}",
        d.n_ticks
    );
    // what it would keep if stopped now: its last 2000 ticks, marked on the view
    let n = d.n_ticks;
    assert_eq!(s.ring_kept(), Some((n - 2000, n)));
    let v = s.views[0].id;
    let vp = s.view_by(v).unwrap().vp;
    let (x0, x1) = s.scene(v, 7.0).unwrap().ring_kept.unwrap();
    assert!((x0 - vp.x_of((n - 2000) as f64)).abs() < 0.01 && (x1 - vp.x_of(n as f64)).abs() < 0.01);
    // and on the overview, across its width: its end at the right
    let o = s.overview(1000).unwrap();
    let (x0, x1) = o.ring_kept.unwrap();
    let fit = wireskein_view::Viewport::fit(n, 1000.0);
    assert!(
        (x0 - fit.x_of((n - 2000) as f64)).abs() < 0.01 && (x1 - 1000.0).abs() < 0.01,
        "{x0} {x1}"
    );
    // until stopped: no end of its own, and no trigger to wait for ("trigger now" is not there)
    assert_eq!(s.capture.progress().unwrap().fraction, None);
    assert!(!s.capture.can_force());
    cap(&mut s, K::Stop).unwrap();
    let t = th.join().unwrap();
    assert!(s.finish_capture_task(t));
    assert_eq!(s.capture.run.as_ref().unwrap().state, RunState::Done { lost: 0 });
    // the window kept is the recording now: no mark
    assert_eq!(s.ring_kept(), None);
    assert_eq!(s.overview(1000).unwrap().ring_kept, None);
    // one part: the last 2000 samples, its trigger (the stop) at its end
    let d = s.doc.as_ref().unwrap();
    assert_eq!(d.parts.len(), 1);
    let p = &d.parts[0];
    assert_eq!((p.ticks, p.trigger_tick), (2000, Some(2000)));
    assert!(p.tick0.unwrap() > 2000, "{:?}", p.tick0);
}

/// (feature `native`: saving to a file)
#[cfg(feature = "native")]
#[test]
fn presets_saving_repeating_and_the_commands() {
    use wireskein_view::capture::{Preset, Settings};
    let dir = scratch("save");
    let mut s = session();
    open(&mut s, "demo:?lines=8&pace=fast");
    lines_a_b(&mut s);
    cap(&mut s, K::SetLength(Length::Samples(5000))).unwrap();
    cap(&mut s, K::SavePreset("two lines".into())).unwrap();
    let kept = s.capture.settings.clone();
    cap(&mut s, K::SetRate(2_000_000)).unwrap();
    cap(&mut s, K::LoadPreset("two lines".into())).unwrap();
    // (its rate as it was kept from now on, not chosen again)
    let kept = wireskein_view::capture::Settings {
        rate_auto: false,
        ..kept
    };
    assert_eq!(s.capture.settings, kept);
    assert!(cap(&mut s, K::SavePreset(" ".into())).is_err());
    assert!(cap(&mut s, K::LoadPreset("nope".into())).is_err());
    // as the app keeps them: serde, and put back
    let json = serde_json::to_string(&s.capture.presets).unwrap();
    let back: Vec<Preset> = serde_json::from_str(&json).unwrap();
    let mut s2 = session();
    s2.apply(Command::Capture(K::SetPresets(back))).unwrap();
    // a preset of a device not open opens it
    cap(&mut s2, K::LoadPreset("two lines".into())).unwrap();
    assert!(s2.capture.busy_with(TaskKind::Open));
    s2.step_capture_tasks();
    assert_eq!(
        s2.capture.settings, kept,
        "the preset kept as loaded once its device was opened"
    );
    // as a file: written, read on another machine (one of the same name replaced, the others kept), refused when
    // not one
    let Ok(Outcome::Text { name, text, .. }) = s.apply(Command::Capture(K::ExportPresets)) else {
        panic!("presets as text")
    };
    assert_eq!(name, "wireskein-presets.json");
    let mut s3 = session();
    let other = Preset {
        name: "other".into(),
        settings: Settings::default(),
    };
    let stale = Preset {
        name: "two lines".into(),
        settings: Settings::default(),
    };
    s3.apply(Command::Capture(K::SetPresets(vec![other.clone(), stale])))
        .unwrap();
    s3.apply(Command::Capture(K::ImportPresets(text.clone()))).unwrap();
    assert_eq!(s3.capture.presets.len(), 2);
    assert_eq!(s3.capture.presets[0], other);
    assert_eq!(s3.capture.presets[1].settings.lines, kept.lines);
    assert_eq!(s3.capture.presets[1].settings.rate_hz, kept.rate_hz);
    for bad in ["", "[]", r#"{"presets": []}"#, &text.replace(": 1,", ": 2,")] {
        assert!(
            s3.apply(Command::Capture(K::ImportPresets(bad.into()))).is_err(),
            "{bad}"
        );
    }
    assert_eq!(s3.capture.presets.len(), 2);
    cap(&mut s, K::RemovePreset("two lines".into())).unwrap();
    assert!(s.capture.presets.is_empty());
    // a form as a command: a log replays it
    let c = Command::Capture(K::Set(Settings {
        rate_hz: 500_000,
        ..kept.clone()
    }));
    let c2: Command = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
    s.apply(c2).unwrap();
    assert_eq!(s.capture.settings.rate_hz, 500_000);

    // repeat last: nothing yet, then the last one's settings again
    assert!(cap(&mut s, K::RepeatLast).is_err());
    // F5 starts whether the capture's settings were shown or not (it never shows a panel instead)
    assert_eq!(s.command_for("capture.start"), Some(Command::Capture(K::Start)));
    let f5 = wireskein_view::KeyChord::parse("F5").unwrap();
    s.apply(s.command_for_key(&f5).unwrap()).unwrap();
    s.step_capture_tasks();
    assert_eq!(s.doc.as_ref().unwrap().n_ticks, 5000);
    cap(&mut s, K::SetRate(1_000_000)).unwrap();
    let again = s.command_for("capture.repeat").unwrap();
    s.apply(again).unwrap();
    s.step_capture_tasks();
    assert_eq!(s.capture.settings.rate_hz, 500_000);
    assert_eq!(s.doc.as_ref().unwrap().tick_hz, 500_000.0);

    // in memory, then saved as .wireskein, and markers with it
    s.apply(Command::AddMarker {
        t: Some(100),
        name: Some("here".into()),
    })
    .unwrap();
    let out = dir.join("taken.wireskein");
    cap(
        &mut s,
        K::Save {
            path: out.to_string_lossy().into(),
        },
    )
    .unwrap();
    assert_eq!(s.doc.as_ref().unwrap().title, "taken.wireskein");
    assert_eq!(
        s.capture.run.as_ref().unwrap().saved.as_deref(),
        Some(out.to_str().unwrap())
    );
    let back = wireskein_view::Document::open_path(&out, 0).unwrap();
    assert_eq!(back.n_ticks, 5000);
    assert_eq!(back.markers.len(), 1);
    // a recording from a file is not saved this way
    assert!(
        cap(
            &mut s,
            K::Save {
                path: out.to_string_lossy().into()
            }
        )
        .is_err()
    );

    // written as it ends
    let out2 = dir.join("direct.wireskein");
    cap(&mut s, K::SetSaveTo(out2.to_string_lossy().into())).unwrap();
    cap(&mut s, K::Start).unwrap();
    s.step_capture_tasks();
    assert!(out2.exists());
    assert_eq!(s.doc.as_ref().unwrap().title, "direct.wireskein");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn analog_lines_a_voltage_trigger_and_the_device_s_settings() {
    use serde_json::json;
    let mut s = session();
    // a device without analog lines or settings: the form offers none
    open(&mut s, "demo:counter");
    let f = s.capture.form(Lang::En);
    assert!(f.analog.is_empty() && f.analog_triggers.is_empty() && f.options.is_empty());
    // a memory device with two analog lines: its analog lines (off), its voltage trigger kinds, its settings
    open(&mut s, "demo:?type=memory&pace=fast&analog=2");
    let f = s.capture.form(Lang::En);
    assert_eq!(f.analog, ["A0", "A1"]);
    assert_eq!(f.analog_triggers, ["rise", "fall", "high", "low"]);
    let keys: Vec<&str> = f.options.iter().map(|o| o.key.as_str()).collect();
    assert_eq!(keys, ["analog_rate_hz", "analog_samples", "arm_now", "timeout_s"]);
    assert!(s.capture.settings.analog.iter().all(|l| !l.on));
    lines_a_b(&mut s);
    cap(&mut s, K::SetLength(Length::Samples(2000))).unwrap();
    cap(
        &mut s,
        K::SetAnalog {
            id: "A0".into(),
            on: true,
        },
    )
    .unwrap();
    cap(
        &mut s,
        K::NameAnalog {
            id: "A0".into(),
            name: "VBUS".into(),
        },
    )
    .unwrap();
    assert!(
        cap(
            &mut s,
            K::SetAnalog {
                id: "A9".into(),
                on: true
            }
        )
        .is_err()
    );
    // the same name as a logic line: on the lines
    cap(
        &mut s,
        K::NameAnalog {
            id: "A0".into(),
            name: "A".into(),
        },
    )
    .unwrap();
    assert_eq!(s.capture.form(Lang::En).problem.unwrap().field, Field::Lines);
    cap(
        &mut s,
        K::NameAnalog {
            id: "A0".into(),
            name: "VBUS".into(),
        },
    )
    .unwrap();
    // a trigger on a device's own input: asked of it as that, and refused by one that has none
    let mut own = s.capture.settings.clone();
    own.trigger = Some(Trigger {
        line: "EXT".into(),
        kind: "fall".into(),
    });
    own.trigger_volts = Some(1.5);
    let req = wireskein_view::capture::request_of(&own, None, Lang::En).unwrap();
    assert!(req.external());
    assert_eq!(req.trigger, Some(("EXT".into(), "fall".into())));
    assert_eq!(req.trigger_volts, Some(1.5));
    let caps = &s.capture.device.as_ref().unwrap().caps;
    let why = wireskein_view::capture::request_of(&own, Some(caps), Lang::En).and_then(|r| {
        caps.check_field(&r).map_err(|e| wireskein_view::capture::Problem {
            field: Field::Trigger,
            text: e.reason,
        })
    });
    assert!(why.unwrap_err().text.contains("no external trigger input"));
    // a trigger on it is a voltage crossed: the middle of a 3.3 V signal until one is given; with none, said
    cap(
        &mut s,
        K::SetTrigger(Some(Trigger {
            line: "A0".into(),
            kind: "rise".into(),
        })),
    )
    .unwrap();
    assert_eq!(s.capture.settings.trigger_volts, Some(1.65));
    assert_eq!(s.capture.form(Lang::En).problem, None);
    cap(&mut s, K::SetTriggerVolts(None)).unwrap();
    let p = s.capture.form(Lang::En).problem.unwrap();
    assert_eq!(p.field, Field::Trigger);
    assert!(p.text.contains("volts"), "{}", p.text);
    assert!(s.capture.form(Lang::Ja).problem.unwrap().text.contains("電圧"));
    cap(&mut s, K::SetTriggerVolts(Some(1.65))).unwrap();
    assert_eq!(s.capture.form(Lang::En).problem, None);
    // a setting out of its range: on the settings, with the device's reason
    cap(
        &mut s,
        K::SetOption {
            key: "analog_rate_hz".into(),
            value: Some(json!(5_000_000)),
        },
    )
    .unwrap();
    let p = s.capture.form(Lang::En).problem.unwrap();
    assert_eq!(p.field, Field::Options);
    assert!(p.text.starts_with("analog_rate_hz"), "{}", p.text);
    // the wrong type: the same field
    cap(
        &mut s,
        K::SetOption {
            key: "arm_now".into(),
            value: Some(json!("yes")),
        },
    )
    .unwrap();
    assert_eq!(s.capture.form(Lang::En).problem.unwrap().field, Field::Options);
    cap(
        &mut s,
        K::SetOption {
            key: "arm_now".into(),
            value: None,
        },
    )
    .unwrap();
    cap(
        &mut s,
        K::SetOption {
            key: "analog_rate_hz".into(),
            value: Some(json!(100_000)),
        },
    )
    .unwrap();
    assert_eq!(s.capture.form(Lang::En).problem, None);
    let req = s.capture.check(Lang::En).unwrap();
    assert_eq!(req.analog, [("VBUS".to_string(), "A0".to_string(), None)]);
    assert_eq!((req.trigger_volts, req.analog_rate_hz), (Some(1.65), Some(100_000)));
    // captured: the recording has the analog channel in volts, at its rate
    cap(&mut s, K::Start).unwrap();
    s.step_capture_tasks();
    let d = s.doc.as_ref().expect("the capture opened");
    assert_eq!(d.analog.len(), 1);
    assert_eq!(d.analog[0].name, "VBUS");
    assert!(d.analog[0].max <= 3.31 && d.analog[0].min >= 0.0);
    // its vertical scale: the data's, then as set (one value from 0), refused when not a scale, kept with the layout
    use wireskein_view::scene::LaneContent;
    let scale = |s: &mut Session| {
        s.apply(Command::Resize { width: 500.0 }).unwrap();
        let sc = s.scene(wireskein_view::command::ViewId(1), 7.0).unwrap();
        sc.lanes
            .iter()
            .find_map(|l| match &l.content {
                LaneContent::Analog { min, max, .. } => Some((*min, *max)),
                _ => None,
            })
            .unwrap()
    };
    let (lo, hi) = (d.analog[0].min, d.analog[0].max);
    assert_eq!(scale(&mut s), (lo, hi));
    let set = |s: &mut Session, r: &str| {
        s.apply(Command::SetAnalogRange {
            key: "VBUS".into(),
            range: r.into(),
        })
    };
    set(&mut s, "-1..5").unwrap();
    assert_eq!(scale(&mut s), (-1.0, 5.0));
    set(&mut s, "3.3").unwrap();
    assert_eq!(scale(&mut s), (0.0, 3.3));
    assert_eq!(s.layout.style("VBUS").unwrap().range, Some([0.0, 3.3]));
    assert!(set(&mut s, "2..2").is_err() && set(&mut s, "volts").is_err());
    set(&mut s, "").unwrap();
    assert_eq!(scale(&mut s), (lo, hi));
    // the settings kept with a preset, and fitted to another device: what it does not declare goes
    cap(&mut s, K::SavePreset("analog".into())).unwrap();
    open(&mut s, "demo:counter");
    assert!(s.capture.settings.analog.is_empty() && s.capture.settings.options.is_empty());
    assert_eq!(s.capture.settings.trigger, None);
    assert_eq!(s.capture.settings.trigger_volts, None);
}

/// The demo device's voltages, a device with no logic line: its analog lines are its channels, all taken as it is
/// opened and counted as any device's, a trigger on one a voltage crossed; and what it captures is read from the
/// voltages. The truth is the demo's own scene (wireskein_capture::demo_buses).
#[test]
fn the_demo_s_voltages_are_captured_and_read() {
    use wireskein_view::quick::QuickKind;
    let mut s = session();
    s.set_capture_registry(wireskein_capture::Registry::new().with(Box::new(wireskein_capture::demo_now::DemoNow)));
    open(&mut s, "demo:analog");
    let said = |s: &Session, kind: QuickKind| s.quick().into_iter().find(|q| q.kind == kind).unwrap();
    assert_eq!(said(&s, QuickKind::Channels).value, "4/4");
    cap(&mut s, K::AllLines(false)).unwrap();
    assert_eq!(said(&s, QuickKind::Channels).value, "0/4");
    assert_eq!(s.capture.check(Lang::En).unwrap_err().field, Field::Lines);
    cap(&mut s, K::AllLines(true)).unwrap();
    // each has the marks of the edges the device waits for; pressed, it waits at a voltage
    let trigger = said(&s, QuickKind::Trigger);
    assert!(trigger.enabled);
    let rows: Vec<&str> = trigger.rows.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(rows, ["A0", "A1", "A2", "A3"]);
    let fall = trigger.rows[2].choices.iter().find(|c| c.label == "↓").unwrap();
    cap(&mut s, fall.cmd.clone()).unwrap();
    assert_eq!(s.capture.check(Lang::En).unwrap().trigger_volts, Some(1.65));
    cap(&mut s, K::SetTrigger(None)).unwrap();
    cap(&mut s, K::Start).unwrap();
    s.step_capture_tasks();
    let d = s.doc.as_ref().expect("the capture opened");
    assert_eq!(d.analog.len(), 4);
    while s.step_jobs(1 << 12) {}
    let r = wireskein_view::results::Results::of(&s);
    let got: Vec<(&str, &str)> = r.buses.iter().map(|b| (b.name.as_str(), b.lines.as_str())).collect();
    assert_eq!(got.len(), 2, "{got:?}");
    assert!(
        got.iter().any(|(n, l)| n.contains("UART") && l.contains("A0")),
        "{got:?}"
    );
    assert!(
        got.iter()
            .any(|(n, l)| n.contains("I2C") && l.contains("A1") && l.contains("A2")),
        "{got:?}"
    );
}

/// A probe that, as an OEP probe does, lists itself without its channels or fastest rate: the demo's caps once
/// opened (kind `demo`, so its sources are the demo's), its listing's facts left out.
struct Quiet;

impl wireskein_capture::Driver for Quiet {
    fn kind(&self) -> &'static str {
        "demo"
    }
    fn about(&self) -> &'static str {
        "the demo, listed as an OEP probe is: no channels or rate until opened"
    }
    fn list(&self) -> wireskein_capture::Result<Vec<wireskein_capture::Found>> {
        Ok(vec![wireskein_capture::Found {
            source: "demo:buses".into(),
            label: "a probe".into(),
            facts: Default::default(),
        }])
    }
    fn open(
        &self,
        address: &str,
        how: &wireskein_capture::Open,
    ) -> wireskein_capture::Result<Box<dyn wireskein_capture::Device>> {
        wireskein_capture::demo::Demo.open(address, how)
    }
}

/// A device whose listing says neither its channels nor its fastest rate (an OEP probe; a sigrok device's no rate)
/// shows them once opened, and from then on before it is opened again: the app keeps what it was found to be
/// (`CaptureCmd::SetKnown`, its settings) (bench/notes/2026-12-17-gui-flow.ja.md §4.4 C5).
#[test]
fn a_device_opened_once_shows_its_channels_and_rate_before_it_is_opened_again() {
    let quiet = || wireskein_capture::Registry::new().with(Box::new(Quiet));
    let mut s = Session::new();
    s.set_capture_registry(quiet());
    cap(&mut s, K::Refresh).unwrap();
    s.step_capture_tasks();
    let row = |s: &Session| wireskein_view::start::device_rows(s)[0].clone();
    assert_eq!((row(&s).channels, row(&s).max_rate_hz), (None, None));
    assert_eq!(row(&s).detail, "");
    open(&mut s, "demo:buses");
    assert_eq!((row(&s).channels, row(&s).max_rate_hz), (Some(16), Some(40_000_000)));
    let kept = s.capture.known.clone();
    assert_eq!(
        kept["demo:buses"],
        wireskein_view::capture::KnownDevice {
            channels: 16,
            max_rate_hz: Some(40_000_000),
            lost: vec![],
        }
    );
    // as the app's settings keep it (JSON), then given to the next run's session: shown before it is opened
    let text = serde_json::to_string(&kept).unwrap();
    let mut s2 = Session::new();
    s2.set_capture_registry(quiet());
    cap(&mut s2, K::SetKnown(serde_json::from_str(&text).unwrap())).unwrap();
    cap(&mut s2, K::Refresh).unwrap();
    s2.step_capture_tasks();
    assert!(s2.capture.device.is_none(), "not opened");
    let r = row(&s2);
    assert_eq!((r.channels, r.max_rate_hz), (Some(16), Some(40_000_000)));
    assert_eq!(r.detail, "16 channels, up to 40 MS/s");
    s2.apply(Command::SetLang(Lang::Ja)).unwrap();
    assert_eq!(row(&s2).detail, "16 チャンネル、最大 40 MS/s");
}

/// The devices' names in the session's language (C25): the drivers name theirs in English, the lists say them in
/// Japanese from their facts (the demo's, an OEP probe's, a sigrok device's); one it does not know as its driver
/// gives it.
#[test]
fn the_devices_names_in_the_session_s_language() {
    use wireskein_capture::Driver;
    use wireskein_view::start::device_label;
    let found = wireskein_capture::demo::Demo.list().unwrap();
    for f in &found {
        assert_eq!(device_label(f, Lang::En), f.label, "the English as the driver says it");
    }
    let ja: Vec<String> = found.iter().map(|f| device_label(f, Lang::Ja)).collect();
    assert_eq!(
        ja,
        [
            "デモデバイス（カウンター、実機なし）",
            "デモデバイス（UART・I2C・SPI、実機なし）",
            "デモデバイス（電圧: UART・I2C・正弦波、実機なし）"
        ]
    );
    let f = |source: &str, label: &str, facts: serde_json::Value| wireskein_capture::Found {
        source: source.into(),
        label: label.into(),
        facts: facts.as_object().unwrap().clone(),
    };
    let oep = f(
        "oep:oep://3c8a1f",
        "OEP probe 3c8a1f (ESP32-P4)",
        serde_json::json!({"unit_id": "3c8a1f", "product": "ESP32-P4"}),
    );
    assert_eq!(device_label(&oep, Lang::En), oep.label);
    assert_eq!(device_label(&oep, Lang::Ja), "OEP プローブ 3c8a1f（ESP32-P4）");
    let sr = f(
        "sigrok:fx2lafw?cli=sigrok-cli",
        "Saleae Logic [x1] (8 lines, sigrok-cli)",
        serde_json::json!({"model": "Saleae Logic", "serial": "x1", "channels": ["D0","D1","D2","D3","D4","D5","D6","D7"],
                           "sigrok_cli": "sigrok-cli"}),
    );
    assert_eq!(device_label(&sr, Lang::En), sr.label);
    assert_eq!(device_label(&sr, Lang::Ja), "Saleae Logic [x1]（8 本、sigrok-cli）");
    let other = f("weact:1", "a WeAct board", serde_json::json!({}));
    assert_eq!(device_label(&other, Lang::Ja), "a WeAct board");
    // the lists use them
    let mut s = session();
    s.apply(Command::SetLang(Lang::Ja)).unwrap();
    cap(&mut s, K::Refresh).unwrap();
    s.step_capture_tasks();
    let rows = wireskein_view::start::device_rows(&s);
    assert!(
        rows.iter()
            .any(|r| r.label == "デモデバイス（UART・I2C・SPI、実機なし）"),
        "{rows:?}"
    );
}

/// Where the frontend holds its recordings as tabs (a session each), a capture never takes the place of the one
/// open and so never asks about it: it is handed over to a tab of its own. The question about a capture not saved
/// comes when its recording is let go (its tab closed).
#[test]
fn a_capture_after_a_capture_goes_in_a_tab_of_its_own_and_asks_nothing() {
    use wireskein_view::command::UiAction;
    let tab = || {
        let mut s = Session::new();
        s.set_capture_registry(demo());
        // (asks, as both frontends' sessions do)
        assert!(s.ask_unsaved);
        s.capture_in_tab = true;
        s
    };
    let mut one = tab();
    open(&mut one, "demo:counter");
    cap(&mut one, K::SetLength(Length::Samples(4000))).unwrap();
    // nothing open: taken here
    assert_eq!(
        one.apply(Command::Capture(K::Start)).unwrap(),
        Outcome::None,
        "the first is taken in its tab"
    );
    assert!(one.step_capture_tasks());
    let first = one.doc.as_ref().unwrap().title.clone();
    assert!(one.unsaved().is_some_and(|u| u.capture), "a capture held in memory");

    // again with its recording open and unsaved: no question, nothing let go, handed over
    for (cmd, repeat) in [(K::Start, false), (K::RepeatLast, true)] {
        if repeat {
            // the form changed since: "with the last capture's settings" puts it back
            cap(&mut one, K::SetLength(Length::Samples(9000))).unwrap();
        }
        assert_eq!(
            one.apply(Command::Capture(cmd)).unwrap(),
            Outcome::Ui(UiAction::CaptureInTab)
        );
        assert!(one.confirm().is_none(), "starting a capture never asks");
        assert!(!one.capture.capturing() && !one.capture.busy());
        assert_eq!(one.doc.as_ref().unwrap().title, first, "the recording open stays");
        let h = one.take_capture_handoff().expect("handed over");
        assert!(one.take_capture_handoff().is_none(), "once");
        assert_eq!(h.settings.length, Length::Samples(4000));
        // as the web sends it to the new tab's core: JSON and back
        let sent = serde_json::to_string(&Command::Capture(K::StartFrom(Box::new(h)))).unwrap();
        let mut two = tab();
        // its device is not open there yet: opened, then started
        assert_eq!(two.apply(serde_json::from_str(&sent).unwrap()).unwrap(), Outcome::None);
        assert!(two.capture.busy_with(TaskKind::Open) && !two.capture.capturing());
        assert!(
            two.step_capture_tasks(),
            "the capture's recording opened in the new tab"
        );
        let d = two.doc.as_ref().unwrap();
        assert_eq!(d.n_ticks, 4000);
        assert_ne!(d.title, first);
        assert!(two.confirm().is_none() && two.unsaved().is_some());
    }

    // a frontend whose tabs are cores apart (the web's workers) tells one what the others took: the next is
    // numbered after them
    let n = wireskein_view::capture::captures() + 1000;
    wireskein_view::capture::captures_seen(n);
    wireskein_view::capture::captures_seen(1);
    assert!(wireskein_view::capture::captures() >= n);

    // a problem of the form is said in the tab that started it: nothing handed over, no tab made for it
    cap(&mut one, K::AllLines(false)).unwrap();
    assert!(one.apply(Command::Capture(K::Start)).is_err());
    assert!(one.capture.refused.is_some() && one.take_capture_handoff().is_none());
    cap(&mut one, K::AllLines(true)).unwrap();

    // the recording let go (its tab closed): asked, and it stays until answered
    assert_eq!(one.apply(Command::Close).unwrap(), Outcome::None);
    let c = one.confirm().expect("closing an unsaved capture asks");
    assert!(c.unsaved.capture);
    assert!(one.doc.is_some());
    one.apply(Command::Unsaved(wireskein_view::session::Answer::Discard))
        .unwrap();
    assert!(one.doc.is_none() && one.confirm().is_none());

    // a session alone (no tabs) takes it in place, asking first as anything opened in a recording's place does
    let mut alone = Session::new();
    alone.set_capture_registry(demo());
    open(&mut alone, "demo:counter");
    cap(&mut alone, K::SetLength(Length::Samples(4000))).unwrap();
    cap(&mut alone, K::Start).unwrap();
    assert!(alone.step_capture_tasks());
    assert_eq!(alone.apply(Command::Capture(K::Start)).unwrap(), Outcome::None);
    assert!(alone.confirm().is_some() && !alone.capture.capturing());
}

/// "Capture" is greyed until a capture can start, with why in words (the same on the start screen, the top line and
/// the band); the trigger offers every line taken with each condition the device can wait for; every setting of
/// the capture is beside "Capture" on the band; "Try the demo" is one press to a recording.
#[test]
fn capture_is_greyed_with_why_the_trigger_has_every_line_and_the_demo_is_one_press() {
    use wireskein_view::quick::QuickKind;
    use wireskein_view::ribbon::{Field as RF, ItemKind, RibbonTab};
    let mut s = Session::new();
    s.set_capture_registry(demo());
    let go = |s: &Session| s.field_model(RF::Go, &s.field_cx(RibbonTab::Capture));
    let m = go(&s);
    assert!(!m.enabled && !m.actions[0].enabled, "{m:?}");
    assert_eq!(
        (m.why.as_str(), m.notes.as_slice()),
        ("Choose a device", &["Choose a device".to_string()][..])
    );
    assert_eq!(s.start_said(), "Choose a device");
    // the top line says that too, and nothing of settings there are none of yet
    assert_eq!(
        s.capture_summary(),
        (vec!["Choose a device".into()], "Capture: Choose a device".into())
    );
    // a device chosen: said to be opening, then nothing in the way
    cap(&mut s, K::OpenDevice("demo:buses".into())).unwrap();
    let b = s.capture_blocked().unwrap();
    assert_eq!((b.step, b.text.as_str()), (QuickKind::Device, "Opening the device…"));
    assert_eq!(
        s.capture_summary().0.len(),
        1,
        "the device alone: {:?}",
        s.capture_summary()
    );
    s.step_capture_tasks();
    assert!(s.capture_blocked().is_none() && s.quick_ready());
    assert_eq!(s.capture_summary().0.len(), 4, "{:?}", s.capture_summary());
    assert!(go(&s).enabled && go(&s).actions[0].enabled && go(&s).notes.is_empty());
    // what is wrong with the form, at its step
    cap(&mut s, K::AllLines(false)).unwrap();
    let b = s.capture_blocked().unwrap();
    assert_eq!(b.step, QuickKind::Channels);
    assert_eq!(go(&s).why, b.text);
    assert!(s.apply(Command::Capture(K::Start)).is_err_and(|e| e == b.text));
    cap(&mut s, K::AllLines(true)).unwrap();

    // the trigger: "at once", and every line taken with ↑ ↓ H L (the demo waits for all four)
    let trigger = |s: &Session| s.quick().into_iter().find(|q| q.kind == QuickKind::Trigger).unwrap();
    let t = trigger(&s);
    assert_eq!(t.choices.len(), 1, "at once");
    assert!(t.choices[0].on);
    assert_eq!(t.rows.len(), 16);
    for r in &t.rows {
        let marks: Vec<&str> = r.choices.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(marks, ["↑", "↓", "H", "L"], "{}", r.name);
        assert!(r.choices.iter().all(|c| !c.on && c.detail.starts_with(&r.name)));
    }
    cap(&mut s, t.rows[9].choices[3].cmd.clone()).unwrap();
    assert_eq!(
        s.capture.settings.trigger,
        Some(Trigger {
            line: t.rows[9].id.clone(),
            kind: "low".into()
        })
    );
    let t = trigger(&s);
    assert!(t.rows[9].choices[3].on && !t.choices[0].on);
    assert!(t.value.ends_with('L'), "{}", t.value);
    // the field of the band and of the start screen has the same rows; the one set pressed again takes it off
    let m = s.field_model(RF::Trigger, &s.field_cx(RibbonTab::Capture));
    assert_eq!(m.rows.len(), 16);
    assert!(m.rows[9].choices[3].on && !m.rows[9].choices[3].tip.is_empty());
    cap(&mut s, t.rows[9].choices[3].cmd.clone()).unwrap();
    assert_eq!(s.capture.settings.trigger, None);
    // a line not taken has no row
    cap(&mut s, K::FirstLines(4)).unwrap();
    assert_eq!(trigger(&s).rows.len(), 4);

    // every setting of the capture: beside "Capture" on the band, with what is in it said
    let band = s.band(RibbonTab::Capture);
    let group = band.groups.iter().find(|g| g.id == "go").unwrap();
    let all = group
        .items
        .iter()
        .find(|i| matches!(i.kind, ItemKind::Panel { name: "capture", .. }))
        .expect("every setting, on the band");
    assert!(
        all.enabled && all.tip.contains("threshold") && all.tip.contains("presets"),
        "{}",
        all.tip
    );
    assert!(
        group
            .items
            .iter()
            .all(|i| i.kind != ItemKind::Command("capture.repeat"))
    );

    // "Try the demo": one press chooses the demo device and captures it
    let mut s = Session::new();
    s.set_capture_registry(wireskein_capture::Registry::new().with(Box::new(wireskein_capture::demo_now::DemoNow)));
    let demo = s.command_for("capture.demo").unwrap();
    assert_eq!(s.apply(demo).unwrap(), Outcome::None, "no panel shown in its place");
    assert!(s.step_capture_tasks(), "captured and opened");
    assert!(s.doc.as_ref().unwrap().title.starts_with("demo-buses-"));
    assert_eq!(s.capture.settings.source, "demo:buses");
}

/// Other devices taken at the same time, each a preset: a file of its own beside the main one's, laid onto its time,
/// every one of them shown under it.
#[cfg(feature = "native")]
#[test]
fn another_device_at_the_same_time() {
    use wireskein_view::compare::AlignBy;
    use wireskein_view::layout::LaneKind;
    use wireskein_view::session::Answer;
    let dir = scratch("also");
    let mut s = session();
    let preset = |s: &mut Session, source: &str, name: &str| {
        open(s, source);
        lines_a_b(s);
        cap(s, K::SetMode(CaptureMode::Stream)).unwrap();
        cap(s, K::SetLength(Length::Samples(20_000))).unwrap();
        cap(s, K::SavePreset(name.into())).unwrap();
    };
    preset(&mut s, "demo:?lines=8&pace=fast", "other");
    // (at once: it has lost data before the main one ends, which ends it too)
    preset(&mut s, "demo:counter?lines=8&chunk=1024&drop=3&pace=fast", "loses");
    preset(&mut s, "demo:counter?lines=8&pace=fast", "same");
    let refused = |s: &mut Session, also: &[&str], file: &std::path::Path| {
        cap(s, K::SetSaveTo(file.to_string_lossy().into())).unwrap();
        cap(s, K::SetAlso(also.iter().map(|n| n.to_string()).collect())).unwrap();
        let p = s.capture.check(Lang::En).err();
        assert_eq!(cap(s, K::Start).is_err(), p.is_some());
        p.map(|p| (p.field, p.text))
    };
    let run = dir.join("run.wireskein");
    assert_eq!(
        refused(&mut s, &["other"], std::path::Path::new("")).unwrap().0,
        Field::SaveTo
    );
    assert_eq!(
        refused(&mut s, &["other"], &dir.join("run.sr")).unwrap().0,
        Field::SaveTo
    );
    for (also, why) in [
        (&["gone"][..], "gone: No such preset"),
        (&["same"], "same: this device is taken already"),
        (&["other", "other"], "other: this device is taken already"),
    ] {
        assert_eq!(refused(&mut s, also, &run), Some((Field::Also, why.into())));
    }
    assert!(!run.exists());

    // taken: both files, the other's laid onto the first's, and shown under it
    assert_eq!(refused(&mut s, &["other", "loses"], &run), None);
    s.step_capture_tasks();
    let r = s.capture.run.as_ref().unwrap();
    assert!(matches!(r.state, RunState::Done { lost: 0 }), "{:?}", r.state);
    let at = |n: &str| Some(dir.join(n).to_string_lossy().into_owned());
    assert_eq!(r.beside.len(), 2);
    assert_eq!(
        (&r.beside[0].path, &r.beside[0].why),
        (&at("run.demo.wireskein"), &None)
    );
    // (one that lost data: said, and what came kept)
    assert_eq!(r.beside[1].path, at("run.demo-2.wireskein"));
    assert!(r.beside[1].why.is_some());
    assert_eq!(s.doc.as_ref().unwrap().title, "run.wireskein");
    // (none of them is a compared one, with differences to look for)
    assert!(s.reference.is_none());
    let shown = |s: &Session| -> Vec<(String, AlignBy, f64)> {
        let all = s.doc.iter().flat_map(|d| &d.beside);
        all.map(|r| (r.doc.title.clone(), r.by.clone(), r.offset)).collect()
    };
    let all = shown(&s);
    let titles: Vec<&str> = all.iter().map(|a| a.0.as_str()).collect();
    assert_eq!(titles, ["run.demo.wireskein", "run.demo-2.wireskein"]);
    assert!(all.iter().all(|a| a.1 == AlignBy::File));
    assert_eq!(s.other(1).unwrap().doc.n_ticks, 20_000);
    let of = |s: &Session| -> Vec<usize> {
        let lanes = s.lanes();
        let of = lanes.iter().filter_map(|l| match l.kind {
            LaneKind::RefHeader { of } => Some(of),
            _ => None,
        });
        of.collect()
    };
    assert_eq!(of(&s), [1, 2]);
    assert!(
        s.lanes()
            .iter()
            .any(|l| matches!(l.kind, LaneKind::RefDigital { of: 2, .. }))
    );

    // one moved by hand: alone, unsaved, and kept in its file by a save
    assert!(s.unsaved().is_none());
    let hz = s.doc.as_ref().unwrap().tick_hz;
    s.apply(Command::ShiftBeside { of: 2, seconds: 0.001 }).unwrap();
    let moved = shown(&s);
    assert_eq!(moved[0], all[0]);
    assert!((moved[1].2 - all[1].2 - 0.001 * hz).abs() < 1e-6 * hz);
    assert!(s.unsaved().is_some_and(|u| u.moved && !u.markers));
    // (gone with the recording cut, and back with it)
    let n = s.doc.as_ref().unwrap().n_ticks;
    s.apply(Command::SelectRange { t0: n / 4, t1: n / 2 }).unwrap();
    s.apply(Command::CropToRange).unwrap();
    let cut = shown(&s);
    assert_eq!(cut.len(), 2);
    assert!((moved[1].2 - cut[1].2 - (n / 4) as f64).abs() < 1e-6);
    s.apply(Command::Undo).unwrap();
    // (to a rounding: the offsets are as the clocks happened to be, and the cut was taken from them and added back)
    for (back, was) in shown(&s).iter().zip(&moved) {
        assert_eq!((&back.0, &back.1), (&was.0, &was.1));
        assert!((back.2 - was.2).abs() < 1e-6, "{back:?} {was:?}");
    }
    s.apply(Command::SaveMarkers).unwrap();
    assert!(s.unsaved().is_none());

    // the first's file opened again brings them all, where they were left; one put away stays on the disk
    let open_run = |s: &mut Session| {
        s.apply(Command::OpenPath {
            path: run.to_string_lossy().into(),
            part: 0,
        })
        .map(|_| ())
    };
    let mut later = session();
    later.ask_unsaved = true;
    open_run(&mut later).unwrap();
    let there = shown(&later);
    assert_eq!(there.iter().map(|a| a.0.as_str()).collect::<Vec<_>>(), titles);
    let by_name = |v: &[(String, AlignBy, f64)], n: &str| v.iter().find(|a| a.0 == n).unwrap().2;
    for n in titles {
        assert!((by_name(&there, n) - by_name(&moved, n)).abs() < 1.0, "{n}");
    }
    later.apply(Command::CloseBeside { of: 1 }).unwrap();
    assert_eq!(shown(&later).len(), 1);
    assert!(later.apply(Command::CloseBeside { of: 2 }).is_err());
    assert!(dir.join("run.demo.wireskein").exists() && dir.join("run.demo-2.wireskein").exists());
    // saved also where it is asked before the recording is let go
    later.apply(Command::ShiftBeside { of: 1, seconds: 0.5 }).unwrap();
    let left = shown(&later).remove(0);
    later.apply(Command::Close).unwrap();
    assert!(later.confirm().is_some());
    later.apply(Command::Unsaved(Answer::Save { path: None })).unwrap();
    assert!(later.doc.is_none());
    open_run(&mut later).unwrap();
    assert!((by_name(&shown(&later), &left.0) - left.2).abs() < 1.0);
    // a file of that name aligned to another recording is not one of them, nor is one with no alignment
    std::fs::copy(&run, dir.join("run.copy.wireskein")).unwrap();
    std::fs::copy(dir.join("run.demo.wireskein"), dir.join("solo.demo.wireskein")).unwrap();
    std::fs::copy(dir.join("run.demo-2.wireskein"), dir.join("solo.wireskein")).unwrap();
    open_run(&mut later).unwrap();
    assert_eq!(shown(&later).len(), 2);
    later
        .apply(Command::OpenPath {
            path: dir.join("solo.wireskein").to_string_lossy().into(),
            part: 0,
        })
        .unwrap();
    assert!(shown(&later).is_empty());

    // whatever its name and wherever it is, by hand: its file tells what it was captured with; once
    let away = dir.join("away");
    std::fs::create_dir_all(&away).unwrap();
    let at = |n: &str| away.join(n).to_string_lossy().into_owned();
    std::fs::copy(&run, at("run.wireskein")).unwrap();
    std::fs::copy(dir.join("run.demo.wireskein"), at("current.wireskein")).unwrap();
    let path = at("run.wireskein");
    later.apply(Command::OpenPath { path, part: 0 }).unwrap();
    assert!(shown(&later).is_empty());
    for _ in 0..2 {
        let path = at("current.wireskein");
        later.apply(Command::OpenBeside { path }).unwrap();
        assert_eq!(shown(&later).len(), 1);
    }
    assert_eq!(shown(&later)[0].2, by_name(&there, "run.demo.wireskein"));
    let path = dir.join("solo.wireskein").to_string_lossy().into_owned();
    std::fs::copy(&run, &path).unwrap();
    let e = later.apply(Command::OpenBeside { path }).unwrap_err();
    assert!(e.contains("solo.wireskein"), "{e}");
    let laid = ["current.wireskein", "run.wireskein"].map(|n| wireskein_io::alignment::laid(&away.join(n)));
    assert_eq!(wireskein_io::alignment::sets(&laid), [[1, 0]]);

    // one that does not open: none is taken, and why is said
    cap(&mut s, K::RemovePreset("loses".into())).unwrap();
    assert_eq!(s.capture.settings.also, ["other"]);
    let mut presets = s.capture.presets.clone();
    presets[0].settings.source = "demo:nothing".into();
    cap(&mut s, K::SetPresets(presets)).unwrap();
    let again = dir.join("again.wireskein");
    assert_eq!(refused(&mut s, &["other"], &again), None);
    s.step_capture_tasks();
    let r = s.capture.run.as_ref().unwrap();
    assert!(
        matches!(&r.state, RunState::Failed(e) if e.contains("demo:nothing")),
        "{:?}",
        r.state
    );
    assert!(!again.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

/// The demo under the kind of a device that is one.
struct Stand;

impl wireskein_capture::Driver for Stand {
    fn kind(&self) -> &'static str {
        "stand"
    }
    fn about(&self) -> &'static str {
        "a stand-in"
    }
    fn list(&self) -> wireskein_capture::Result<Vec<wireskein_capture::Found>> {
        Ok(vec![])
    }
    fn open(
        &self,
        address: &str,
        how: &wireskein_capture::Open,
    ) -> wireskein_capture::Result<Box<dyn wireskein_capture::Device>> {
        wireskein_capture::demo::Demo.open(address, how)
    }
}

/// After a capture that went well too, what was said to the device is there to be written and sent
/// (`CaptureCmd::Report`): not before one, nor for the demo.
#[test]
fn what_was_said_to_the_device_is_saved_after_a_capture() {
    let dir = std::env::temp_dir().join(format!("wsk-report-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let to = dir.join("device-report.zip");
    let report = || K::Report {
        path: to.to_string_lossy().into(),
    };
    let mut s = session();
    let reg = || {
        wireskein_capture::Registry::new()
            .with(Box::new(wireskein_capture::demo::Demo))
            .with(Box::new(Stand))
    };
    s.set_capture_registry(reg());
    for (source, there) in [("demo:counter", false), ("stand:counter", true)] {
        open(&mut s, source);
        lines_a_b(&mut s);
        cap(&mut s, K::SetMode(CaptureMode::OneShot)).unwrap();
        cap(&mut s, K::SetRate(1_000_000)).unwrap();
        cap(&mut s, K::SetLength(Length::Samples(5000))).unwrap();
        cap(&mut s, K::Start).unwrap();
        s.step_capture_tasks();
        assert!(matches!(s.capture.run.as_ref().unwrap().state, RunState::Done { .. }));
        assert_eq!(s.capture.reports(), there, "{source}");
        assert_eq!(cap(&mut s, report()).is_ok(), there, "{source}");
        assert_eq!(to.exists(), there, "{source}");
    }
    let zip = std::fs::read(&to).unwrap();
    assert!(zip.starts_with(b"PK") && zip.windows(10).any(|w| w == b"report.txt"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Capturing again with a file to write to set takes the next free name; one that cannot be written is held in memory,
/// said, and to be saved.
#[test]
#[cfg(feature = "native")]
fn a_capture_is_never_written_over_another_nor_lost_with_its_folder() {
    let dir = scratch("again");
    let out = dir.join("run.wireskein");
    let mut s = session();
    open(&mut s, "demo:counter");
    cap(&mut s, K::SetLength(Length::Samples(4000))).unwrap();
    cap(&mut s, K::SetSaveTo(out.to_string_lossy().into())).unwrap();
    for name in ["run.wireskein", "run-2.wireskein", "run-3.wireskein"] {
        cap(&mut s, K::Start).unwrap();
        assert!(s.step_capture_tasks());
        assert_eq!(s.doc.as_ref().unwrap().title, name);
        assert!(dir.join(name).exists());
    }
    assert_eq!(s.capture.settings.save_to, out.to_string_lossy());
    // the folder gone while it captures
    cap(&mut s, K::Start).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(s.step_capture_tasks());
    assert_eq!(s.doc.as_ref().unwrap().n_ticks, 4000);
    assert!(s.unsaved().is_some_and(|u| u.capture));
    let Some(wireskein_view::session::Delivery::Failed(e)) = s.take_delivery() else {
        panic!("not said");
    };
    assert!(e.contains("run-4.wireskein"), "{e}");
    // and before it starts: said at once
    let e = cap(&mut s, K::Start).unwrap_err();
    assert!(e.contains("no such folder"), "{e}");
    assert_eq!(s.capture.refused.as_ref().unwrap().field, Field::SaveTo);
}

/// Closing while a capture is under way asks; let go, it is stopped and what it gives is dropped.
#[test]
fn closing_asks_about_a_capture_under_way() {
    use wireskein_view::session::{Answer, Reason};
    let mut s = Session::new();
    s.set_capture_registry(demo());
    open(&mut s, "demo:counter");
    cap(&mut s, K::SetLength(Length::Samples(4000))).unwrap();
    cap(&mut s, K::Start).unwrap();
    assert!(s.at_stake() && s.unsaved().is_none());
    s.apply(Command::Close).unwrap();
    assert_eq!(s.confirm().unwrap().reason, Reason::Capturing);
    s.apply(Command::Unsaved(Answer::Cancel)).unwrap();
    assert!(s.capture.capturing());
    let task = s.take_capture_task().unwrap();
    s.apply(Command::Quit).unwrap();
    assert!(!s.take_quit());
    s.apply(Command::Unsaved(Answer::Discard)).unwrap();
    assert!(s.take_quit() && !s.capture.capturing() && !s.at_stake());
    assert!(!s.finish_capture_task(task), "what it gave is not opened");
    // (stopped by the user already: it ends by itself, nothing to ask)
    cap(&mut s, K::Start).unwrap();
    let _running = s.take_capture_task().unwrap();
    cap(&mut s, K::Stop).unwrap();
    assert!(!s.at_stake());
}

/// "Discard" is an answer for that once: where the recording stays after all, it is asked about again.
#[test]
fn what_was_let_go_and_stays_is_asked_about_again() {
    use wireskein_view::session::Answer;
    let mut s = Session::new();
    s.set_capture_registry(demo());
    open(&mut s, "demo:counter");
    cap(&mut s, K::SetLength(Length::Samples(4000))).unwrap();
    cap(&mut s, K::Start).unwrap();
    s.step_capture_tasks();
    s.apply(Command::Quit).unwrap();
    s.apply(Command::Unsaved(Answer::Discard)).unwrap();
    assert!(s.take_quit() && s.unsaved().is_none());
    s.stay_open();
    assert!(s.unsaved().is_some_and(|u| u.capture));
    #[cfg(feature = "native")]
    {
        let path = "/no/such/recording.wireskein".to_string();
        s.apply(Command::OpenPath { path, part: 0 }).unwrap();
        assert!(s.apply(Command::Unsaved(Answer::Discard)).is_err());
        assert!(s.unsaved().is_some_and(|u| u.capture));
    }
}

/// A marker on a later part of a capture held in memory stays on it.
#[test]
fn a_marker_stays_on_its_part_of_a_capture_in_memory() {
    let mut s = session();
    open(&mut s, "demo:counter");
    cap(&mut s, K::SetMode(CaptureMode::Repeat)).unwrap();
    cap(&mut s, K::SetSegments(3)).unwrap();
    cap(&mut s, K::SetLength(Length::Samples(4000))).unwrap();
    cap(&mut s, K::Start).unwrap();
    s.step_capture_tasks();
    let count = |s: &Session| s.doc.as_ref().unwrap().markers.len();
    s.apply(Command::OpenPart(1)).unwrap();
    let (t, name) = (Some(100), Some("here".to_string()));
    s.apply(Command::AddMarker { t, name }).unwrap();
    s.apply(Command::OpenPart(0)).unwrap();
    assert_eq!(count(&s), 0);
    s.apply(Command::OpenPart(1)).unwrap();
    assert_eq!(count(&s), 1);
}
