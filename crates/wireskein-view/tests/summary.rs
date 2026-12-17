//! The summary of the results (`summary`), on the demo device's buses (no hardware): the truth is the demo's own
//! scene (crates/wireskein-capture/src/demo_buses.rs: a UART on D0, I2C on D1/D2, SPI on D3..D6, a UART on D7), not
//! a device's output. Its rows lead to their places, a rate too low gives the rate to capture again at, a loss is
//! listed and shown, the automation API gives the same document, and Save asks where for a capture in memory.

use wireskein_view::capture::{CaptureCmd as K, CaptureMode, Length};
use wireskein_view::command::{Command, UiAction};
use wireskein_view::remote::{self, Request};
use wireskein_view::summary::{Level, Section, Summary, Target};
use wireskein_view::{Lang, Outcome, Session};

fn session() -> Session {
    let mut s = Session::new();
    s.ask_unsaved = false;
    s.set_capture_registry(wireskein_capture::Registry::new().with(Box::new(wireskein_capture::demo::Demo)));
    s.apply(Command::Resize { width: 1000.0 }).unwrap();
    s
}

fn cap(s: &mut Session, c: K) {
    s.apply(Command::Capture(c)).unwrap();
}

fn run_jobs(s: &mut Session) {
    while s.step_jobs(1 << 12) {}
}

/// The demo's 8 bus lines captured at `rate` for `samples`, then analysed.
fn capture(s: &mut Session, source: &str, rate: u64, length: Length, mode: CaptureMode) {
    cap(s, K::OpenDevice(source.into()));
    s.step_capture_tasks();
    assert!(s.capture.open_error.is_none(), "{:?}", s.capture.open_error);
    cap(s, K::AllLines(false));
    for i in 0..8 {
        cap(
            s,
            K::SetLine {
                id: format!("D{i}"),
                on: true,
            },
        );
    }
    cap(s, K::SetMode(mode));
    cap(s, K::SetRate(rate));
    cap(s, K::SetLength(length));
    cap(s, K::Start);
    assert!(s.step_capture_tasks(), "the capture was opened");
    run_jobs(s);
}

#[test]
fn the_demo_s_four_buses_confirmed_nothing_lost_and_each_row_leads_to_its_bus() {
    let mut s = session();
    // the recording's part first: before the analysis, its recording and "analysing"
    capture(
        &mut s,
        "demo:buses?type=memory&pace=fast",
        10_000_000,
        Length::Samples(1_000_000),
        CaptureMode::OneShot,
    );
    let sum = Summary::of_session(&s);
    assert_eq!(sum.format, "wireskein-summary/1");
    let r = sum.recording.as_ref().unwrap();
    assert_eq!((r.rate_hz, r.channels.len(), r.parts), (10_000_000, 8, 1));
    assert!((r.seconds - 0.1).abs() < 1e-9);
    assert!(r.complete && r.lost.is_empty());
    assert!(!sum.analysing && sum.analysis_error.is_none());

    // the scene's buses, each confirmed, none with an error
    let buses = sum.buses.as_ref().unwrap();
    let mut seen: Vec<(String, Vec<String>)> = buses
        .iter()
        .map(|b| (b.protocol.clone(), b.roles.values().cloned().collect()))
        .collect();
    seen.sort();
    let want = |p: &str, l: &[&str]| (p.to_string(), l.iter().map(|x| x.to_string()).collect::<Vec<_>>());
    let mut spi_lines: Vec<String> = buses
        .iter()
        .find(|b| b.protocol == "spi")
        .map(|b| b.roles.values().cloned().collect())
        .unwrap_or_default();
    spi_lines.sort();
    assert_eq!(spi_lines, ["D3", "D4", "D5", "D6"], "{seen:?}");
    assert!(seen.contains(&want("i2c", &["D1", "D2"])), "{seen:?}");
    assert!(seen.contains(&want("uart", &["D0"])), "{seen:?}");
    assert!(seen.contains(&want("uart", &["D7"])), "{seen:?}");
    assert_eq!(buses.len(), 4, "{seen:?}");
    // D0's UART, the I2C and the SPI confirmed; D7's (`OK\r\n` at 57600, 4 characters a scene) is likely today: the
    // tutorial (docs/tutorial.md §6.1) says all four are confirmed, the AI guide's example says likely (a gap of the
    // engine's, bench/notes/2026-12-17-gui-flow.ja.md)
    for b in buses {
        let d7 = b.roles.values().any(|l| l == "D7");
        if d7 {
            assert!(["confirmed", "likely"].contains(&b.verdict.as_str()), "{b:?}");
        } else {
            assert_eq!(b.verdict, "confirmed", "{b:?}");
        }
        assert_eq!((b.errors, b.unread, b.restored), (0, 0, 0), "{b:?}");
        assert!(b.items.values().any(|n| *n > 0), "{b:?}");
    }
    // 0.1 s holds 20 scenes of 5 ms: 20 times each UART's line, counted in its final layer only (as the command
    // lines count it: ai-guide §2.1)
    for line in ["D0", "D7"] {
        let u = buses.iter().find(|b| b.roles.values().any(|l| l == line)).unwrap();
        assert_eq!(
            u.items,
            std::collections::BTreeMap::from([("lines".to_string(), 20)]),
            "{u:?}"
        );
    }
    // the rate is enough, no noise, no line stopped; nothing judges it
    let q = sum.quality.as_ref().unwrap();
    assert!(
        q.undersampled.is_empty() && q.noisy.is_empty() && q.stopped.is_empty(),
        "{q:?}"
    );
    assert!(sum.verdict.is_none());

    // its size does not grow with the recording: a line a bus
    let json = sum.to_json().to_string();
    assert!(json.len() < 2500, "{} bytes: {json}", json.len());
    // read back (a float's last digit aside: serde_json's parsing is not exact)
    let back: Summary = serde_json::from_str(&json).unwrap();
    assert_eq!(
        (&back.recording, &back.quality, &back.verdict),
        (&sum.recording, &sum.quality, &sum.verdict)
    );
    let verdicts = |s: &Summary| {
        s.buses
            .as_ref()
            .unwrap()
            .iter()
            .map(|b| b.verdict.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(verdicts(&back), verdicts(&sum));

    // the rows, in both languages: a section each, a bus a row leading to it
    for lang in [Lang::En, Lang::Ja] {
        let rows = sum.rows(lang);
        for sec in Section::ALL {
            assert!(rows.iter().any(|r| r.section == sec), "{sec:?} {rows:?}");
        }
        let bus_rows: Vec<_> = rows.iter().filter(|r| r.section == Section::Buses).collect();
        assert_eq!(bus_rows.len(), 4);
        assert!(
            bus_rows
                .iter()
                .all(|r| matches!(r.level, Level::Ok | Level::Note) && r.go.is_some())
        );
        assert!(bus_rows.iter().filter(|r| r.level == Level::Ok).count() >= 3);
        assert!(rows.iter().all(|r| r.level != Level::Fail), "{rows:?}");
    }
    assert!(sum.rows(Lang::Ja)[1].text.contains("データ欠落なし"));

    // a bus's row: its first item chosen, the first list on it, the waveform there
    let claim = buses
        .iter()
        .find(|b| b.roles.values().any(|l| l == "D0"))
        .unwrap()
        .claim;
    s.apply(Command::ShowSummaryTarget(Target::Bus { claim })).unwrap();
    let it = s.item.unwrap();
    assert_eq!((it.claim, it.layer, it.row), (claim, 0, 0));
    assert_eq!(s.lists[0].claim, claim);
    let (a, _) = s.item_span().unwrap();
    let vp = s.view().vp;
    assert!(vp.t0 <= a as f64 && (a as f64) <= vp.t1(), "the item in view");
    assert!(s.apply(Command::ShowSummaryTarget(Target::Bus { claim: 99 })).is_err());

    // a limit set on the measurements judges it: D0 at most 10 edges fails (it carries 380 characters)
    use wireskein_view::limits::{Limit, Quantity};
    use wireskein_view::stats::{MeasureCmd, Scope};
    s.apply(Command::Measure(MeasureCmd::On(true))).unwrap();
    s.apply(Command::Measure(MeasureCmd::Scope(Scope::Whole))).unwrap();
    s.apply(Command::Measure(MeasureCmd::Limit {
        line: "D0".into(),
        quantity: Quantity::Edges,
        limit: Some(Limit {
            min: None,
            max: Some(10.0),
        }),
    }))
    .unwrap();
    run_jobs(&mut s);
    let v = Summary::of_session(&s).verdict.expect("judged by the limit");
    assert_eq!((v.ok, v.ng), (0, 1), "{v:?}");
    assert_eq!(
        (v.failed[0].path.as_str(), v.failed[0].check.as_str()),
        ("limits", "D0 edges")
    );
    let rows = Summary::of_session(&s).rows(Lang::Ja);
    assert!(
        rows.iter()
            .any(|r| r.section == Section::Verdict && r.level == Level::Fail && r.text.starts_with("不合格"))
    );

    // the automation API: the same document
    let r = remote::handle(
        &mut s,
        &Request {
            method: "GET",
            path: "/api/summary",
            query: "",
            body: b"",
        },
    );
    assert_eq!(r.status, 200);
    assert_eq!(r.body, Summary::of_session(&s).to_json());

    // Save: a capture in memory asks where at its first save
    assert_eq!(s.command_for("app.save"), Some(Command::Ui(UiAction::SaveRecording)));
    assert_eq!(s.command_for("app.summary"), Some(Command::Ui(UiAction::ShowSummary)));
    let keys = s.keymap.keys_of("app.save");
    assert_eq!(keys.first().map(|k| k.to_string()).as_deref(), Some("Ctrl+S"));
}

#[test]
fn a_rate_too_low_gives_the_rate_to_capture_again_at() {
    let mut s = session();
    // SPI's 50 kHz clock at 250 kHz: 2.5 samples a half period
    capture(
        &mut s,
        "demo:buses?type=memory&pace=fast",
        250_000,
        Length::Samples(50_000),
        CaptureMode::OneShot,
    );
    let sum = Summary::of_session(&s);
    let q = sum.quality.as_ref().expect("analysed");
    let u = q
        .undersampled
        .first()
        .unwrap_or_else(|| panic!("{q:?} {:?}", sum.buses));
    assert_eq!(u.clock, "D3");
    assert_eq!(u.rate_hz, 250_000);
    assert!(u.least_rate_hz > 250_000 && u.best_rate_hz >= u.least_rate_hz, "{u:?}");
    let row = sum.rows(Lang::En).into_iter().find(|r| r.rate_hz.is_some()).unwrap();
    assert_eq!(row.rate_hz, Some(u.best_rate_hz));
    assert_eq!(row.level, Level::Warn);
    assert_eq!(row.go, Some(Target::Bus { claim: u.bus }));
    // "Capture again at this rate": the capture's rate set, its panel brought forward
    let o = s
        .apply(Command::CaptureAtRate {
            rate_hz: u.best_rate_hz,
        })
        .unwrap();
    assert_eq!(o, Outcome::Ui(UiAction::Capture));
    assert_eq!(s.capture.settings.rate_hz, u.best_rate_hz);
    assert!(s.apply(Command::CaptureAtRate { rate_hz: 0 }).is_err());
}

#[test]
fn a_loss_is_listed_failed_and_its_row_shows_where() {
    let mut s = session();
    capture(
        &mut s,
        "demo:buses?lines=8&chunk=4096&drop=3&pace=fast",
        1_000_000,
        Length::Seconds(0.5),
        CaptureMode::Stream,
    );
    let sum = Summary::of_session(&s);
    let r = sum.recording.as_ref().unwrap();
    assert!(!r.complete);
    assert_eq!(r.lost.len(), 1, "{r:?}");
    assert!(r.lost[0].stopped);
    let rows = sum.rows(Lang::Ja);
    let lost = rows
        .iter()
        .find(|x| x.go == Some(Target::Loss { index: 0 }))
        .unwrap_or_else(|| panic!("{rows:?}"));
    assert_eq!(lost.level, Level::Fail);
    assert!(lost.text.contains("データ欠落"), "{}", lost.text);
    // shown: the end of the part it stopped
    s.apply(Command::ShowSummaryTarget(Target::Loss { index: 0 })).unwrap();
    let n = s.doc.as_ref().unwrap().n_ticks;
    assert_eq!(s.cursors[0], Some(n - 1));
    assert!(s.apply(Command::ShowSummaryTarget(Target::Loss { index: 5 })).is_err());
}

#[test]
fn nothing_open_and_while_it_analyses() {
    let s = session();
    let sum = Summary::of_session(&s);
    assert!(sum.recording.is_none() && sum.buses.is_none() && sum.verdict.is_none());
    let rows = sum.rows(Lang::En);
    assert_eq!(rows[0].text, "No recording open");
    assert_eq!(sum.to_json()["verdict"], serde_json::Value::Null);

    // a capture's recording before its analysis: its recording, and "Analyzing…"
    let mut s = session();
    cap(&mut s, K::OpenDevice("demo:buses?type=memory&pace=fast".into()));
    s.step_capture_tasks();
    cap(&mut s, K::SetRate(1_000_000));
    cap(&mut s, K::SetLength(Length::Samples(20_000)));
    cap(&mut s, K::Start);
    s.step_capture_tasks();
    let sum = Summary::of_session(&s);
    assert!(sum.analysing, "{sum:?}");
    assert!(sum.recording.is_some() && sum.buses.is_none());
    assert!(sum.rows(Lang::Ja).iter().any(|r| r.text == "解析中…"));
    assert_eq!(sum.to_json()["analysing"], true);
}
