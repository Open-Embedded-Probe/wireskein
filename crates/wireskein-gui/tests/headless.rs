//! The app without a window (egui_kittest, no GPU): every panel drawn on made-up and real recordings and a test
//! run, in both languages, without a panic; keys turned into the core's commands. The logic itself is the core's
//! (crates/wireskein-view/tests).

use eframe::egui::{self, Key, Modifiers};
use egui_dock::DockState;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use wireskein_gui::App;
use wireskein_gui::app::Tab;
use wireskein_gui::args::Args;
use wireskein_view::command::Command;
use wireskein_view::{Lang, Viewport};

fn args() -> Args {
    Args {
        lines: 4,
        size: (1400.0, 900.0),
        no_config: true,
        ..Default::default()
    }
}

/// Every panel at once: the waveform and a list on the left, all the others in tabs and a second leaf.
fn every_panel(app: &mut App) {
    let v = app.s.views[0].id.0;
    let l = app.s.lists[0].id.0;
    let mut d = DockState::new(vec![Tab::Wave(v)]);
    let t = d.main_surface_mut();
    let [_, r] = t.split_right(egui_dock::NodeIndex::root(), 0.6, vec![Tab::List(l)]);
    let mut rest: Vec<Tab> = Tab::SINGLE.to_vec();
    let half = rest.split_off(6);
    let [_, b] = t.split_below(r, 0.4, rest);
    t.split_below(b, 0.5, half);
    app.dock = d;
}

fn harness(app: App) -> Harness<'static, App> {
    Harness::builder()
        .with_size(egui::vec2(1400.0, 900.0))
        .with_max_steps(10_000)
        // egui_dock's splitters have no accessible name (and the unlabeled combo boxes beside their own labels)
        .with_accessibility_check(false)
        .build_ui_state(|ui, app: &mut App| app.frame(ui), app)
}

/// Frames until the session's jobs are done (each frame steps them).
fn settle(h: &mut Harness<'static, App>) {
    for _ in 0..400 {
        h.step();
        if !h.state().s.busy() {
            break;
        }
    }
    h.run_steps(3);
}

/// Each panel brought to the front in turn (the ones behind a tab are not drawn).
fn show_each(h: &mut Harness<'static, App>) {
    for t in Tab::SINGLE {
        let app = h.state_mut();
        if let Some(i) = app.dock.find_tab(&t) {
            let _ = app.dock.set_active_tab(i);
        }
        h.run_steps(2);
    }
}

#[test]
fn every_panel_draws_a_made_up_recording_in_both_languages() {
    let mut a = args();
    a.synth = Some(200_000);
    let mut app = App::headless(a);
    every_panel(&mut app);
    let mut h = harness(app);
    settle(&mut h);
    assert!(h.state().s.analysis().is_some(), "the made-up analysis came back");
    assert!(h.state().u.perf.drawn > 0, "the waveform was drawn");
    show_each(&mut h);
    // a selection, cursors, a marker, a bus, a group, a search: drawn again
    let app = h.state_mut();
    for c in [
        Command::SelectRange { t0: 1000, t1: 50_000 },
        Command::SetCursor {
            which: wireskein_view::command::Cursor::A,
            t: 2000,
        },
        Command::SetCursor {
            which: wireskein_view::command::Cursor::B,
            t: 9000,
        },
        Command::AddMarker {
            t: Some(4000),
            name: Some("here".into()),
        },
        Command::AddBus {
            name: "B".into(),
            lines: vec!["D0".into(), "D1".into()],
            radix: wireskein_view::layout::Radix::Hex,
        },
        Command::AddGroup {
            name: "G".into(),
            members: vec!["D2".into(), "D3".into()],
        },
        Command::Search("error".into()),
        Command::Hover {
            t: 3000.0,
            line: Some(0),
        },
    ] {
        app.s.apply(c).unwrap();
    }
    h.run_steps(3);
    show_each(&mut h);
    h.state_mut().s.apply(Command::SetLang(Lang::Ja)).unwrap();
    h.run_steps(3);
    show_each(&mut h);
    // the palette and a prompt over it
    h.state_mut().u.palette = Some(("拡大".into(), 0));
    h.run_steps(2);
    h.state_mut().u.palette = None;
    h.state_mut().u.prompt = Some(wireskein_gui::app::Prompt::Open { path: String::new() });
    h.run_steps(2);
}

#[test]
fn keys_become_the_core_s_commands() {
    let mut a = args();
    a.synth = Some(100_000);
    let mut h = harness(App::headless(a));
    settle(&mut h);
    let n = h.state().s.doc.as_ref().unwrap().n_ticks;
    let fit = |h: &Harness<'static, App>| {
        let v = h.state().s.view().vp;
        Viewport::fit(n, v.width).clamped(n).tpp
    };
    let tpp = |h: &Harness<'static, App>| h.state().s.view().vp.tpp;
    // "=": zoom in (twice the pixels a tick)
    let before = tpp(&h);
    h.key_press(Key::Equals);
    h.run_steps(2);
    assert!((tpp(&h) - before / 2.0).abs() < 1e-6 * before, "{} {}", tpp(&h), before);
    // F: the whole recording again
    h.key_press(Key::F);
    h.run_steps(2);
    assert!((tpp(&h) - fit(&h)).abs() < 1e-6 * fit(&h));
    // M: a marker; 1 and 2: the cursors; Escape: the cursors cleared
    h.key_press(Key::M);
    h.key_press(Key::Num1);
    h.run_steps(2);
    assert_eq!(h.state().s.doc.as_ref().unwrap().markers.len(), 1);
    assert!(h.state().s.cursors[0].is_some());
    h.key_press(Key::Escape);
    h.run_steps(2);
    assert_eq!(h.state().s.cursors, [None, None]);
    // Ctrl+Shift+P: the palette (a frontend's action the session hands back)
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::P);
    h.run_steps(2);
    assert!(h.state().u.palette.is_some());
    h.key_press(Key::Escape);
    h.run_steps(2);
    assert!(h.state().u.palette.is_none());
    // a key bound anew: G now fits
    let app = h.state_mut();
    app.s
        .apply(Command::BindKey {
            chord: wireskein_view::KeyChord::new("G"),
            id: "view.zoom_in".into(),
        })
        .unwrap();
    let before = tpp(&h);
    h.key_press(Key::G);
    h.run_steps(2);
    assert!(tpp(&h) < before);
    // Ctrl+D: the decode form brought forward
    h.key_press_modifiers(Modifiers::COMMAND, Key::D);
    h.run_steps(2);
    assert!(h.state().dock.find_tab(&Tab::Decode).is_some());
}

#[test]
fn a_test_run_and_a_decode_by_hand() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/data/i2c_bench/x035_100k");
    let mut a = args();
    a.file = Some(dir.into());
    let mut app = App::headless(a);
    every_panel(&mut app);
    let mut h = harness(app);
    settle(&mut h);
    assert!(h.state().s.run.is_some(), "the folder opened as a run");
    assert!(!h.state().s.run_sections().is_empty());
    show_each(&mut h);
    // Alt+N: the next NG section (or a message when there is none)
    h.key_press_modifiers(Modifiers::ALT, Key::N);
    h.run_steps(2);
    // a decode by hand from the form's state, as the panel builds it
    let app = h.state_mut();
    app.u.decode.protocol = "i2c".into();
    let names: Vec<String> = app
        .s
        .doc
        .as_ref()
        .unwrap()
        .lines
        .iter()
        .map(|l| l.name.clone())
        .collect();
    app.u.decode.pins = vec![("scl".into(), names[0].clone()), ("sda".into(), names[1].clone())];
    let bus = wireskein_gui::panels::form_bus(&app.u.decode).unwrap();
    app.s.apply(Command::AddManualBus(bus)).unwrap();
    settle(&mut h);
    assert_eq!(h.state().s.manual.len(), 1);
    assert_eq!(
        h.state().s.analysis().unwrap().origin,
        wireskein_view::analysis::Origin::Decode
    );
    show_each(&mut h);
}

#[test]
fn the_capture_panel_lists_opens_checks_and_captures_the_demo_in_both_languages() {
    use wireskein_view::capture::{CaptureCmd as K, CaptureMode, Field, Length, RunState};
    let mut h = harness(App::headless(args()));
    // F5 with no device: refused, said on its field
    h.key_press(Key::F5);
    h.run_steps(2);
    assert_eq!(h.state().s.capture.refused.as_ref().unwrap().field, Field::Device);
    // the panel brought forward lists the devices (the demo only in a test)
    h.state_mut().u.actions.push(wireskein_view::command::UiAction::Capture);
    h.run_steps(4);
    assert!(h.state().dock.find_tab(&Tab::Capture).is_some());
    assert!(h.state().s.capture.listed, "listed on the panel's first frame");
    assert_eq!(h.state().s.capture.devices[0].source, "demo:counter");
    // a device that drops a chunk, opened; the form fitted and drawn; a problem shown on its field
    let cap = |h: &mut Harness<'static, App>, c: K| h.state_mut().s.apply(Command::Capture(c)).unwrap();
    cap(&mut h, K::OpenDevice("demo:counter?lines=8&chunk=4096&drop=3".into()));
    h.run_steps(3);
    assert!(h.state().s.capture.device.is_some());
    cap(&mut h, K::SetRate(300_000_000));
    h.run_steps(2);
    let f = h.state().s.capture.form(Lang::En);
    assert_eq!(f.problem.unwrap().field, Field::Rate);
    cap(&mut h, K::SetRate(1_000_000));
    cap(&mut h, K::SetMode(CaptureMode::Stream));
    cap(&mut h, K::SetLength(Length::Seconds(0.3)));
    h.run_steps(2);
    // F5: captured in the frame, opened, the loss shown (the panel, the status line)
    h.key_press(Key::F5);
    h.run_steps(4);
    let s = &h.state().s;
    assert_eq!(s.capture.run.as_ref().unwrap().state, RunState::Done { lost: 1 });
    assert!(s.doc.as_ref().unwrap().failed());
    settle(&mut h);
    h.state_mut().s.apply(Command::SetLang(Lang::Ja)).unwrap();
    h.run_steps(3);
    // a memory device with its trigger, in Japanese; again as last time with Ctrl+F5
    cap(&mut h, K::OpenDevice("demo:?type=memory&lines=8".into()));
    h.run_steps(3);
    assert!(h.state().s.capture.form(Lang::Ja).pretrigger);
    cap(&mut h, K::SetLength(Length::Samples(20_000)));
    cap(&mut h, K::Start);
    h.run_steps(2);
    // the capture before was never saved: asked first, let go
    assert!(h.state().s.confirm().is_some());
    h.state_mut().answer_unsaved(wireskein_view::session::Answer::Discard);
    h.run_steps(3);
    assert_eq!(
        h.state().s.capture.run.as_ref().unwrap().state,
        RunState::Done { lost: 0 }
    );
    let n0 = h.state().s.capture.run.as_ref().unwrap().id;
    h.key_press_modifiers(Modifiers::COMMAND, Key::F5);
    h.run_steps(2);
    h.state_mut().answer_unsaved(wireskein_view::session::Answer::Discard);
    h.run_steps(3);
    assert!(h.state().s.capture.run.as_ref().unwrap().id > n0, "captured again");
    // a preset kept, and a firmware the device needs and lacks
    h.state_mut().u.capture.preset = "mem".into();
    cap(&mut h, K::SavePreset("mem".into()));
    cap(&mut h, K::OpenDevice("demo:?firmware=wsk-gui-test-absent.bin".into()));
    h.run_steps(3);
    assert!(h.state().s.capture.open_error.is_some());
    h.state_mut().s.apply(Command::SetLang(Lang::En)).unwrap();
    h.run_steps(3);
}

#[test]
fn a_capture_is_drawn_while_it_runs_then_replaced() {
    use wireskein_view::capture::{CaptureCmd as K, CaptureMode, Length, RunState};
    use wireskein_view::document::Source;
    let mut h = harness(App::headless(args()));
    h.state_mut().s.apply(Command::SetLang(Lang::En)).unwrap();
    h.state_mut().u.actions.push(wireskein_view::command::UiAction::Capture);
    h.run_steps(3);
    let cap = |h: &mut Harness<'static, App>, c: K| h.state_mut().s.apply(Command::Capture(c)).unwrap();
    cap(&mut h, K::OpenDevice("demo:?lines=8&chunk=2048".into()));
    h.run_steps(3);
    cap(&mut h, K::SetMode(CaptureMode::Stream));
    cap(&mut h, K::SetRate(100_000));
    cap(&mut h, K::SetLength(Length::Seconds(1.0)));
    cap(&mut h, K::Start);
    // the capture on a thread of its own, as the app's are; the frames draw it as it comes
    let mut t = h.state_mut().s.take_capture_task().unwrap();
    let th = std::thread::spawn(move || {
        t.run();
        t
    });
    h.run_steps(1);
    assert!(matches!(h.state().s.doc.as_ref().unwrap().source, Source::Live { .. }));
    let mut grew = 0;
    let t0 = std::time::Instant::now();
    while !th.is_finished() && t0.elapsed().as_secs() < 20 {
        h.state_mut().u.perf.drawn = 0;
        h.run_steps(1);
        let s = &h.state().s;
        let n = s.doc.as_ref().unwrap().lines[0].src.n_ticks();
        if n > 0 && h.state().u.perf.drawn > 0 {
            grew += 1;
        }
        std::thread::sleep(std::time::Duration::from_millis(40));
    }
    assert!(grew > 0, "the waveform drawn with what had come");
    // following the end: off and on from the panel
    if h.state().s.capture.live.is_some() {
        h.get_by_label("Follow the end").click();
        h.run_steps(1);
    }
    let t = th.join().unwrap();
    assert!(h.state_mut().s.finish_capture_task(t));
    h.run_steps(3);
    let s = &h.state().s;
    assert_eq!(s.capture.run.as_ref().unwrap().state, RunState::Done { lost: 0 });
    assert!(matches!(s.doc.as_ref().unwrap().source, Source::Memory(_)));
    settle(&mut h);
}

#[test]
fn a_recording_not_saved_is_asked_about_save_discard_cancel() {
    use wireskein_view::capture::{CaptureCmd as K, Length};
    use wireskein_view::document::Source;
    let dir = std::env::temp_dir().join(format!("wsk-gui-unsaved-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut h = harness(App::headless(args()));
    h.state_mut().s.apply(Command::SetLang(Lang::En)).unwrap();
    let cap = |h: &mut Harness<'static, App>, c: K| h.state_mut().s.apply(Command::Capture(c)).unwrap();
    cap(&mut h, K::OpenDevice("demo:?lines=8&pace=fast".into()));
    h.run_steps(3);
    cap(&mut h, K::SetLength(Length::Samples(5000)));
    h.key_press(Key::F5);
    h.run_steps(3);
    assert!(matches!(h.state().s.doc.as_ref().unwrap().source, Source::Memory(_)));
    // another recording asked for: the question, drawn; cancelled with Esc, nothing let go
    h.state_mut()
        .s
        .apply(Command::OpenSynth {
            changes: 1000,
            lines: 2,
        })
        .unwrap();
    h.run_steps(2);
    assert!(h.state().s.confirm().is_some());
    h.get_by_label("Discard");
    h.key_press(Key::Escape);
    h.run_steps(2);
    assert!(h.state().s.confirm().is_none());
    assert!(matches!(h.state().s.doc.as_ref().unwrap().source, Source::Memory(_)));
    // in Japanese: discarded, the other one opened
    h.state_mut().s.apply(Command::SetLang(Lang::Ja)).unwrap();
    h.state_mut()
        .s
        .apply(Command::OpenSynth {
            changes: 1000,
            lines: 2,
        })
        .unwrap();
    h.run_steps(2);
    h.get_by_label("保存しない").click();
    h.run_steps(2);
    assert!(matches!(h.state().s.doc.as_ref().unwrap().source, Source::Synth { .. }));
    // the app closing with a capture in memory: saved to the file named in the question, then it may close
    h.state_mut().s.apply(Command::SetLang(Lang::En)).unwrap();
    h.key_press(Key::F5);
    h.run_steps(3);
    h.state_mut().s.apply(Command::Quit).unwrap();
    h.run_steps(2);
    let out = dir.join("kept.wireskein");
    h.state_mut().u.unsaved_path = Some(out.to_string_lossy().into());
    h.get_by_label("Save").click();
    h.run_steps(2);
    assert!(out.exists());
    assert!(h.state().s.confirm().is_none() && h.state().s.unsaved().is_none());
    let _ = std::fs::remove_dir_all(&dir);
}
