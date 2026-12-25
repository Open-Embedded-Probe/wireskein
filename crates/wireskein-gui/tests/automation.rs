//! The app without a window (egui_kittest): the automation API end to end (a real socket on 127.0.0.1, the token
//! file, the checks of the Host, the Origin and the token, commands and their outcomes, a command waiting for its
//! jobs, the tabs), the measurements' limits, the delay between two lines and the pattern in stages drawn in both
//! languages, the tabs renamed and moved.

use eframe::egui;
use egui_kittest::Harness;
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::TcpStream;
use wireskein_gui::App;
use wireskein_gui::app::Tab;
use wireskein_gui::args::Args;
use wireskein_view::Lang;
use wireskein_view::command::Command;

fn args() -> Args {
    Args {
        lines: 4,
        size: (1400.0, 900.0),
        no_config: true,
        ..Default::default()
    }
}

fn harness(mut app: App) -> Harness<'static, App> {
    // (folded at first: here what is on the band is pressed)
    app.s.screen.folded = false;
    Harness::builder()
        .with_size(egui::vec2(1400.0, 900.0))
        .with_max_steps(10_000)
        .with_accessibility_check(false)
        .build_ui_state(|ui, app: &mut App| app.frame(ui), app)
}

fn settle(h: &mut Harness<'static, App>) {
    for _ in 0..400 {
        h.step();
        if !h.state().s.busy() {
            break;
        }
    }
    h.run_steps(3);
}

fn front(h: &mut Harness<'static, App>, t: Tab) {
    h.state_mut().show_tab(t);
    h.run_steps(2);
}

/// An HTTP request as a program sends it: (status, JSON body).
fn http(port: u16, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> (u16, Value) {
    let mut c = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let mut req = format!("{method} {path} HTTP/1.1\r\nContent-Length: {}\r\n", body.len());
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    req.push_str(body);
    c.write_all(req.as_bytes()).unwrap();
    let mut out = String::new();
    c.read_to_string(&mut out).unwrap();
    let code: u16 = out.split_whitespace().nth(1).unwrap().parse().unwrap();
    let body = out.split_once("\r\n\r\n").map(|x| x.1).unwrap_or("");
    (code, serde_json::from_str(body).unwrap_or(Value::Null))
}

#[test]
fn the_automation_api_end_to_end() {
    let dir = std::env::temp_dir().join(format!("wireskein-gui-remote-{}", std::process::id()));
    let file = dir.join("gui-remote.json");
    let mut a = args();
    a.synth = Some(50_000);
    a.listen = true;
    a.listen_file = Some(file.clone());
    let app = App::headless(a);
    let mut h = harness(app);
    settle(&mut h);
    // the token file: the URL, the port, the token; only the user can read it
    let info: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    let port = info["port"].as_u64().unwrap() as u16;
    let token = info["token"].as_str().unwrap().to_string();
    assert_eq!(info["url"], json!(format!("http://127.0.0.1:{port}")));
    assert_eq!(token.len(), 64);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0, "{mode:o}");
    }
    // a program asks while the frame runs (each request answered in a frame)
    let t = token.clone();
    let client = std::thread::spawn(move || {
        let host = format!("127.0.0.1:{port}");
        let auth = format!("Bearer {t}");
        let ok = [("Host", host.as_str()), ("Authorization", auth.as_str())];
        let mut out = vec![];
        // refused: no token, a wrong one, another Host, a browser's page
        out.push(http(port, "GET", "/api/info", &[("Host", &host)], "").0);
        out.push(
            http(
                port,
                "GET",
                "/api/info",
                &[("Host", &host), ("Authorization", "Bearer nope")],
                "",
            )
            .0,
        );
        out.push(
            http(
                port,
                "GET",
                "/api/info",
                &[("Host", "evil.example:80"), ("Authorization", &auth)],
                "",
            )
            .0,
        );
        let mut browser = ok.to_vec();
        browser.push(("Origin", "http://evil.example"));
        out.push(http(port, "GET", "/api/info", &browser, "").0);
        // let in
        let (code, info) = http(port, "GET", "/api/info", &ok, "");
        assert_eq!(
            (code, info["app"].clone(), info["api"].clone()),
            (200, json!("wireskein-gui"), json!(1))
        );
        let (_, st) = http(port, "GET", "/api/state", &ok, "");
        assert_eq!(st["recording"]["lines"].as_array().unwrap().len(), 4);
        // commands as the core's JSON: a range shown, a marker, cursors
        let (code, r) = http(
            port,
            "POST",
            "/api/command",
            &ok,
            r#"[{"ShowRange": {"t0": 1000.0, "t1": 5000.0}}, {"AddMarker": {"t": 2000, "name": "from a program"}}]"#,
        );
        assert_eq!((code, r["ok"].clone()), (200, json!(true)), "{r}");
        let (_, st) = http(port, "GET", "/api/state", &ok, "");
        assert_eq!(st["view"]["focused"]["from"]["t"], json!(1000));
        assert_eq!(st["markers"][0]["name"], json!("from a program"));
        // analysed again, answered once done
        let (code, r) = http(
            port,
            "POST",
            "/api/command",
            &ok,
            r#"{"command": {"Analyze": {"hints": {}}}, "wait": true}"#,
        );
        assert_eq!((code, r["busy"].clone()), (200, json!(false)), "{r}");
        let (_, c) = http(port, "GET", "/api/claims", &ok, "");
        assert!(c["claims"].is_array());
        // the measurements of a range
        let (code, m) = http(port, "GET", "/api/measure?t0=0&t1=20000&lines=D0", &ok, "");
        assert_eq!(code, 200, "{m}");
        assert_eq!(m["lines"][0]["name"], json!("D0"));
        // a panel brought forward (what only the frontend does)
        let (code, _) = http(port, "POST", "/api/command", &ok, r#"{"Ui": "ShowDelays"}"#);
        assert_eq!(code, 200);
        // the tabs: a new one, named, the first asked by its index
        let (code, t) = http(port, "POST", "/api/tab", &ok, r#"{"new": true}"#);
        assert_eq!((code, t["tabs"].as_array().unwrap().len()), (200, 2));
        let (_, t) = http(port, "POST", "/api/tab", &ok, r#"{"rename": 1, "name": "second"}"#);
        assert_eq!(t["tabs"][1]["title"], json!("second"));
        let (_, st) = http(port, "GET", "/api/state?tab=0", &ok, "");
        assert_eq!(st["markers"][0]["name"], json!("from a program"));
        let (_, st) = http(port, "GET", "/api/state", &ok, "");
        assert_eq!(st["recording"], Value::Null);
        assert_eq!(http(port, "GET", "/api/state?tab=9", &ok, "").0, 404);
        // a command refused, said why
        let (code, r) = http(port, "POST", "/api/command", &ok, r#"{"OpenPart": 3}"#);
        assert_eq!((code, r["ok"].clone()), (422, json!(false)));
        out
    });
    let mut frames = 0;
    while !client.is_finished() {
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(2));
        frames += 1;
        assert!(frames < 20_000, "the client did not finish");
    }
    let refused = client.join().expect("the client's checks");
    assert_eq!(refused, vec![401, 401, 403, 403]);
    // what the API did is the app's: the delays' panel brought forward, the tabs
    h.run_steps(2);
    let app = h.state();
    let first = app.tabs[0].parked.as_ref().map_or(&app.s, |p| &p.s);
    assert!(
        wireskein_gui::shell::tools_open(first).contains(&Tab::Delays),
        "{:?}",
        first.screen
    );
    assert_eq!(app.tabs.len(), 2);
    // stopped: the file taken away
    h.state_mut().set_remote(&egui::Context::default(), false);
    assert!(!file.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn limits_delays_and_stages_draw_in_both_languages() {
    use wireskein_view::delay::{DelayCmd, EdgeSel};
    use wireskein_view::limits::Quantity;
    use wireskein_view::pattern::{Edge, Level, PatternCmd};
    use wireskein_view::stats::{MeasureCmd, Scope};
    let mut a = args();
    a.synth = Some(100_000);
    let app = App::headless(a);
    let mut h = harness(app);
    settle(&mut h);
    for lang in [Lang::En, Lang::Ja] {
        h.state_mut().s.apply(Command::SetLang(lang)).unwrap();
        front(&mut h, Tab::Stats);
        let s = &mut h.state_mut().s;
        s.apply(Command::Measure(MeasureCmd::Scope(Scope::Whole))).unwrap();
        s.apply(Command::Measure(MeasureCmd::LimitText {
            line: "D0".into(),
            quantity: Quantity::High,
            min: "".into(),
            max: "1ns".into(),
        }))
        .unwrap();
        s.apply(Command::Measure(MeasureCmd::Show {
            line: "D1".into(),
            quantity: Quantity::Duty,
            on: false,
        }))
        .unwrap();
        settle(&mut h);
        front(&mut h, Tab::Stats);
        let v = h.state().s.measure_view();
        assert!(v.fails_total > 0, "{v:?}");
        // Alt+L: the next failure, its cursors placed
        h.key_press_modifiers(egui::Modifiers::ALT, egui::Key::L);
        h.run_steps(2);
        assert!(h.state().s.measures.cur_fail.is_some(), "{:?}", h.state().s.last_error);
        // the minimap marks them (the waveform drawn)
        let o = h.state().s.overview(800).unwrap();
        assert!(
            o.marks
                .iter()
                .any(|m| m.kind == wireskein_view::overview::MarkKind::Limit)
        );
        // the delay of D0's rising edges to D1's next change, with a limit
        let s = &mut h.state_mut().s;
        s.apply(Command::Delays(DelayCmd::From {
            line: Some("D0".into()),
            edge: EdgeSel::Rising,
        }))
        .unwrap();
        s.apply(Command::Delays(DelayCmd::To {
            line: Some("D1".into()),
            edge: EdgeSel::Any,
        }))
        .unwrap();
        s.apply(Command::Delays(DelayCmd::LimitText {
            min: "1ns".into(),
            max: "".into(),
        }))
        .unwrap();
        settle(&mut h);
        front(&mut h, Tab::Delays);
        h.run_steps(2);
        assert!(h.state().s.delay_view().is_some_and(|v| v.n > 0));
        h.state_mut().s.apply(Command::Delays(DelayCmd::Show(1))).unwrap();
        h.run_steps(2);
        // a pattern in two stages
        let s = &mut h.state_mut().s;
        s.apply(Command::Pattern(PatternCmd::Clear)).unwrap();
        s.apply(Command::Pattern(PatternCmd::Term {
            line: "D0".into(),
            level: Level::X,
            edge: Edge::Rising,
        }))
        .unwrap();
        s.apply(Command::Pattern(PatternCmd::AddStage)).unwrap();
        s.apply(Command::Pattern(PatternCmd::StageTerm {
            stage: 0,
            line: "D1".into(),
            level: Level::X,
            edge: Edge::Any,
        }))
        .unwrap();
        s.apply(Command::Pattern(PatternCmd::Scope(Scope::Whole))).unwrap();
        s.apply(Command::Pattern(PatternCmd::Run)).unwrap();
        settle(&mut h);
        front(&mut h, Tab::Pattern);
        let f = h.state().s.pattern.found.as_ref().unwrap();
        assert!(f.count > 0 && f.ends.len() == f.hits.len());
    }
}

#[test]
fn tabs_renamed_and_moved() {
    let mut a = args();
    a.synth = Some(20_000);
    let app = App::headless(a);
    let mut h = harness(app);
    settle(&mut h);
    let app = h.state_mut();
    app.new_tab();
    app.new_tab();
    assert_eq!(app.active_tab(), 2);
    let keys: Vec<u64> = app.tabs.iter().map(|t| t.key).collect();
    // named: shown in place of the recording's title; empty: its title again
    app.rename_tab(0, Some("first".into()));
    assert_eq!(app.tab_title(0), "first");
    app.rename_tab(0, Some("  ".into()));
    assert!(app.tab_title(0).starts_with("synth"), "{}", app.tab_title(0));
    app.rename_tab(0, Some("first".into()));
    // moved: the one in front stays in front
    app.move_tab(0, 2);
    assert_eq!(
        app.tabs.iter().map(|t| t.key).collect::<Vec<_>>(),
        vec![keys[1], keys[2], keys[0]]
    );
    assert_eq!(app.active_key(), keys[2]);
    assert_eq!(app.tab_title(2), "first");
    // a drop's place: before the first tab whose middle is right of it
    assert_eq!(wireskein_gui::tabs::drop_index(&[10.0, 50.0, 90.0], 60.0), 2);
    assert_eq!(wireskein_gui::tabs::drop_index(&[10.0, 50.0, 90.0], 0.0), 0);
    assert_eq!(wireskein_gui::tabs::drop_index(&[10.0, 50.0, 90.0], 99.0), 3);
    // renamed in the bar: the command opens the field on the tab in front; drawn in both languages
    h.state_mut().s.apply(Command::SetLang(Lang::Ja)).unwrap();
    let r = h
        .state_mut()
        .s
        .apply(Command::Ui(wireskein_view::command::UiAction::RenameTab));
    let o = r.unwrap();
    let mut cx = h.state_mut().ctx();
    cx.outcome(Ok(o));
    h.run_steps(2);
    assert!(h.state().renaming.is_some());
    h.run_steps(2);
}
