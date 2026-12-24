//! The capture's settings in four steps and the start screen (docs/tutorial.md §4), driven by commands against the
//! demo device (no hardware): "Try the demo" takes its channels by their own names with no bus given, and the analysis
//! finds the four; given (optional), the buses set the rate they want (10 / T), name their lines when asked, the capture carries them into the recording as analysis hints and its pass conditions as
//! `view/conditions.json`, which the summary's verdict judges; "Use for the next capture" brings a recording's
//! hints back; presets keep it all. The truth is the demo's own scene (wireskein_capture::demo_buses), not a
//! device's output.

use wireskein_view::capture::{CaptureCmd as K, CaptureMode, Field, Length, Preset, presets_from_text, presets_text};
use wireskein_view::command::{Command, UiAction};
use wireskein_view::plan::Conditions;
use wireskein_view::rate::How;
use wireskein_view::summary::Summary;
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

/// "Try the demo", its device opened (fast: its samples as fast as taken).
fn demo(s: &mut Session) {
    let r = s.apply(Command::Capture(K::Demo)).unwrap();
    assert_eq!(r, Outcome::Ui(UiAction::Capture), "the settings brought forward");
    s.step_capture_tasks();
    assert!(s.capture.device.is_some(), "{:?}", s.capture.open_error);
}

/// The demo with its four buses given (optional: "Buses to look for") and their lines named by their roles.
fn given(s: &mut Session) {
    demo(s);
    let mut f = s.capture.settings.clone();
    f.buses = wireskein_view::plan::demo_buses();
    cap(s, K::Set(f));
    cap(s, K::NameByRoles);
    cap(s, K::SetLength(Length::Seconds(0.1)));
    cap(s, K::SetRateAuto(true));
}

#[test]
fn try_the_demo_takes_the_channels_by_their_own_names_and_the_analysis_finds_the_buses() {
    use wireskein_view::plan;
    let mut s = session();
    demo(&mut s);
    let st = &s.capture.settings;
    assert!(st.buses.is_empty() && !st.conditions.any());
    let on: Vec<&str> = st.lines.iter().filter(|l| l.on).map(|l| l.name.as_str()).collect();
    assert_eq!(on, ["D0", "D1", "D2", "D3", "D4", "D5", "D6", "D7"]);
    assert_eq!(plan::given(st, Lang::En), None, "nothing given");
    // the rate with nothing given: from the device (half of what its link carries, `rate`), until
    // stopped; a length asked: a one-shot of it
    assert_eq!((st.rate_hz, st.rate_auto), (20_000_000, true));
    assert_eq!(
        (st.how, st.mode, st.length),
        (How::Auto, CaptureMode::Stream, Length::Seconds(0.0))
    );
    cap(&mut s, K::SetLength(Length::Seconds(0.1)));
    assert_eq!(s.capture.settings.mode, CaptureMode::OneShot);
    cap(&mut s, K::Start);
    assert!(s.step_capture_tasks());
    run_jobs(&mut s);
    let d = s.doc.as_ref().unwrap();
    assert_eq!(d.lines[1].name, "D1", "recorded by the device's own names");
    assert!(d.view_hints.is_none() && s.hints.is_empty());
    let found: Vec<(String, Vec<String>)> = s
        .analysis()
        .unwrap()
        .claims
        .iter()
        .map(|c| {
            let mut l: Vec<String> = c.roles.iter().map(|r| r.1.clone()).collect();
            l.sort();
            (c.protocol.clone(), l)
        })
        .collect();
    for (p, ls) in [
        ("uart", &["D0"][..]),
        ("i2c", &["D1", "D2"]),
        ("spi", &["D3", "D4", "D5", "D6"]),
        ("uart", &["D7"]),
    ] {
        assert!(found.iter().any(|(q, l)| q == p && l == ls), "{p} {ls:?}: {found:?}");
    }
    // a name by its role only when asked, one edit to undo
    let i2c = s
        .analysis()
        .unwrap()
        .claims
        .iter()
        .position(|c| c.protocol == "i2c")
        .unwrap();
    s.apply(Command::NameByRoles(i2c)).unwrap();
    assert_eq!((s.layout.shown_name("D1"), s.layout.shown_name("D2")), ("SCL", "SDA"));
    s.apply(Command::Undo).unwrap();
    assert_eq!(s.layout.shown_name("D1"), "D1");

    // what is given is said, and let go at once
    given(&mut s);
    assert_eq!(
        plan::given(&s.capture.settings, Lang::En).unwrap(),
        "UART, I2C, SPI given · 8 named"
    );
    cap(&mut s, K::Forget);
    let st = &s.capture.settings;
    assert_eq!(plan::given(st, Lang::En), None);
    assert_eq!(st.rate_hz, 20_000_000);
    // the first so many lines at once
    cap(&mut s, K::FirstLines(4));
    assert_eq!(s.capture.settings.lines.iter().filter(|l| l.on).count(), 4);
    // a preset loaded keeps the rate it was saved with
    cap(&mut s, K::SetPresets(presets_from_text(
        r#"{"wireskein_presets": 1, "presets": [{"name": "old", "settings": {"source": "demo:buses", "rate_hz": 4000000,
            "lines": [{"id": "D0", "name": "CLK", "on": true}, {"id": "D1", "name": "D1", "on": false}]}}]}"#,
    ).unwrap()));
    cap(&mut s, K::LoadPreset("old".into()));
    s.step_capture_tasks();
    cap(
        &mut s,
        K::SetLine {
            id: "D1".into(),
            on: true,
        },
    );
    assert_eq!(s.capture.settings.rate_hz, 4_000_000);
    assert_eq!(s.capture.settings.lines[0].name, "CLK");
}

#[test]
fn the_demo_s_four_buses_given_named_and_the_rate_they_want() {
    let mut s = session();
    assert!(!s.capture.shown);
    given(&mut s);
    let st = &s.capture.settings;
    assert!(s.capture.shown);
    assert_eq!(st.source, "demo:buses");
    let protocols: Vec<&str> = st.buses.iter().map(|b| b.protocol.as_str()).collect();
    assert_eq!(protocols, ["uart", "i2c", "spi", "uart"]);
    let on: Vec<(&str, &str)> = st
        .lines
        .iter()
        .filter(|l| l.on)
        .map(|l| (l.id.as_str(), l.name.as_str()))
        .collect();
    assert_eq!(
        on,
        [
            ("D0", "TX"),
            ("D1", "SCL"),
            ("D2", "SDA"),
            ("D3", "SCLK"),
            ("D4", "MOSI"),
            ("D5", "MISO"),
            ("D6", "CS"),
            ("D7", "RX")
        ]
    );
    // I2C at 100 kHz wants 2 MS/s (10 / T, T a half clock); a 1-2-5 step of the demo's
    assert_eq!(st.rate_hz, 2_000_000);
    assert!(st.rate_auto);
    assert_eq!(st.length, Length::Seconds(0.1));
    assert!(s.capture.form(Lang::En).problem.is_none());
    assert!(s.capture.bus_rates(Lang::En).iter().all(|r| r.short.is_none()));

    // a rate set by hand: no longer from the buses; too low for I2C: ▲ and why, but no problem (it can capture)
    cap(&mut s, K::SetRate(500_000));
    assert!(!s.capture.settings.rate_auto);
    let short: Vec<String> = s
        .capture
        .bus_rates(Lang::En)
        .into_iter()
        .filter_map(|r| r.short)
        .collect();
    assert_eq!(short.len(), 2, "{short:?}");
    assert!(
        short[1].contains("i2c (SCL, SDA)") && short[1].contains("1 MS/s"),
        "{short:?}"
    );
    assert!(s.capture.form(Lang::En).problem.is_none());
    // back to the buses' rate
    cap(&mut s, K::SetRateAuto(true));
    assert_eq!(s.capture.settings.rate_hz, 2_000_000);

    // a bus added: free lines (D8, D9); a faster one raises the rate; taken out
    cap(
        &mut s,
        K::AddBus {
            protocol: "i2c".into(),
            speed: Some(400e3),
        },
    );
    let b = s.capture.settings.buses[4].clone();
    assert_eq!(b.pins, [("scl".into(), "D8".into()), ("sda".into(), "D9".into())]);
    assert_eq!(s.capture.settings.lines[8].name, "D8", "named only when asked");
    cap(&mut s, K::NameByRoles);
    assert_eq!(s.capture.settings.lines[8].name, "SCL2");
    assert_eq!(s.capture.settings.rate_hz, 10_000_000, "8 MS/s wanted: the next step");
    cap(&mut s, K::RemoveBus(4));
    assert_eq!(s.capture.settings.lines[8].name, "D8");
    assert_eq!(s.capture.settings.rate_hz, 2_000_000);
    // a role let go that needs a line: a problem on the buses' field, Start refused there
    cap(
        &mut s,
        K::SetBusPin {
            bus: 1,
            role: "sda".into(),
            line: None,
        },
    );
    let p = s.capture.form(Lang::En).problem.unwrap();
    assert_eq!(p.field, Field::Buses);
    assert!(p.text.contains("SDA"), "{}", p.text);
    assert!(s.apply(Command::Capture(K::Start)).is_err());
    cap(
        &mut s,
        K::SetBusPin {
            bus: 1,
            role: "sda".into(),
            line: Some("D2".into()),
        },
    );
    assert!(s.capture.form(Lang::En).problem.is_none());
    // automatic: none listed, the names given back
    cap(&mut s, K::ClearBuses);
    assert!(s.capture.settings.buses.is_empty());
    assert_eq!(s.capture.settings.lines[1].name, "D1");
}

#[test]
fn the_buses_go_into_the_recording_as_hints_and_the_conditions_judge_it() {
    let mut s = session();
    given(&mut s);
    for key in Conditions::KEYS {
        cap(
            &mut s,
            K::SetCondition {
                key: key.into(),
                on: true,
            },
        );
    }
    cap(&mut s, K::Start);
    assert!(s.step_capture_tasks(), "the capture opened");
    // the recording keeps the buses as hints and the conditions
    let d = s.doc.as_ref().unwrap();
    let names: Vec<&str> = d.lines.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names, ["TX", "SCL", "SDA", "SCLK", "MOSI", "MISO", "CS", "RX"]);
    let h = d.view_hints.as_ref().expect("the hints");
    assert_eq!(h["buses"].as_array().unwrap().len(), 4);
    assert_eq!(h["pins"]["TX"]["baud"], 115200);
    assert_eq!(d.view_conditions, Some(s.capture.settings.conditions));
    assert_eq!(s.hints.len(), 4, "the analysis reads with them");
    run_jobs(&mut s);
    let sum = Summary::of_session(&s);
    let v = sum.verdict.as_ref().expect("judged by the conditions");
    // each bus found (4), no errors, nothing lost
    assert_eq!((v.ok, v.ng), (6, 0), "{v:?} {:?}", sum.buses);
    assert!(v.pass());

    // a bus to measure that is not there: the verdict fails, the condition said
    let mut s = session();
    given(&mut s);
    cap(
        &mut s,
        K::AddBus {
            protocol: "uart".into(),
            speed: Some(9600.0),
        },
    );
    cap(
        &mut s,
        K::SetCondition {
            key: "all_found".into(),
            on: true,
        },
    );
    cap(&mut s, K::Start);
    assert!(s.step_capture_tasks());
    run_jobs(&mut s);
    let sum = Summary::of_session(&s);
    let v = sum.verdict.clone().unwrap();
    assert_eq!(v.ng, 1, "{v:?}");
    assert_eq!(v.failed[0].path, "conditions");
    assert_eq!(v.failed[0].check, "all_found");
    assert!(v.failed[0].reason.contains("uart (D8)"), "{:?}", v.failed[0]);
    assert!(sum.failed(false));
    // its row in the summary (in Japanese, the reason too)
    s.apply(Command::SetLang(Lang::Ja)).unwrap();
    let rows = sum_rows(&s, Lang::Ja);
    assert!(
        rows.iter().any(|r| r.contains("uart (D8) が見つかりません")),
        "{rows:?}"
    );
}

fn sum_rows(s: &Session, lang: Lang) -> Vec<String> {
    Summary::of_session(s).rows(lang).into_iter().map(|r| r.text).collect()
}

#[cfg(feature = "native")]
#[test]
fn a_capture_written_to_a_file_keeps_them_and_opens_with_them() {
    let dir = std::env::temp_dir().join(format!("wsk-view-plan-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let out = dir.join("demo.wireskein");
    let mut s = session();
    given(&mut s);
    cap(
        &mut s,
        K::SetCondition {
            key: "no_loss".into(),
            on: true,
        },
    );
    cap(&mut s, K::SetSaveTo(out.to_string_lossy().into()));
    cap(&mut s, K::Start);
    assert!(s.step_capture_tasks());
    // in the file: view/hints.json and view/conditions.json
    let bytes = std::fs::read(&out).unwrap();
    let h = wireskein_io::wsk::entry(&bytes[..], "view/hints.json").unwrap();
    assert!(String::from_utf8_lossy(&h).contains("wireskein-view-hints/1"));
    let c = wireskein_io::wsk::entry(&bytes[..], "view/conditions.json").unwrap();
    assert_eq!(
        Conditions::of_bytes(&c),
        Some(Conditions {
            no_loss: true,
            ..Default::default()
        })
    );
    // opened afresh: the same hints and conditions, judged
    let mut s2 = session();
    s2.apply(Command::OpenPath {
        path: out.to_string_lossy().into(),
        part: 0,
    })
    .unwrap();
    assert_eq!(s2.hints.len(), 4);
    run_jobs(&mut s2);
    let v = Summary::of_session(&s2).verdict.unwrap();
    assert_eq!((v.ok, v.ng), (1, 0));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn use_for_the_next_capture_brings_the_hints_back() {
    let mut s = session();
    given(&mut s);
    cap(&mut s, K::Start);
    assert!(s.step_capture_tasks());
    run_jobs(&mut s);
    // the form emptied, then the recording's hints put back on the same names, the rate from them
    cap(&mut s, K::ClearBuses);
    cap(&mut s, K::SetRate(1_000));
    let r = s.apply(Command::UseForCapture).unwrap();
    assert_eq!(r, Outcome::Ui(UiAction::Capture));
    let st = &s.capture.settings;
    let p: Vec<&str> = st.buses.iter().map(|b| b.protocol.as_str()).collect();
    assert_eq!(p, ["uart", "i2c", "spi", "uart"]);
    assert_eq!(
        st.buses[1].pins,
        [("scl".into(), "D1".into()), ("sda".into(), "D2".into())]
    );
    assert_eq!(st.buses[0].speed, Some(115200.0));
    assert_eq!(st.rate_hz, 2_000_000);
    // the catalogue's command does the same
    assert_eq!(s.command_for("analysis.use_for_capture"), Some(Command::UseForCapture));
    // nothing open: nothing to use
    let mut s2 = session();
    assert!(s2.apply(Command::UseForCapture).is_err());
}

#[test]
fn presets_keep_what_to_measure_and_the_conditions() {
    let mut s = session();
    given(&mut s);
    cap(
        &mut s,
        K::SetCondition {
            key: "no_errors".into(),
            on: true,
        },
    );
    cap(&mut s, K::SavePreset("demo buses".into()));
    let text = presets_text(&s.capture.presets);
    let back = presets_from_text(&text).unwrap();
    assert_eq!(back[0].settings.buses.len(), 4);
    assert!(back[0].settings.conditions.no_errors);
    // a preset of an older version (no buses, no conditions) reads with none, the rate as it was set
    let old = r#"{"wireskein_presets": 1, "presets": [{"name": "old", "settings": {"source": "demo:counter",
        "rate_hz": 4000000}}]}"#;
    let p: Vec<Preset> = presets_from_text(old).unwrap();
    assert!(p[0].settings.buses.is_empty() && !p[0].settings.conditions.any());
    assert_eq!(p[0].settings.rate_hz, 4_000_000);
    // the start screen's preset: loaded and the settings shown
    let mut s2 = session();
    s2.apply(Command::Capture(K::SetPresets(back))).unwrap();
    let r = s2
        .apply(Command::NewCapture {
            source: None,
            preset: Some("demo buses".into()),
        })
        .unwrap();
    assert_eq!(r, Outcome::Ui(UiAction::Capture));
    s2.step_capture_tasks();
    assert_eq!(s2.capture.settings.buses.len(), 4);
    assert!(s2.capture.device.is_some());
}

#[test]
fn the_start_screen_lists_the_devices_again_and_opens_the_one_of_last_time() {
    let mut s = session();
    // F5 before anything: it never opens a panel instead of capturing. It says why it cannot start (the words
    // every "Capture" button says while greyed) and has the frontends show the setting to put right
    let f5 = s.command_for("capture.start").unwrap();
    assert_eq!(f5, Command::Capture(wireskein_view::capture::CaptureCmd::Start));
    let blocked = s.capture_blocked().expect("nothing to capture from yet");
    assert_eq!(
        (blocked.step, blocked.text.as_str()),
        (wireskein_view::quick::QuickKind::Device, "Choose a device")
    );
    assert!(!s.quick_ready());
    let nudge = s.capture.nudge;
    assert_eq!(s.apply(f5).unwrap_err(), "Choose a device");
    assert_eq!(s.capture.nudge, nudge + 1);
    assert!(s.doc.is_none() && !s.capture.capturing());
    // "New capture" (the menu's) shows the settings and lists the devices
    let new = Command::NewCapture {
        source: None,
        preset: None,
    };
    assert_eq!(s.apply(new).unwrap(), Outcome::Ui(UiAction::Capture));
    s.step_capture_tasks();
    let v = wireskein_view::start::start_view(&s, &["/x/a.wireskein".into()]);
    let buses = v.devices.iter().find(|d| d.source == "demo:buses").unwrap();
    assert_eq!((buses.channels, buses.max_rate_hz), (Some(16), Some(40_000_000)));
    assert!(
        buses.detail.contains("16 channels") && buses.detail.contains("40 MS/s"),
        "{}",
        buses.detail
    );
    assert_eq!(v.recent, ["/x/a.wireskein"]);
    // listed again only every RELIST_S
    assert!(s.capture.relist(10.0));
    s.step_capture_tasks();
    assert!(!s.capture.relist(11.0));
    assert!(s.capture.relist(10.0 + wireskein_view::capture::RELIST_S));
    s.step_capture_tasks();

    // the form of last time (kept by the app): its device opened once a listing finds it
    let mut s2 = session();
    let mut form = s.capture.settings.clone();
    form.source = "demo:buses".into();
    s2.apply(Command::Capture(K::Set(form))).unwrap();
    s2.capture.open_last = true;
    assert!(s2.capture.relist(0.0));
    s2.step_capture_tasks();
    assert_eq!(
        s2.capture.device.as_ref().map(|d| d.source.as_str()),
        Some("demo:buses")
    );
    // a device of the start screen chosen: opened for the form
    let mut s3 = session();
    s3.apply(Command::NewCapture {
        source: Some("demo:counter".into()),
        preset: None,
    })
    .unwrap();
    s3.step_capture_tasks();
    assert_eq!(
        s3.capture.device.as_ref().map(|d| d.source.as_str()),
        Some("demo:counter")
    );
    assert!(wireskein_view::start::device_rows(&s3).iter().any(|d| d.chosen));
}

#[test]
fn the_web_s_demo_is_taken_at_once_as_a_file_s_bytes() {
    // the web's registry: the demo made in place (no thread, no clock), its recording as a WireSkein file's bytes
    let mut s = Session::new();
    s.ask_unsaved = false;
    s.set_capture_registry(wireskein_capture::Registry::new().with(Box::new(wireskein_capture::demo_now::DemoNow)));
    s.capture.as_bytes = true;
    given(&mut s);
    assert_eq!(s.capture.settings.rate_hz, 2_000_000);
    let v = wireskein_view::start::setup_view(&s);
    assert_eq!(v["buses"].as_array().unwrap().len(), 4);
    assert_eq!(v["lines"][1]["name"], "SCL");
    assert_eq!(v["lines"][1]["role"], "scl");
    assert_eq!(v["can_start"], true);
    cap(
        &mut s,
        K::SetCondition {
            key: "no_loss".into(),
            on: true,
        },
    );
    cap(&mut s, K::Start);
    assert!(s.step_capture_tasks());
    let d = s.doc.as_ref().unwrap();
    let wireskein_view::document::Source::Bytes { bytes, .. } = &d.source else {
        panic!("as bytes")
    };
    assert!(wireskein_io::wsk::entry(&bytes[..], "view/hints.json").is_ok());
    assert!(wireskein_io::wsk::entry(&bytes[..], "view/conditions.json").is_ok());
    assert_eq!(d.n_ticks, 200_000);
    assert_eq!(s.hints.len(), 4);
}

/// The demo device of a desktop (streaming, `demo::Demo`) and of the web (`demo_now::DemoNow`) as the guides walk
/// them (bench/notes/2026-12-17-gui-flow.ja.md §4.4 C4, C6, C7): the same trigger's row, the UARTs' lines TX and RX,
/// the recording named `demo-buses-N.wireskein` in both.
#[test]
fn the_demo_has_a_trigger_tx_and_rx_and_the_same_names_in_both_apps() {
    let desktop = session();
    let mut web = Session::new();
    web.ask_unsaved = false;
    web.set_capture_registry(wireskein_capture::Registry::new().with(Box::new(wireskein_capture::demo_now::DemoNow)));
    web.capture.as_bytes = true;
    let mut titles = vec![];
    for mut s in [desktop, web] {
        given(&mut s);
        // the trigger's row: none at first (at once), its kinds as the web's demo has them
        let v = wireskein_view::start::setup_view(&s);
        assert_eq!(v["triggers"], serde_json::json!(["rise", "fall", "high", "low"]));
        assert_eq!(v["trigger"], serde_json::Value::Null);
        // the UARTs' lines by their direction, a choice of TX / RX on each
        assert_eq!(v["buses"][0]["pins"][0]["name"], "TX");
        assert_eq!(v["buses"][3]["pins"][0]["name"], "RX");
        assert_eq!(v["buses"][0]["pins"][0]["names"], serde_json::json!(["TX", "RX"]));
        assert_eq!(v["buses"][1]["pins"][0]["names"], serde_json::json!([]));
        // a capture with a trigger on CS falling: the recording begins there
        cap(
            &mut s,
            K::SetTrigger(Some(wireskein_view::capture::Trigger {
                line: "D6".into(),
                kind: "fall".into(),
            })),
        );
        let f = s.capture.form(Lang::En);
        assert!(f.problem.is_none(), "{:?}", f.problem);
        cap(&mut s, K::Start);
        assert!(s.step_capture_tasks());
        let d = s.doc.as_ref().unwrap();
        assert!(d.lines.iter().any(|l| l.name == "CS"));
        titles.push(d.title.clone());
        assert_eq!(s.capture.run.as_ref().unwrap().name, d.title);
    }
    // both named alike: demo-buses-N.wireskein, N counted in the app (each capture its own)
    for t in &titles {
        let n = t
            .strip_prefix("demo-buses-")
            .and_then(|r| r.strip_suffix(".wireskein"))
            .and_then(|n| n.parse::<u64>().ok());
        assert!(n.is_some_and(|n| n >= 1), "{t}");
    }
    assert_ne!(titles[0], titles[1]);
    use wireskein_view::capture::capture_name;
    assert_eq!(capture_name("demo:buses", 1), "demo-buses-1.wireskein");
    assert_eq!(
        capture_name("demo:buses?lines=8&pace=fast", 3),
        "demo-buses-3.wireskein"
    );
    assert_eq!(capture_name("oep:oep://3c8a1f", 2), "oep-3c8a1f-2.wireskein");
    assert_eq!(
        capture_name("sigrok:fx2lafw:conn=1.7?cli=sigrok-cli", 4),
        "sigrok-fx2lafw-conn-1.7-4.wireskein"
    );
    assert_eq!(capture_name("", 5), "capture-5.wireskein");
}

/// A UART's line named by its direction (C6): added ones take TX then RX, a choice swaps them (each line named
/// again, not RX2), one the user named stays, a name it does not offer is refused, and hints keep the choice.
#[test]
fn a_uart_s_line_is_tx_or_rx_as_chosen() {
    let mut s = session();
    cap(&mut s, K::OpenDevice("demo:counter".into()));
    s.step_capture_tasks();
    for _ in 0..2 {
        cap(
            &mut s,
            K::AddBus {
                protocol: "uart".into(),
                speed: Some(9600.0),
            },
        );
    }
    let names = |s: &Session| {
        s.capture.settings.lines[..2]
            .iter()
            .map(|l| l.name.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(names(&s), ["D0", "D1"], "named only when asked");
    cap(&mut s, K::NameByRoles);
    assert_eq!(names(&s), ["TX", "RX"]);
    // swapped: TX and RX again, on the other lines
    let name = |bus: usize, n: Option<&str>| K::SetBusName {
        bus,
        role: "data".into(),
        name: n.map(String::from),
    };
    cap(&mut s, name(0, Some("RX")));
    cap(&mut s, name(1, Some("TX")));
    assert_eq!(names(&s), ["RX", "TX"]);
    let v = wireskein_view::start::setup_view(&s);
    assert_eq!(v["buses"][0]["pins"][0]["name"], "RX");
    // the hints by those names, and back with the choice kept
    let st = s.capture.settings.clone();
    let back = wireskein_view::plan::buses_of_hints(&wireskein_view::plan::hints(&st), &st.lines, &Default::default());
    assert_eq!(back, st.buses);
    // a name the user gave stays
    cap(
        &mut s,
        K::NameLine {
            id: "D1".into(),
            name: "GPS".into(),
        },
    );
    cap(&mut s, name(1, Some("RX")));
    assert_eq!(names(&s), ["RX", "GPS"]);
    // one it does not offer: refused, said why; none: back to its default
    let e = s.apply(Command::Capture(name(0, Some("MOSI")))).unwrap_err();
    assert!(e.contains("TX, RX"), "{e}");
    cap(&mut s, name(0, None));
    // a preset of before (no names kept): the UARTs TX and RX by their order
    let mut old = s.capture.settings.clone();
    for b in &mut old.buses {
        b.names.clear();
    }
    assert_eq!(wireskein_view::plan::base_name(&old, 0, "data"), "TX");
    assert_eq!(wireskein_view::plan::base_name(&old, 1, "data"), "RX");
}
