//! The app without a window (egui_kittest): the automation API's picture of a view and its events end to end (a
//! real socket on 127.0.0.1), and a tab drawn in a window of its own beside the main one.

use eframe::egui;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::time::Duration;
use wireskein_gui::App;
use wireskein_gui::args::Args;
use wireskein_view::command::Command;

fn args() -> Args {
    Args {
        lines: 4,
        size: (1400.0, 900.0),
        no_config: true,
        lang: Some("en".into()),
        ..Default::default()
    }
}

fn harness(app: App) -> Harness<'static, App> {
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

/// A request as a program sends it: (status, content type, body).
fn raw(port: u16, token: &str, method: &str, path: &str, body: &str) -> (u16, String, Vec<u8>) {
    let mut c = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    c.write_all(req.as_bytes()).unwrap();
    let mut out = vec![];
    c.read_to_end(&mut out).unwrap();
    let split = out.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let head = String::from_utf8_lossy(&out[..split]).to_string();
    let code: u16 = head.split_whitespace().nth(1).unwrap().parse().unwrap();
    let kind = head
        .lines()
        .find_map(|l| l.strip_prefix("Content-Type: "))
        .unwrap_or("")
        .to_string();
    (code, kind, out[split + 4..].to_vec())
}

fn http(port: u16, token: &str, method: &str, path: &str, body: &str) -> (u16, Value) {
    let (code, _, b) = raw(port, token, method, path, body);
    (code, serde_json::from_slice(&b).unwrap_or(Value::Null))
}

/// A PNG's width, height and RGBA pixels (as `png::encode` writes it: one IDAT, filters none and up).
fn decode_png(png: &[u8]) -> (usize, usize, Vec<u8>) {
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    let w = u32::from_be_bytes(png[16..20].try_into().unwrap()) as usize;
    let h = u32::from_be_bytes(png[20..24].try_into().unwrap()) as usize;
    let len = u32::from_be_bytes(png[33..37].try_into().unwrap()) as usize;
    assert_eq!(&png[37..41], b"IDAT");
    let z = miniz_oxide::inflate::decompress_to_vec_zlib(&png[41..41 + len]).unwrap();
    assert_eq!(z.len(), (w * 4 + 1) * h);
    let mut px = vec![0u8; w * h * 4];
    for y in 0..h {
        let row = &z[y * (w * 4 + 1)..(y + 1) * (w * 4 + 1)];
        for x in 0..w * 4 {
            let above = if y > 0 { px[(y - 1) * w * 4 + x] } else { 0 };
            px[y * w * 4 + x] = match row[0] {
                0 => row[1 + x],
                2 => row[1 + x].wrapping_add(above),
                f => panic!("filter {f}"),
            };
        }
    }
    (w, h, px)
}

/// How many colours a picture has (a waveform drawn has many; an empty panel one or two).
fn colours(px: &[u8]) -> usize {
    let mut seen = std::collections::HashSet::new();
    for &[r, g, b, _] in px.as_chunks::<4>().0 {
        seen.insert([r, g, b]);
    }
    seen.len()
}

/// The events of a stream read until one of `kind` comes (or the time is up): its JSON.
fn sse_until(r: &mut BufReader<TcpStream>, kind: &str) -> Option<Value> {
    let mut event = String::new();
    let mut line = String::new();
    loop {
        line.clear();
        if r.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let l = line.trim_end();
        if let Some(e) = l.strip_prefix("event: ") {
            event = e.to_string();
        } else if let Some(d) = l.strip_prefix("data: ")
            && event == kind
        {
            return serde_json::from_str(d).ok();
        }
    }
}

#[test]
fn the_view_as_png_and_the_events_through_the_api() {
    let dir = std::env::temp_dir().join(format!("wireskein-gui-windows-{}", std::process::id()));
    let file = dir.join("gui-remote.json");
    let mut a = args();
    a.synth = Some(50_000);
    a.listen = true;
    a.listen_file = Some(file.clone());
    let app = App::headless(a);
    let mut h = harness(app);
    settle(&mut h);
    let info: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    let port = info["port"].as_u64().unwrap() as u16;
    let token = info["token"].as_str().unwrap().to_string();
    let dump = std::env::var_os("WIRESKEIN_TEST_PNG").map(std::path::PathBuf::from);
    let client = std::thread::spawn(move || {
        let t = token.as_str();
        // the view as it is shown: a PNG of the waveform's size
        let (code, kind, png) = raw(port, t, "GET", "/api/screenshot", "");
        assert_eq!(
            (code, kind.as_str()),
            (200, "image/png"),
            "{}",
            String::from_utf8_lossy(&png)
        );
        let (w, hh, px) = decode_png(&png);
        assert!(w > 600 && hh > 300, "{w} x {hh}");
        assert!(colours(&px) > 20, "{} colours", colours(&px));
        // a range and a size of its own: the view the user sees stays as it is
        let (_, before) = http(port, t, "GET", "/api/state", "");
        let (code, _, png) = raw(
            port,
            t,
            "GET",
            "/api/screenshot?t0=1000&t1=3000&width=640&height=300",
            "",
        );
        assert_eq!(code, 200);
        let (w, hh, px) = decode_png(&png);
        assert_eq!((w, hh), (640, 300));
        assert!(colours(&px) > 10);
        if let Some(p) = &dump {
            std::fs::write(p, &png).unwrap();
        }
        let (_, after) = http(port, t, "GET", "/api/state", "");
        assert_eq!(before["view"], after["view"]);
        // twice the pixels a point
        let (_, _, png) = raw(
            port,
            t,
            "GET",
            "/api/screenshot?from=1ms&to=2ms&width=400&height=200&scale=2",
            "",
        );
        assert_eq!(decode_png(&png).0, 800);
        // refused: a bad size, no such tab
        assert_eq!(http(port, t, "GET", "/api/screenshot?width=-3", "").0, 400);
        assert_eq!(http(port, t, "GET", "/api/screenshot?tab=7", "").0, 404);
        assert_eq!(http(port, t, "GET", "/api/screenshot?view=99", "").0, 400);
        // a panel: the persistence of the first analog line (800 x 600 points unless asked), the measurements table at
        // a size and scale of its own; one not a panel refused, with the names
        let (code, kind, png) = raw(port, t, "GET", "/api/screenshot?panel=persist", "");
        assert_eq!(
            (code, kind.as_str()),
            (200, "image/png"),
            "{}",
            String::from_utf8_lossy(&png)
        );
        let (w, hh, px) = decode_png(&png);
        assert_eq!((w, hh), (800, 600));
        assert!(colours(&px) > 10, "{} colours", colours(&px));
        let (code, _, png) = raw(
            port,
            t,
            "GET",
            "/api/screenshot?panel=stats&width=500&height=400&scale=2",
            "",
        );
        assert_eq!(code, 200);
        assert_eq!(decode_png(&png).0, 1000);
        let (code, r) = http(port, t, "GET", "/api/screenshot?panel=nothing", "");
        assert_eq!(code, 400);
        assert!(r["error"].as_str().unwrap().contains("persist"), "{r}");
        assert_eq!(http(port, t, "GET", "/api/screenshot?panel=terminal-x", "").0, 400);

        // events: a long poll waits for a marker added
        let since = {
            let (_, r) = http(port, t, "GET", "/api/events?timeout=0", "");
            r["next"].as_u64().unwrap()
        };
        let poll = std::thread::spawn(move || {
            let tok = info["token"].as_str().unwrap().to_string();
            http(
                port,
                &tok,
                "GET",
                &format!("/api/events?since={since}&kinds=marker&timeout=20"),
                "",
            )
        });
        std::thread::sleep(Duration::from_millis(200));
        let (code, _) = http(
            port,
            t,
            "POST",
            "/api/command",
            r#"{"AddMarker": {"t": 2500, "name": "seen"}}"#,
        );
        assert_eq!(code, 200);
        let (code, r) = poll.join().unwrap();
        assert_eq!(code, 200, "{r}");
        let e = &r["events"][0];
        assert_eq!(
            (e["kind"].clone(), e["name"].clone(), e["tab"].clone()),
            (json!("marker"), json!("seen"), json!(0))
        );
        assert_eq!(e["at"]["t"], json!(2500));
        assert!(r["next"].as_u64().unwrap() > since);
        // nothing of a kind asked for: the poll's time runs out, empty
        let (_, r) = http(port, t, "GET", "/api/events?kinds=capture_end&timeout=0.3", "");
        assert_eq!(r["events"], json!([]));
        assert_eq!(http(port, t, "GET", "/api/events?kinds=nope", "").0, 400);
        // a stream of them: the view moved, the analysis done, the tabs
        let mut c = TcpStream::connect(("127.0.0.1", port)).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
        write!(
            c,
            "GET /api/events HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {t}\r\nAccept: text/event-stream\r\n\r\n"
        )
        .unwrap();
        let mut r = BufReader::new(c);
        let mut status = String::new();
        r.read_line(&mut status).unwrap();
        assert!(status.contains("200"), "{status}");
        http(
            port,
            t,
            "POST",
            "/api/command",
            r#"{"ShowRange": {"t0": 4000.0, "t1": 9000.0}}"#,
        );
        let v = sse_until(&mut r, "view").expect("a view event");
        assert_eq!(v["from"]["t"], json!(4000));
        http(port, t, "POST", "/api/command", r#"{"Analyze": {"hints": {}}}"#);
        let a = sse_until(&mut r, "analysis").expect("an analysis event");
        assert!(a["claims"].is_u64());
        http(port, t, "POST", "/api/tab", r#"{"new": true}"#);
        let tabs = sse_until(&mut r, "tabs").expect("a tabs event");
        assert_eq!(tabs["tabs"].as_array().unwrap().len(), 2);
        // the new tab has nothing to draw
        assert_eq!(http(port, t, "GET", "/api/screenshot", "").0, 409);
        // the first, behind, drawn from its own state
        let (code, _, png) = raw(port, t, "GET", "/api/screenshot?tab=0&width=500&height=200", "");
        assert_eq!(code, 200);
        assert_eq!(decode_png(&png).0, 500);
    });
    let mut frames = 0;
    while !client.is_finished() {
        h.step();
        std::thread::sleep(Duration::from_millis(2));
        frames += 1;
        assert!(frames < 30_000, "the client did not finish");
    }
    client.join().expect("the client's checks");
    h.state_mut().set_remote(&egui::Context::default(), false);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_tab_drawn_in_a_window_of_its_own() {
    let mut a = args();
    a.synth = Some(30_000);
    let app = App::headless(a);
    let mut h = harness(app);
    settle(&mut h);
    // a second tab with a recording of its own
    let app = h.state_mut();
    app.new_tab();
    app.s
        .apply(Command::OpenSynth {
            changes: 20_000,
            lines: 3,
        })
        .unwrap();
    settle(&mut h);
    let first = h.state().tabs[0].key;
    // the first (behind) in a window of its own: both drawn, each from its own state
    h.state_mut().detach_tab(0);
    h.run_steps(3);
    let app = h.state();
    assert!(app.tabs[0].window.is_some() && app.active_tab() == 1);
    let parked = app.tabs[0].parked.as_ref().expect("still parked between frames");
    assert!(!parked.ui.wave_rects.is_empty(), "the window's waveform drawn");
    assert!(!app.t.wave_rects.is_empty(), "the main window's waveform drawn");
    assert_eq!(parked.s.doc.as_ref().unwrap().lines.len(), 4);
    assert_eq!(app.s.doc.as_ref().unwrap().lines.len(), 3);
    let _ = h.get_by_label("Back into the main window");
    // drawn from its own parts frame after frame, never brought to the front for it: its status line (its own
    // recording's 4 lines, the main one's 3), its prompt kept and drawn
    let swaps = h.state().swaps;
    h.state_mut().tabs[0].parked.as_mut().unwrap().ui.prompt = Some(wireskein_gui::app::Prompt::Save {
        what: wireskein_gui::app::SaveWhat::Text { text: "x".into() },
        path: "never-written.txt".into(),
    });
    h.run_steps(3);
    assert_eq!(h.state().swaps, swaps);
    assert!(
        h.query_all_by_label_contains(" · 4 · ").count() >= 1,
        "the window's status line"
    );
    assert!(
        h.query_all_by_label_contains(" · 3 · ").count() >= 1,
        "the main window's status line"
    );
    assert!(h.state().tabs[0].parked.as_ref().unwrap().ui.prompt.is_some());
    assert!(h.state().t.prompt.is_none());
    h.state_mut().tabs[0].parked.as_mut().unwrap().ui.prompt = None;
    // what every tab shares, changed in the window's tab, carried into the one in front (and back again)
    let snap = h.state().s.snap;
    h.state_mut()
        .tab_parts(0)
        .unwrap()
        .0
        .s
        .apply(Command::SetSnap(!snap))
        .unwrap();
    h.run_steps(2);
    assert_eq!(h.state().s.snap, !snap);
    h.state_mut().s.apply(Command::SetSnap(snap)).unwrap();
    h.run_steps(2);
    assert_eq!(h.state().tabs[0].parked.as_ref().unwrap().s.snap, snap);
    assert_eq!(h.state().swaps, swaps);
    // what is chosen in its window done from its own parts too, never brought to the front (§18.141): a file
    // saved from its prompt, the frontend's actions (a panel into its dock, its open prompt, a range to save
    // without one said in the status line), a picture of its view too (§18.145)
    use wireskein_gui::app::{Prompt, SaveWhat, Tab};
    use wireskein_view::command::UiAction;
    let saved = std::env::temp_dir().join(format!("wsk-window-save-{}.txt", std::process::id()));
    h.state_mut().prompt_go_at(
        0,
        Prompt::Save {
            what: SaveWhat::Text {
                text: "from its window".into(),
            },
            path: saved.to_string_lossy().into(),
        },
    );
    assert_eq!(std::fs::read_to_string(&saved).unwrap(), "from its window");
    let _ = std::fs::remove_file(&saved);
    let wkey = h.state().tabs[0].key;
    let main_settings = h.state().dock.find_tab(&Tab::AnalysisSettings).is_some();
    let ctx = egui::Context::default();
    for a in [UiAction::AnalysisSettings, UiAction::OpenFile, UiAction::ExportRange] {
        h.state_mut().action_at(0, Some(wkey), a, &ctx);
    }
    let app = h.state();
    let p = app.tabs[0].parked.as_ref().unwrap();
    assert!(p.dock.find_tab(&Tab::AnalysisSettings).is_some());
    assert!(matches!(p.ui.prompt, Some(Prompt::Open { .. })));
    assert!(app.t.prompt.is_none());
    assert_eq!(app.dock.find_tab(&Tab::AnalysisSettings).is_some(), main_settings);
    assert_eq!(app.swaps, swaps);
    h.state_mut().tabs[0].parked.as_mut().unwrap().ui.prompt = None;
    h.run_steps(2);
    assert_eq!(h.state().swaps, swaps);
    // its parts reached without bringing it to the front (its panels drawn from them)
    let (cx, _) = h.state_mut().tab_parts(0).unwrap();
    assert_eq!(cx.s.doc.as_ref().unwrap().lines.len(), 4);
    // its results list into a window of the OS's: the tab's own, not the main window's tab's
    let l = h.state().tabs[0].parked.as_ref().unwrap().s.lists[0].id.0;
    h.state_mut().tabs[0].parked.as_mut().unwrap().ui.detach.push(l);
    h.run_steps(3);
    assert_eq!(h.state().tabs[0].parked.as_ref().unwrap().ui.os_lists, vec![l]);
    assert!(h.state().t.os_lists.is_empty());
    // its jobs go on while it is in its window
    let tab0 = h.state().tabs.iter().position(|t| t.key == first).unwrap();
    h.state_mut()
        .with_tab(tab0, |a| {
            a.s.apply(Command::Analyze {
                hints: Default::default(),
            })
        })
        .unwrap();
    for _ in 0..2000 {
        h.step();
        let p = h.state().tabs[tab0].parked.as_ref().unwrap();
        if p.s.analysis().is_some() && !p.s.busy() {
            break;
        }
    }
    assert!(h.state().tabs[tab0].parked.as_ref().unwrap().s.analysis().is_some());
    // a picture of the tab in its window, from its parts: not brought to the front, its views as they were
    let swaps = h.state().swaps;
    let views = h.state().tabs[tab0].parked.as_ref().unwrap().s.views.len();
    let front_views = h.state().s.views.len();
    let shot = h.state_mut().view_image_at(
        tab0,
        &wireskein_gui::shot::ViewShot {
            size: Some((500.0, 200.0)),
            ..Default::default()
        },
    );
    let (px, w, _) = shot.unwrap();
    assert_eq!(w, 500);
    assert!(px.chunks(4).any(|p| p != &px[..4]), "something drawn");
    // its Save the view as PNG: the picture in the tab's own save prompt, the one in front's left alone
    h.state_mut().action_at(tab0, Some(wkey), UiAction::ExportPng, &ctx);
    let p = h.state().tabs[tab0].parked.as_ref().unwrap();
    assert!(matches!(
        &p.ui.prompt,
        Some(Prompt::Save {
            what: SaveWhat::Png { .. },
            ..
        })
    ));
    assert_eq!(p.s.views.len(), views);
    assert!(h.state().t.prompt.is_none());
    assert_eq!(h.state().s.views.len(), front_views);
    assert_eq!(h.state().swaps, swaps);
    h.state_mut().tabs[tab0].parked.as_mut().unwrap().ui.prompt = None;
    // a panel of it too
    let (_, pw, _) = h
        .state_mut()
        .panel_image_at(tab0, &Tab::AnalysisSettings, (300.0, 200.0), 1.0);
    assert_eq!((pw, h.state().swaps), (300, swaps));
    // the window's button puts it back
    h.get_by_label("Back into the main window").click();
    h.run_steps(3);
    assert!(h.state().tabs[tab0].window.is_none());
    // the one in front in its own window: another comes to the front of the main window
    h.state_mut().detach_tab(1);
    h.run_steps(3);
    let app = h.state();
    assert!(app.tabs[1].window.is_some() && app.active_tab() == 0);
    // the only one left in the main window detached: a new empty one takes its place
    h.state_mut().detach_tab(0);
    h.run_steps(3);
    let app = h.state();
    assert_eq!(app.tabs.len(), 3);
    assert_eq!(app.tabs.iter().filter(|t| t.window.is_some()).count(), 2);
    assert!(app.tabs[app.active_tab()].window.is_none() && app.s.doc.is_none());
    // brought to the front from the API's switch: back in the main window
    h.state_mut().switch_tab(0);
    h.run_steps(2);
    assert!(h.state().tabs[0].window.is_none() && h.state().active_tab() == 0);
    // closed from its window: in the main window, as a tab's ×
    h.state_mut()
        .s
        .apply(Command::SetLang(wireskein_view::Lang::Ja))
        .unwrap();
    h.run_steps(2);
    let _ = h.get_by_label("メインのウィンドウに戻す");
    let n = h.state().tabs.len();
    h.get_all_by_label("タブを閉じる").last().unwrap().click();
    h.run_steps(3);
    if let Some(c) = h.state().s.confirm() {
        assert!(!c.unsaved.title.is_empty());
        h.state_mut().answer_unsaved(wireskein_view::session::Answer::Discard);
        h.run_steps(3);
    }
    assert_eq!(h.state().tabs.len(), n - 1);
}

#[test]
fn several_tabs_in_a_window_moved_between_windows() {
    let mut a = args();
    a.synth = Some(20_000);
    let mut h = harness(App::headless(a));
    settle(&mut h);
    for lines in [3, 5] {
        let app = h.state_mut();
        app.new_tab();
        app.s.apply(Command::OpenSynth { changes: 10_000, lines }).unwrap();
        settle(&mut h);
    }
    let keys: Vec<u64> = h.state().tabs.iter().map(|t| t.key).collect();
    // the first in a window of its own, the second into the same window: one window, two tabs in its bar
    h.state_mut().detach_tab(0);
    h.run_steps(2);
    let w = h.state().tabs[0].window.expect("in a window");
    let i1 = h.state().tabs.iter().position(|t| t.key == keys[1]).unwrap();
    assert_eq!(h.state_mut().move_to_window(i1, Some(w), None), Some(w));
    h.run_steps(3);
    let app = h.state();
    assert_eq!(app.windows.len(), 1);
    assert_eq!(app.windows[0].front, keys[1], "the tab moved in is shown");
    assert_eq!(app.tabs.iter().filter(|t| t.window == Some(w)).count(), 2);
    assert_eq!(app.active_key(), keys[2], "the main window keeps the third");
    assert_eq!(app.s.doc.as_ref().unwrap().lines.len(), 5);
    // the window's bar: the tab not shown brought forward there (as its tab clicked)
    h.state_mut()
        .tab_window_asks
        .push((keys[0], wireskein_gui::tabs::WindowAsk::Front));
    h.run_steps(3);
    assert_eq!(h.state().windows[0].front, keys[0]);
    let p = h.state().tabs[0].parked.as_ref().unwrap();
    assert!(!p.ui.wave_rects.is_empty(), "the tab shown in the window is drawn");
    // dropped on the main window's bar, before the third: back in the main window there
    h.state_mut().place_tab(keys[1], None, Some(keys[2]));
    h.run_steps(2);
    let app = h.state();
    assert!(app.tabs.iter().find(|t| t.key == keys[1]).unwrap().window.is_none());
    let order: Vec<u64> = app.tabs.iter().map(|t| t.key).collect();
    assert_eq!(order, [keys[0], keys[1], keys[2]]);
    // through the API's detach into the window open (its window_id)
    h.state_mut().place_tab(keys[2], Some(w), None);
    h.run_steps(3);
    let app = h.state();
    assert_eq!(app.tabs.iter().filter(|t| t.window == Some(w)).count(), 2);
    assert!(
        app.tabs[app.active_tab()].window.is_none(),
        "the main window shows one of its own"
    );
    // the last tab out of the window: the window goes
    for k in [keys[0], keys[2]] {
        h.state_mut().place_tab(k, None, None);
        h.run_steps(2);
    }
    assert!(h.state().windows.is_empty());
    assert!(h.state().tabs.iter().all(|t| t.window.is_none()));
}
