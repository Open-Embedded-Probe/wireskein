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

/// Every panel at once (the arrangement not fixed): the waveform and a list on the left, all the others in tabs and a second leaf.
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
    app.u.fixed = false;
    app.dock = d;
}

fn harness(mut app: App) -> Harness<'static, App> {
    // (folded at first: here what is on the band is pressed)
    app.s.screen.folded = false;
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
    h.state_mut().t.palette = Some(("拡大".into(), 0));
    h.run_steps(2);
    h.state_mut().t.palette = None;
    h.state_mut().t.prompt = Some(wireskein_gui::app::Prompt::Open { path: String::new() });
    h.run_steps(2);
}

#[test]
fn the_list_draws_its_rows_and_follows_sort_radix_and_clicks() {
    use wireskein_view::layout::Radix;
    use wireskein_view::list::ListId;
    let mut a = args();
    a.synth = Some(200_000);
    let mut app = App::headless(a);
    every_panel(&mut app);
    let l = ListId(app.s.lists[0].id.0);
    let mut h = harness(app);
    settle(&mut h);
    // the cells shown are the core's, laid out once and drawn each frame (their text kept for screen readers)
    let first = h.state_mut().s.list_rows(l, 0, 1)[0].clone();
    h.get_by_label(&first.cells[1]);
    h.run_steps(3);
    h.get_by_label(&first.cells[1]);
    // sorted the other way: the last row first, the first one out of view
    h.state_mut()
        .s
        .apply(Command::ListSort {
            list: l,
            column: Some("#".into()),
            desc: true,
        })
        .unwrap();
    h.run_steps(2);
    let top = h.state_mut().s.list_rows(l, 0, 1)[0].clone();
    assert_ne!(top.row, first.row);
    h.get_by_label(&top.cells[1]);
    assert!(h.query_by_label(&first.cells[1]).is_none());
    // another radix: the values written again
    let hex = top.cells[3].clone();
    h.state_mut()
        .s
        .apply(Command::ListRadix {
            list: l,
            radix: Some(Radix::Dec),
        })
        .unwrap();
    h.run_steps(2);
    let dec = h.state_mut().s.list_rows(l, 0, 1)[0].cells[3].clone();
    assert_ne!(hex, dec);
    assert!(h.query_all_by_label(&dec).count() > 0);
    // a row clicked: the item chosen
    let second = h.state_mut().s.list_rows(l, 1, 1)[0].clone();
    h.get_by_label(&second.cells[1]).click();
    h.run_steps(2);
    assert_eq!(h.state().s.item.map(|i| i.row), Some(second.row));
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
    assert!(h.state().t.palette.is_some());
    h.key_press(Key::Escape);
    h.run_steps(2);
    assert!(h.state().t.palette.is_none());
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
    assert!(h.state().shows(&Tab::Decode));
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
    // a section that failed, from its line in the results' verdict: shown, on its capture
    let r = h.state().s.run.clone().unwrap();
    let sec = r.sections.iter().find(|x| x.file.is_some()).unwrap();
    let go = wireskein_view::summary::Target::Section {
        path: sec.path.clone(),
        capture: sec.file.clone(),
    };
    h.state_mut().s.apply(Command::ShowSummaryTarget(go)).unwrap();
    settle(&mut h);
    assert_eq!(h.state().s.file_name(), sec.file);
    // Alt+N: the next NG section (or a message when there is none)
    h.key_press_modifiers(Modifiers::ALT, Key::N);
    h.run_steps(2);
    // a decode by hand from the form's state, as the panel builds it
    let app = h.state_mut();
    app.t.decode.protocol = "i2c".into();
    let names: Vec<String> = app
        .s
        .doc
        .as_ref()
        .unwrap()
        .lines
        .iter()
        .map(|l| l.name.clone())
        .collect();
    app.t.decode.pins = vec![("scl".into(), names[0].clone()), ("sda".into(), names[1].clone())];
    let bus = wireskein_gui::panels::form_bus(&app.t.decode).unwrap();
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
    // (the captures of this test are taken in place, one after the other in one tab, as a session alone takes
    // them: a capture in a tab of its own is `a_capture_goes_in_a_tab_of_its_own_and_closing_it_asks`)
    h.state_mut().s.capture_in_tab = false;
    // F5 with no device: no panel shown in its place; refused, said on its field, the setting to put right shown
    h.state_mut().s.capture.settings.source.clear();
    h.state_mut().s.capture.device = None;
    h.key_press(Key::F5);
    h.run_steps(4);
    assert!(!h.state().shows(&Tab::Capture));
    assert_eq!(h.state().s.capture.nudge, 1);
    assert_eq!(h.state().s.capture.refused.as_ref().unwrap().field, Field::Device);
    // the panel lists the devices (the demo only in a test)
    h.state_mut().u.actions.push(wireskein_view::command::UiAction::Capture);
    h.run_steps(4);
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
    // analog lines, a trigger on one at a voltage and the device's settings, drawn from what it declares; a
    // setting out of its range shown on the settings; captured with its analog channel
    cap(
        &mut h,
        K::OpenDevice("demo:?type=memory&pace=fast&lines=8&analog=2".into()),
    );
    h.run_steps(3);
    cap(
        &mut h,
        K::SetAnalog {
            id: "A1".into(),
            on: true,
        },
    );
    cap(
        &mut h,
        K::SetTrigger(Some(wireskein_view::capture::Trigger {
            line: "A1".into(),
            kind: "rise".into(),
        })),
    );
    h.state_mut().show_tab(Tab::Capture);
    h.run_steps(3);
    assert_eq!(
        h.state().s.capture.settings.trigger_volts,
        Some(1.65),
        "a voltage to cross until one is given"
    );
    cap(&mut h, K::SetTriggerVolts(Some(1.0)));
    cap(
        &mut h,
        K::SetOption {
            key: "timeout_s".into(),
            value: Some(serde_json::json!(99_999.0)),
        },
    );
    h.run_steps(3);
    assert_eq!(
        h.state().s.capture.form(Lang::Ja).problem.unwrap().field,
        Field::Options
    );
    cap(
        &mut h,
        K::SetOption {
            key: "timeout_s".into(),
            value: Some(serde_json::json!(5.0)),
        },
    );
    cap(
        &mut h,
        K::SetOption {
            key: "arm_now".into(),
            value: Some(serde_json::json!(true)),
        },
    );
    h.run_steps(3);
    assert_eq!(h.state().s.capture.form(Lang::Ja).problem, None);
    cap(&mut h, K::Start);
    h.run_steps(2);
    h.state_mut().answer_unsaved(wireskein_view::session::Answer::Discard);
    h.run_steps(3);
    assert_eq!(h.state().s.doc.as_ref().unwrap().analog.len(), 1);
    // a preset kept, and a firmware the device needs and lacks
    h.state_mut().t.capture.preset = "mem".into();
    cap(&mut h, K::SavePreset("mem".into()));
    cap(&mut h, K::OpenDevice("demo:?firmware=wsk-gui-test-absent.bin".into()));
    h.run_steps(3);
    assert!(h.state().s.capture.open_error.is_some());
    h.state_mut().s.apply(Command::SetLang(Lang::En)).unwrap();
    h.run_steps(3);
}

#[test]
fn the_start_screen_the_demo_s_plan_a_capture_and_its_verdict_in_both_languages() {
    use wireskein_view::capture::CaptureCmd as K;
    // docs/app.md §3 to §5: the start screen, "Try the demo", its settings drawn, captured, judged
    for lang in [Lang::En, Lang::Ja] {
        let mut h = harness(App::headless(args()));
        h.state_mut().s.apply(Command::SetLang(lang)).unwrap();
        h.run_steps(3);
        assert!(h.state().s.doc.is_none(), "the start screen drawn");
        h.state_mut().s.apply(Command::Capture(K::Demo)).unwrap();
        h.run_steps(4);
        settle(&mut h);
        let c = &h.state().s.capture;
        assert!(c.device.is_some(), "the demo device opened");
        assert!(c.settings.buses.is_empty(), "no bus given: the analysis finds them");
        let names: Vec<&str> = c
            .settings
            .lines
            .iter()
            .filter(|l| l.on)
            .map(|l| l.name.as_str())
            .collect();
        assert_eq!(names, ["D0", "D1", "D2", "D3", "D4", "D5", "D6", "D7"]);
        for key in wireskein_view::plan::Conditions::KEYS {
            h.state_mut()
                .s
                .apply(Command::Capture(K::SetCondition {
                    key: key.into(),
                    on: true,
                }))
                .unwrap();
        }
        h.run_steps(3);
        assert!(h.state().s.capture.form(lang).problem.is_none());
        // (by itself it goes until stopped)
        let len = wireskein_view::capture::Length::Seconds(0.1);
        h.state_mut().s.apply(Command::Capture(K::SetLength(len))).unwrap();
        // F5: the settings are shown, so it starts
        h.key_press(Key::F5);
        h.run_steps(4);
        settle(&mut h);
        let s = &h.state().s;
        assert!(s.doc.as_ref().unwrap().view_conditions.is_some());
        let sum = wireskein_view::summary::Summary::of_session(s);
        let v = sum.verdict.as_ref().expect("judged by the conditions");
        assert!(v.pass(), "{v:?}");
        show_each(&mut h);
        // "Use for the next capture" from the analysis
        h.state_mut().s.apply(Command::UseForCapture).unwrap();
        h.run_steps(3);
        assert_eq!(h.state().s.capture.settings.buses.len(), 4);
    }
}

/// The start screen is the capture's setup: a device of its list pressed is chosen (and opened), "Capture" is
/// greyed with why until then, pressed it captures; a capture with a recording open goes in a tab of its own
/// without a question, and closing a tab whose capture is not saved asks.
#[test]
fn a_capture_goes_in_a_tab_of_its_own_and_closing_it_asks() {
    let mut h = harness(App::headless(args()));
    h.state_mut().s.apply(Command::SetLang(Lang::En)).unwrap();
    h.state_mut().s.capture.settings.source.clear();
    h.state_mut().s.capture.device = None;
    h.run_steps(4);
    assert!(h.state().s.doc.is_none(), "the start screen drawn");
    // nothing chosen: why "Capture" cannot start is said under it; pressed, nothing starts and no panel shows
    assert_eq!(h.state().s.capture_blocked().unwrap().text, "Choose a device");
    assert!(
        h.query_all_by_label("Choose a device").count() >= 1,
        "said beside the button"
    );
    h.get_by_label("New capture (F5)").click();
    h.run_steps(3);
    assert!(!h.state().s.capture.capturing() && h.state().s.doc.is_none());
    assert!(!h.state().shows(&Tab::Capture));
    // the first device of the list pressed: chosen, opened, its steps there, nothing in the way
    h.query_all_by_label_contains("the demo device (a counter")
        .next()
        .expect("the devices listed on the start screen")
        .click();
    h.run_steps(4);
    assert_eq!(h.state().s.capture.settings.source, "demo:counter");
    assert!(h.state().s.capture.device.is_some() && h.state().s.quick_ready());
    let len = wireskein_view::capture::Length::Seconds(0.05);
    // (short and slow: the reading of it is not what is tested)
    for cap in [
        wireskein_view::capture::CaptureCmd::SetRate(1_000_000),
        wireskein_view::capture::CaptureCmd::SetLength(len),
    ] {
        h.state_mut().s.apply(Command::Capture(cap)).unwrap();
    }
    h.run_steps(2);
    // (the button is at the foot, in sight whatever the steps above are scrolled to)
    let n = h.get_by_label("New capture (F5)");
    assert!(n.rect().bottom() <= 900.0, "the button in sight: {:?}", n.rect());
    n.click();
    h.run_steps(5);
    settle(&mut h);
    assert!(
        h.state().s.doc.is_some(),
        "captured from the start screen: {:?}",
        h.state().s.last_error
    );
    assert_eq!(h.state().tabs.len(), 1);
    let first = h.state().s.doc.as_ref().unwrap().title.clone();
    assert!(h.state().s.unsaved().is_some());
    // again (F5): a tab of its own, nothing asked, the first as it was
    h.key_press(Key::F5);
    h.run_steps(6);
    settle(&mut h);
    assert_eq!(h.state().tabs.len(), 2, "the second capture in a new tab");
    assert_eq!(h.state().active_tab(), 1);
    assert!(h.state().s.confirm().is_none());
    let second = h.state().s.doc.as_ref().expect("captured in the new tab").title.clone();
    assert_ne!(first, second);
    assert_eq!(h.state().tab_session(0).unwrap().doc.as_ref().unwrap().title, first);
    assert!(h.state().tab_session(0).unwrap().confirm().is_none());
    // the first tab closed: its capture was never saved, asked; cancelled, it stays
    h.state_mut().close_tab(0);
    h.run_steps(2);
    assert!(h.state().s.confirm().is_some());
    h.key_press(Key::Escape);
    h.run_steps(2);
    assert_eq!(h.state().tabs.len(), 2);
}

#[test]
fn a_software_trigger_is_chosen_drawn_and_captured_in_both_languages() {
    use wireskein_view::capture::{CaptureCmd as K, CaptureMode, Length, RunState, SoftWhat};
    let mut h = harness(App::headless(args()));
    h.state_mut().u.actions.push(wireskein_view::command::UiAction::Capture);
    h.run_steps(4);
    let cap = |h: &mut Harness<'static, App>, c: K| h.state_mut().s.apply(Command::Capture(c)).unwrap();
    cap(&mut h, K::OpenDevice("demo:?lines=8".into()));
    h.run_steps(3);
    // a one-shot has none to choose; a stream from the demo (it streams) has (the panel scrolled to it is drawn)
    cap(&mut h, K::SetMode(CaptureMode::OneShot));
    assert!(!h.state().s.capture.form(Lang::En).soft);
    cap(&mut h, K::SetMode(CaptureMode::Stream));
    cap(&mut h, K::SetLength(Length::Seconds(5.0)));
    h.run_steps(2);
    assert!(h.state().s.capture.form(Lang::En).soft);
    // the pattern of the pattern search's pieces, a stage after it
    cap(&mut h, K::SetSoft(Some(Default::default())));
    cap(&mut h, K::SoftPattern(wireskein_view::pattern::PatternCmd::AddStage));
    h.run_steps(3);
    assert!(matches!(
        h.state().s.capture.settings.soft.as_ref().unwrap().what,
        SoftWhat::Pattern { ref stages, .. } if stages.len() == 1
    ));
    // each kind drawn, in both languages
    for what in [
        SoftWhat::Uart {
            line: "D0".into(),
            baud: 9600,
            value: "0x55".into(),
        },
        SoftWhat::I2c {
            scl: "D0".into(),
            sda: "D1".into(),
            value: "0x50/w".into(),
        },
        SoftWhat::Spi {
            clk: "D1".into(),
            data: "D4".into(),
            cs: String::new(),
            mode: 0,
            value: "0x0f".into(),
        },
        SoftWhat::Spec("D3=rise,D6=1".into()),
    ] {
        let mut f = *h.state().s.capture.settings.soft.clone().unwrap();
        f.what = what;
        cap(&mut h, K::SetSoft(Some(f)));
        for lang in [Lang::Ja, Lang::En] {
            h.state_mut().s.apply(Command::SetLang(lang)).unwrap();
            h.run_steps(2);
        }
    }
    // the spec on the demo's counter (D3 rising while D6 is high: first at 72), a window of 20 + 100, captured by F5
    cap(
        &mut h,
        K::SetLine {
            id: "D6".into(),
            on: true,
        },
    );
    let mut f = *h.state().s.capture.settings.soft.clone().unwrap();
    f.pre = Length::Samples(20);
    f.post = Length::Samples(100);
    f.count = 1;
    cap(&mut h, K::SetSoft(Some(f)));
    h.run_steps(2);
    assert_eq!(h.state().s.capture.form(Lang::En).problem, None);
    h.key_press(Key::F5);
    h.run_steps(6);
    let s = &h.state().s;
    assert_eq!(s.capture.run.as_ref().unwrap().state, RunState::Done { lost: 0 });
    let d = s.doc.as_ref().unwrap();
    assert_eq!(d.layout, "segments");
    assert_eq!((d.parts[0].tick0, d.parts[0].trigger_tick), (Some(52), Some(20)));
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
    // (the settings seen: F5 starts)
    cap(&mut h, K::Shown);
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
    h.state_mut().t.unsaved_path = Some(out.to_string_lossy().into());
    h.get_by_label("Save").click();
    h.run_steps(2);
    assert!(out.exists());
    assert!(h.state().s.confirm().is_none() && h.state().s.unsaved().is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A file another tool wrote after it was opened: the markers' save asks (overwrite anyway / save a copy / cancel)
/// and writes nothing until answered.
#[test]
fn a_file_changed_on_the_disk_is_asked_about_before_a_save() {
    use wireskein_view::document::Document;
    let dir = std::env::temp_dir().join(format!("wsk-gui-changed-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.wireskein");
    std::fs::copy(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/data/i2c_bench/x035_100k/c0001.wireskein"
        ),
        &path,
    )
    .unwrap();
    let mut h = harness(App::headless(args()));
    h.state_mut().s.apply(Command::SetLang(Lang::En)).unwrap();
    h.state_mut()
        .s
        .apply(Command::OpenPath {
            path: path.to_string_lossy().into(),
            part: 0,
        })
        .unwrap();
    settle(&mut h);
    let mark = |h: &mut Harness<'static, App>, t: i64| {
        h.state_mut()
            .s
            .apply(Command::AddMarker {
                t: Some(t),
                name: Some("mine".into()),
            })
            .unwrap();
    };
    // another tool writes the file (its time moved on)
    let touch = |p: &std::path::Path| {
        let f = std::fs::File::options().write(true).open(p).unwrap();
        let t = f.metadata().unwrap().modified().unwrap() + std::time::Duration::from_secs(5);
        f.set_modified(t).unwrap();
    };
    let markers = |p: &std::path::Path| Document::open_path(p, 0).unwrap().markers.len();
    let n0 = markers(&path);
    mark(&mut h, 100);
    touch(&path);
    let theirs = std::fs::read(&path).unwrap();
    let save = |h: &mut Harness<'static, App>| {
        let save = h.state().s.command_for("marker.save").unwrap();
        h.state_mut().s.apply(save).unwrap();
        h.run_steps(2);
    };
    // asked; cancelled: nothing written, still unsaved
    save(&mut h);
    h.get_by_label("The file changed");
    h.get_by_label("Overwrite anyway");
    h.get_by_label("Cancel").click();
    h.run_steps(2);
    assert!(h.state().s.confirm().is_none() && h.state().s.unsaved().is_some());
    assert_eq!(std::fs::read(&path).unwrap(), theirs);
    // a copy beside it (the path the question offers): the file left as it was
    save(&mut h);
    let copy = dir.join("a-copy.wireskein");
    assert_eq!(h.state().t.unsaved_path.as_deref(), Some(&*copy.to_string_lossy()));
    h.get_by_label("Save a copy").click();
    h.run_steps(2);
    assert!(h.state().s.confirm().is_none() && h.state().s.unsaved().is_none());
    assert_eq!(std::fs::read(&path).unwrap(), theirs);
    assert_eq!((markers(&copy), markers(&path)), (n0 + 1, n0));
    // in Japanese, overwritten anyway
    h.state_mut().s.apply(Command::SetLang(Lang::Ja)).unwrap();
    mark(&mut h, 200);
    save(&mut h);
    h.get_by_label("ファイルが変更されています");
    h.get_by_label("上書きする").click();
    h.run_steps(2);
    assert!(h.state().s.confirm().is_none() && h.state().s.unsaved().is_none());
    assert_eq!(markers(&path), n0 + 2);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_recording_compared_under_the_main_one() {
    use wireskein_view::compare::AlignBy;
    use wireskein_view::layout::LaneKind;
    let mut a = args();
    a.synth = Some(100_000);
    let mut app = App::headless(a);
    every_panel(&mut app);
    let mut h = harness(app);
    settle(&mut h);
    let file = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/data/i2c_bench/x035_100k/c0001.wireskein"
    );
    // from the palette's command: the compare panel to the front; then opened by its path
    let open = h.state().s.command_for("reference.open").unwrap();
    h.state_mut().s.apply(open.clone()).unwrap();
    h.state_mut()
        .u
        .actions
        .push(wireskein_view::command::UiAction::OpenReference);
    h.state_mut().t.compare.path = file.into();
    h.run_steps(2);
    h.state_mut()
        .s
        .apply(Command::OpenReference { path: file.into() })
        .unwrap();
    settle(&mut h);
    let s = &h.state().s;
    let r = s.reference.as_ref().expect("the reference open");
    // a made-up recording has no clock: no offset, by hand from there
    assert_eq!(r.by, AlignBy::Offset { seconds: 0.0 });
    assert!(s.lanes().iter().any(|l| l.kind == LaneKind::RefHeader { of: 0 }));
    let n = r.doc.lines.len();
    assert!(n > 0);
    // the pointer over its line, cursors across both, aligned by hand: drawn in both languages
    for c in [
        Command::HoverReference {
            t: 2000.0,
            line: Some(0),
        },
        Command::SetCursor {
            which: wireskein_view::command::Cursor::A,
            t: 1000,
        },
        Command::SetCursor {
            which: wireskein_view::command::Cursor::B,
            t: 60_000,
        },
        Command::AlignReference(AlignBy::Offset { seconds: 1e-5 }),
    ] {
        h.state_mut().s.apply(c).unwrap();
    }
    h.run_steps(3);
    show_each(&mut h);
    assert!(h.state().s.reference_measure().is_some());
    h.state_mut().s.apply(Command::SetLang(Lang::Ja)).unwrap();
    h.run_steps(3);
    show_each(&mut h);
    h.state_mut().s.apply(Command::CloseReference).unwrap();
    h.run_steps(3);
    assert!(h.state().s.reference.is_none());
}

/// A recording compared with itself moved by hand: its differences in the compare panel, stepped through by its
/// buttons, on the overview; the same with none, in both languages.
#[test]
fn the_differences_of_two_recordings_in_the_compare_panel() {
    use wireskein_view::compare::AlignBy;
    let file = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/data/i2c_bench/x035_100k/c0001.wireskein"
    );
    let mut a = args();
    a.file = Some(file.into());
    let mut app = App::headless(a);
    // the waveform and the compare panel beside it, tall enough to show its list
    let v = app.s.views[0].id.0;
    let mut d = DockState::new(vec![Tab::Wave(v)]);
    d.main_surface_mut()
        .split_right(egui_dock::NodeIndex::root(), 0.5, vec![Tab::Compare]);
    app.u.fixed = false;
    app.dock = d;
    let mut h = harness(app);
    h.state_mut().s.apply(Command::SetLang(Lang::En)).unwrap();
    settle(&mut h);
    h.state_mut()
        .s
        .apply(Command::OpenReference { path: file.into() })
        .unwrap();
    settle(&mut h);
    let app = h.state_mut();
    if let Some(i) = app.dock.find_tab(&Tab::Compare) {
        let _ = app.dock.set_active_tab(i);
    }
    h.run_steps(2);
    // the same file on the same clock: none
    let d = h.state().s.differences.clone().expect("compared");
    assert!(!d.lines.is_empty() && d.items.is_empty(), "{d:?}");
    h.get_by_label("No differences");
    // moved by hand by 20 µs: its edges differ
    h.state_mut()
        .s
        .apply(Command::AlignReference(AlignBy::Offset { seconds: 2e-5 }))
        .unwrap();
    settle(&mut h);
    let n = h.state().s.differences.as_ref().unwrap().items.len();
    assert!(n > 2, "{n}");
    let o = h.state().s.overview(800).unwrap();
    assert!(o.reference.is_some());
    assert!(
        o.marks
            .iter()
            .any(|m| m.kind == wireskein_view::overview::MarkKind::Difference)
    );
    h.get_by_label("Next ▶").click();
    h.run_steps(2);
    let first = h
        .state()
        .s
        .difference
        .unwrap_or_else(|| panic!("none shown: {:?}", h.state().s.last_error));
    h.get_by_label("Next ▶").click();
    h.run_steps(2);
    assert_eq!(h.state().s.difference, Some(first + 1));
    h.get_by_label("◀ Previous").click();
    h.run_steps(2);
    assert_eq!(h.state().s.difference, Some(first));
    // the tolerance as the form sends it: wide enough, none
    h.state_mut()
        .s
        .apply(Command::SetDiffTolerance { seconds: Some(1.0) })
        .unwrap();
    settle(&mut h);
    assert!(h.state().s.differences.as_ref().unwrap().items.is_empty());
    h.get_by_label("Default").click();
    settle(&mut h);
    assert_eq!(h.state().s.differences.as_ref().unwrap().items.len(), n);
    h.state_mut().s.apply(Command::SetLang(Lang::Ja)).unwrap();
    h.run_steps(3);
    h.get_by_label("次へ ▶");
    show_each(&mut h);
}

/// The compared recording's analysis (its claims in the buses panel under its name, hidden on the waveform by its
/// checkbox; its annotations and its marker drawn) and the lines paired in the compare panel, in both languages.
#[test]
fn the_reference_analysis_and_its_lines_paired_in_the_panels() {
    use wireskein_view::compare::AlignBy;
    use wireskein_view::layout::LaneKind;
    let file = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/data/i2c_bench/x035_100k/c0001.wireskein"
    );
    let mut a = args();
    a.file = Some(file.into());
    let mut app = App::headless(a);
    let v = app.s.views[0].id.0;
    let mut d = DockState::new(vec![Tab::Wave(v)]);
    let [_, r] = d
        .main_surface_mut()
        .split_right(egui_dock::NodeIndex::root(), 0.5, vec![Tab::Compare]);
    d.main_surface_mut().split_below(r, 0.5, vec![Tab::Buses]);
    app.u.fixed = false;
    app.dock = d;
    let mut h = harness(app);
    h.state_mut().s.apply(Command::SetLang(Lang::En)).unwrap();
    settle(&mut h);
    // a copy with a marker of its own, compared with the recording
    let dir = std::env::temp_dir().join(format!("wsk-gui-refann-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let copy = dir.join("theirs.wireskein");
    std::fs::copy(file, &copy).unwrap();
    let mut other = wireskein_view::Session::new();
    for c in [
        Command::OpenPath {
            path: copy.to_string_lossy().into(),
            part: 0,
        },
        Command::AddMarker {
            t: Some(1000),
            name: Some("their mark".into()),
        },
        Command::SaveMarkers,
    ] {
        other.apply(c).unwrap();
    }
    h.state_mut()
        .s
        .apply(Command::OpenReference {
            path: copy.to_string_lossy().into(),
        })
        .unwrap();
    settle(&mut h);
    h.state_mut()
        .s
        .apply(Command::AlignReference(AlignBy::Offset { seconds: 2e-5 }))
        .unwrap();
    settle(&mut h);
    let s = &h.state().s;
    let theirs = s.reference_analysis().expect("its analysis");
    assert!(!theirs.claims.is_empty());
    let first = theirs.claims[0].title();
    assert!(s.lanes().iter().any(|l| matches!(l.kind, LaneKind::RefAnn { .. })));
    // its claims under its name, beside the main one's
    h.get_by_label("The compared recording's analysis · theirs.wireskein");
    assert_eq!(h.query_all_by_label(&first).count(), 1);
    assert!(h.query_all_by_label("I2C").count() >= 1, "a row of the buses' table");
    // hidden on the waveform by its own checkbox (the last "On the waveform" is the reference's)
    let on_wave = wireskein_view::text::tr("ui.on_wave", Lang::En);
    h.query_all_by_label(on_wave).last().unwrap().click();
    h.run_steps(2);
    let r = h.state().s.reference.as_ref().unwrap();
    assert!(r.layout.hidden_claims.contains(&(theirs_count(&h) - 1)));
    // the lines compared: by name, the first one not compared as the panel's combo sends it
    h.get_by_label("Lines compared").click_accesskit();
    h.run_steps(2);
    let pairs = h.state().s.diff_pairs();
    assert!(pairs.iter().all(|p| p.by_name));
    let name = pairs[0].main.clone();
    // (the combo's choice as it sends it: kittest does not name a combo by its text)
    h.state_mut()
        .s
        .apply(Command::SetDiffPair {
            main: name.clone(),
            reference: None,
        })
        .unwrap();
    settle(&mut h);
    let s = &h.state().s;
    assert_eq!(s.diff_pairs()[0].reference, None);
    let d = s.differences.as_ref().expect("found again");
    assert!(d.pairs.iter().all(|(m, _)| *m != name), "{:?}", d.pairs);
    h.get_by_label("All by name").click_accesskit();
    settle(&mut h);
    assert!(h.state().s.diff_pairs().iter().all(|p| p.by_name));
    // drawn in Japanese too
    h.state_mut().s.apply(Command::SetLang(Lang::Ja)).unwrap();
    h.run_steps(3);
    h.get_by_label("比較するチャンネル");
    h.get_by_label("比較対象の解析 · theirs.wireskein");
    let _ = std::fs::remove_dir_all(&dir);
}

/// How many claims the reference's analysis has.
fn theirs_count(h: &Harness<'static, App>) -> usize {
    h.state().s.reference_analysis().unwrap().claims.len()
}

/// The file open written by another tool: the bar says so at once (without a save), reload / keep this one; kept,
/// not told again until it changes again; reloaded, the unsaved marker asked about first.
#[test]
fn the_file_changed_on_the_disk_is_told_at_once() {
    let dir = std::env::temp_dir().join(format!("wsk-gui-disk-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.wireskein");
    std::fs::copy(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/data/i2c_bench/x035_100k/c0001.wireskein"
        ),
        &path,
    )
    .unwrap();
    let mut h = harness(App::headless(args()));
    h.state_mut().s.apply(Command::SetLang(Lang::En)).unwrap();
    h.state_mut()
        .s
        .apply(Command::OpenPath {
            path: path.to_string_lossy().into(),
            part: 0,
        })
        .unwrap();
    settle(&mut h);
    assert!(!h.state().t.disk_changed);
    // another tool writes the file (its time moved on); looked at on the next poll (forced here, not a second)
    let touch = |p: &std::path::Path, s: u64| {
        let f = std::fs::File::options().write(true).open(p).unwrap();
        let t = f.metadata().unwrap().modified().unwrap() + std::time::Duration::from_secs(s);
        f.set_modified(t).unwrap();
    };
    let poll = |h: &mut Harness<'static, App>| {
        h.state_mut().t.disk_checked = None;
        h.run_steps(2);
    };
    touch(&path, 5);
    poll(&mut h);
    assert!(h.state().t.disk_changed);
    h.get_by_label("The file changed on disk since it was read");
    h.get_by_label("Keep this one").click();
    h.run_steps(2);
    poll(&mut h);
    assert!(!h.state().t.disk_changed);
    assert!(h.query_by_label("Keep this one").is_none());
    // changed again: told again; reloaded with a marker unsaved: asked first, discarded, read again
    h.state_mut()
        .s
        .apply(Command::AddMarker {
            t: Some(100),
            name: Some("mine".into()),
        })
        .unwrap();
    touch(&path, 10);
    poll(&mut h);
    assert!(h.state().t.disk_changed);
    h.state_mut().s.apply(Command::SetLang(Lang::Ja)).unwrap();
    h.run_steps(2);
    h.get_by_label("再読み込み").click();
    h.run_steps(2);
    assert!(h.state().s.confirm().is_some());
    h.get_by_label("保存しない").click();
    h.run_steps(2);
    poll(&mut h);
    assert!(h.state().s.confirm().is_none() && h.state().s.unsaved().is_none());
    assert!(!h.state().t.disk_changed);
    assert!(
        h.state()
            .s
            .doc
            .as_ref()
            .unwrap()
            .markers
            .iter()
            .all(|m| m.name != "mine")
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Frames until every tab's jobs are done.
fn settle_all(h: &mut Harness<'static, App>) {
    for _ in 0..600 {
        h.step();
        let app = h.state();
        if (0..app.tabs.len()).all(|i| app.tab_session(i).is_none_or(|s| !s.busy())) {
            break;
        }
    }
    h.run_steps(3);
}

/// A panel brought forward.
fn front(h: &mut Harness<'static, App>, t: Tab) {
    h.state_mut().show_tab(t);
    h.run_steps(2);
}

#[test]
fn the_waveform_tools_draw_and_work_in_both_languages() {
    use wireskein_view::pattern::{Edge, Level, PatternCmd};
    use wireskein_view::stats::{PeriodCmd, Scope};
    let mut a = args();
    a.synth = Some(200_000);
    let mut app = App::headless(a);
    every_panel(&mut app);
    let mut h = harness(app);
    settle(&mut h);
    for lang in [Lang::En, Lang::Ja] {
        h.state_mut().s.apply(Command::SetLang(lang)).unwrap();
        // the measurements: on once their panel is drawn, then the table over the view (lines and the analog one)
        for t in [Tab::Periods, Tab::Pattern, Tab::Stats] {
            front(&mut h, t);
        }
        settle(&mut h);
        assert!(h.state().s.measures.on);
        let v = h.state().s.measure_view();
        assert!(
            v.lines.iter().any(|l| l.analog) && v.lines.iter().any(|l| !l.analog),
            "{v:?}"
        );
        // every period of D0, its histogram and rows drawn
        h.state_mut()
            .s
            .apply(Command::Periods(PeriodCmd::Line(Some("D0".into()))))
            .unwrap();
        settle(&mut h);
        front(&mut h, Tab::Periods);
        assert!(h.state().s.period_view().is_some_and(|v| v.rows > 0));
        h.state_mut().s.apply(Command::Periods(PeriodCmd::Show(2))).unwrap();
        h.run_steps(2);
        // a pattern: D0 rising while D1 is high, searched as a job, gone through
        for (line, level, edge) in [("D0", Level::X, Edge::Rising), ("D1", Level::High, Edge::None)] {
            h.state_mut()
                .s
                .apply(Command::Pattern(PatternCmd::Term {
                    line: line.into(),
                    level,
                    edge,
                }))
                .unwrap();
        }
        h.state_mut()
            .s
            .apply(Command::Pattern(PatternCmd::Scope(Scope::Whole)))
            .unwrap();
        h.state_mut().s.apply(Command::Pattern(PatternCmd::Run)).unwrap();
        settle(&mut h);
        front(&mut h, Tab::Pattern);
        assert!(h.state().s.pattern.found.as_ref().is_some_and(|f| f.count > 0));
        // F4: the next hit (the core's key), its cursor placed
        h.key_press(Key::F4);
        h.run_steps(2);
        assert!(
            h.state().s.pattern.cur.is_some(),
            "{lang:?} {:?}",
            h.state().s.last_error
        );
        assert!(h.state().s.cursors[0].is_some());
        // a span typed (the core's command, as the field sends it on Enter); Ctrl+G asks for the field
        h.state_mut()
            .s
            .apply(Command::ViewTimeText("10us..20us".into()))
            .unwrap();
        h.run_steps(2);
        let v = h.state().s.view().vp;
        assert!(
            (v.t0 - 10_000.0).abs() < 1.0 && (v.t1() - 20_000.0).abs() < 1.0,
            "{v:?}"
        );
        h.key_press_modifiers(Modifiers::COMMAND, Key::G);
        h.run_steps(2);
        assert!(!h.state().t.tools.focus_span, "the focused view's field took the focus");
        // Esc leaves the field (the keys go to the commands again)
        h.key_press(Key::Escape);
        h.run_steps(2);
    }
    // the panel closed: the measurements no longer follow the view
    let app = h.state_mut();
    let i = app.dock.find_tab(&Tab::Stats).unwrap();
    app.dock.remove_tab(i);
    app.s
        .apply(Command::Measure(wireskein_view::stats::MeasureCmd::On(false)))
        .unwrap();
    h.run_steps(2);
    assert!(h.state().s.measures.table.is_none() || !h.state().s.measures.on);
}

#[test]
fn recordings_open_in_tabs_each_its_own_and_close_asking_about_unsaved() {
    let dir = std::env::temp_dir().join(format!("wsk-gui-tabs-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/data/i2c_bench/x035_100k/c0001.wireskein"
    );
    let (pa, pb) = (dir.join("a.wireskein"), dir.join("b.wireskein"));
    std::fs::copy(src, &pa).unwrap();
    std::fs::copy(src, &pb).unwrap();
    let mut h = harness(App::headless(args()));
    h.state_mut().s.apply(Command::SetLang(Lang::En)).unwrap();
    // the first opens in the empty tab, the second in a tab of its own
    h.state_mut().open_path(&pa.to_string_lossy());
    assert_eq!(h.state().tabs.len(), 1);
    h.state_mut().open_path(&pb.to_string_lossy());
    assert_eq!(h.state().tabs.len(), 2);
    assert_eq!(h.state().active_tab(), 1);
    assert_eq!(h.state().s.doc.as_ref().unwrap().title, "b.wireskein");
    // both analysed, the one behind too
    settle_all(&mut h);
    let app = h.state();
    assert!(app.s.analysis().is_some());
    assert!(
        app.tab_session(0).unwrap().analysis().is_some(),
        "the tab behind went on"
    );
    // each tab its own state: a selection here, none there; the language shared
    h.state_mut()
        .s
        .apply(Command::SelectRange { t0: 100, t1: 2000 })
        .unwrap();
    h.state_mut().s.apply(Command::SetLang(Lang::Ja)).unwrap();
    h.state_mut().switch_tab(0);
    h.run_steps(2);
    let app = h.state();
    assert_eq!(app.s.doc.as_ref().unwrap().title, "a.wireskein");
    assert!(app.s.selection.is_none());
    assert_eq!(app.s.lang, Lang::Ja);
    assert!(app.tab_session(1).unwrap().selection.is_some());
    // the tab bar drawn with both; Alt+PageDown to the next
    h.get_by_label("b.wireskein");
    h.key_press_modifiers(Modifiers::ALT, Key::PageDown);
    h.run_steps(2);
    assert_eq!(h.state().active_tab(), 1);
    // a marker not kept: closing the tab asks; cancelled, it stays
    h.state_mut()
        .s
        .apply(Command::AddMarker {
            t: Some(500),
            name: Some("mine".into()),
        })
        .unwrap();
    h.run_steps(2);
    h.get_by_label("b.wireskein •");
    h.state_mut().close_tab(1);
    h.run_steps(2);
    assert!(h.state().s.confirm().is_some());
    h.key_press(Key::Escape);
    h.run_steps(2);
    assert_eq!(h.state().tabs.len(), 2);
    assert!(h.state().s.doc.is_some());
    // again, discarded: the tab goes, the other in front
    h.state_mut().close_tab(1);
    h.run_steps(2);
    h.get_by_label("保存しない").click();
    h.run_steps(2);
    assert_eq!(h.state().tabs.len(), 1);
    assert_eq!(h.state().s.doc.as_ref().unwrap().title, "a.wireskein");
    // a new empty tab (Alt+T), then closed at once; the last tab stays, its recording closed
    h.key_press_modifiers(Modifiers::ALT, Key::T);
    h.run_steps(2);
    assert_eq!(h.state().tabs.len(), 2);
    assert!(h.state().s.doc.is_none());
    h.state_mut().close_tab(1);
    h.run_steps(2);
    assert_eq!(h.state().tabs.len(), 1);
    h.state_mut().close_tab(0);
    h.run_steps(2);
    assert_eq!(h.state().tabs.len(), 1);
    assert!(h.state().s.doc.is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

/// UART at 100 ticks a bit (10 kBd at 1 MHz), 8N1, idle high: the bytes at their start ticks.
fn uart(name: &str, msgs: &[(i64, &[u8])]) -> wireskein_io::Line {
    let (mut edges, mut level) = (vec![], 1u8);
    for &(t0, bytes) in msgs {
        for (k, &b) in bytes.iter().enumerate() {
            let t = t0 + k as i64 * 1000;
            let bits = std::iter::once(0)
                .chain((0..8).map(|i| (b >> i) & 1))
                .chain(std::iter::once(1));
            for (i, v) in bits.enumerate() {
                if v != level {
                    edges.push(t + 100 * i as i64);
                    level = v;
                }
            }
        }
    }
    wireskein_io::Line {
        name: name.into(),
        initial: 1,
        edges,
        step: 1,
        phase: 0,
        reduction: None,
        acquisition: Default::default(),
    }
}

/// A controller asking an instrument over a UART pair (SCPI on TX, answers on RX), as a WireSkein file at `path`.
fn scpi_file(path: &std::path::Path) {
    let (mut tx, mut rx) = (vec![], vec![]);
    let qs: [&[u8]; 4] = [b"*IDN?\n", b"MEAS:VOLT?\n", b"MEAS:CURR?\n", b"SYST:ERR?\n"];
    let answers: [&[u8]; 4] = [
        b"ACME Instruments Model One\n",
        b"Volts high\n",
        b"Current low\n",
        b"No error\n",
    ];
    let mut t = 1000i64;
    for k in 0..24 {
        tx.push((t, qs[k % 4]));
        t += qs[k % 4].len() as i64 * 1000 + 5000;
        rx.push((t, answers[k % 4]));
        t += answers[k % 4].len() as i64 * 1000 + 20_000;
    }
    let part = wireskein_io::Part {
        part: 0,
        parts: None,
        ticks: t + 10_000,
        tick0: Some(0),
        meta: Default::default(),
        lines: vec![uart("TX", &tx), uart("RX", &rx)],
        events: vec![],
        analog: vec![],
        skipped: vec![],
    };
    let cap = wireskein_io::Capture {
        kind: wireskein_io::Kind::WireSkein,
        tick_hz: (1_000_000, 1),
        id: None,
        complete: true,
        lost: vec![],
        layout: "timeline".into(),
        n_parts: 1,
        meta: Default::default(),
        parts: vec![part],
    };
    wireskein_io::write::write(path, &cap, &[]).unwrap();
}

#[test]
fn a_claim_corrected_a_terminal_and_the_analysis_carried_out() {
    use wireskein_gui::app::{Prompt, SaveWhat};
    let dir = std::env::temp_dir().join(format!("wireskein-gui-steer-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("scpi.wireskein");
    scpi_file(&path);
    let mut a = args();
    a.file = Some(path.clone());
    let mut app = App::headless(a);
    every_panel(&mut app);
    let mut h = harness(app);
    settle(&mut h);
    h.state_mut().s.apply(Command::SetLang(Lang::En)).unwrap();
    let n_claims = h.state().s.analysis().unwrap().claims.len();
    assert!(n_claims >= 2, "both lines read");
    // the first bus chosen: "not this" among its details (the part read again without it), its chip beside the
    // buses, removed again
    h.state_mut()
        .s
        .apply(Command::Choose(wireskein_view::detail::Subject::Bus(0)))
        .unwrap();
    front(&mut h, Tab::Buses);
    front(&mut h, Tab::Detail);
    h.get_by_label("Not this bus").click_accesskit();
    h.run_steps(1);
    settle(&mut h);
    assert_eq!(h.state().s.hints.len(), 1);
    assert_eq!(h.state().s.analysis().unwrap().claims.len(), n_claims - 1);
    let chip = h.state().s.hints[0].label(Lang::En);
    h.get_by_label(&format!("{chip}  ×")).click();
    h.run_steps(1);
    settle(&mut h);
    assert!(h.state().s.hints.is_empty());
    assert_eq!(h.state().s.analysis().unwrap().claims.len(), n_claims);
    // "It is…": the form filled with the claim, sent as a hint
    wireskein_gui::steer::act(&mut h.state_mut().ctx(), 0, wireskein_gui::steer::ClaimAct::Is);
    h.run_steps(2);
    let app = h.state_mut();
    assert_eq!(app.t.decode.protocol, app.s.analysis().unwrap().claims[0].protocol);
    h.get_by_label("Read again with this as a hint").click_accesskit();
    h.run_steps(1);
    settle(&mut h);
    assert!(matches!(h.state().s.hints[0], wireskein_view::hints::Hint::Is(_)));
    // a terminal of the pair, from the palette's command: its lines drawn, one clicked shows it on the waveform
    let c = h.state().s.command_for("terminal.add").unwrap();
    h.state_mut().ctx().run(c);
    h.run_steps(3);
    let term = h.state().s.terminals.last().unwrap().id;
    assert!(h.state().shows(&Tab::Terminal(term.0)));
    let pair = h
        .state()
        .s
        .terminal_sources()
        .into_iter()
        .find(|(s, _)| matches!(s, wireskein_view::terminal::TermSource::Relation(_)))
        .unwrap()
        .0;
    h.state_mut()
        .s
        .apply(Command::TerminalShow {
            term,
            source: Some(pair),
        })
        .unwrap();
    h.run_steps(3);
    // (a taller window: in the short panel at the bottom right the row lies by the status bar)
    h.set_size(egui::vec2(1400.0, 1200.0));
    h.run_steps(3);
    // (the terminal's row: the results list shows the same line, its bus's first layer being its text lines)
    h.get_all_by_label("ACME Instruments Model One").last().unwrap().click();
    h.run_steps(2);
    // (the rows in view: the terminal followed the waveform to its centre)
    assert!(h.state().s.terminal(term).unwrap().selected.is_some());
    // the analysis exported (a save offered) and kept in the file as annotations
    h.state_mut().s.apply(Command::ExportAnalysis).unwrap();
    settle(&mut h);
    match &h.state().t.prompt {
        Some(Prompt::Save {
            what: SaveWhat::Text { text },
            path,
        }) => {
            assert!(path.ends_with("scpi.analysis.json"));
            assert!(
                text.starts_with("{\"format\":\"wireskein-analysis/1\""),
                "{}",
                &text[..80]
            );
        }
        p => panic!("{p:?}"),
    }
    h.state_mut().t.prompt = None;
    h.state_mut().s.apply(Command::SaveAnnotations).unwrap();
    settle(&mut h);
    assert!(
        wireskein_io::markers::entries(&path, "decode/annotations.json")
            .unwrap()
            .iter()
            .any(|(n, _)| n == "decode/annotations.json")
    );
    // the analysis settings: a definitions directory, its marker dialect (refused: said why) and protocol table listed
    let defs = dir.join("defs");
    std::fs::create_dir_all(defs.join("markers")).unwrap();
    std::fs::write(defs.join("markers/acme.toml"), "").unwrap();
    // and a protocol table, listed under it with what it did
    std::fs::create_dir_all(defs.join("protocols")).unwrap();
    std::fs::write(
        defs.join("protocols/link.toml"),
        include_str!("../../../examples/protocols/demo_link.toml"),
    )
    .unwrap();
    h.state_mut()
        .s
        .apply(Command::SetDefinitions(vec![defs.to_string_lossy().into()]))
        .unwrap();
    h.state_mut().t.shell.settings = Some(wireskein_gui::prefs::Page::Analysis);
    h.run_steps(2);
    h.get_by_label("markers/acme.toml");
    h.get_by_label("markers/acme.toml: format must be \"wireskein-marker-dialect/1\"");
    h.get_by_label("protocols/link.toml");
    h.get_by_label("examples.demo_link (uart, spi)");
    h.state_mut().s.apply(Command::SetLang(Lang::Ja)).unwrap();
    h.run_steps(2);
    h.state_mut().t.shell.settings = None;
    show_each(&mut h);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_settings_add_and_take_out_a_sigrok_cli_by_its_path_in_both_languages() {
    use wireskein_sources::sigrok;
    let dir = std::env::temp_dir().join(format!("wireskein-gui-sigrok-{}", std::process::id()));
    let file = dir.join(sigrok::FILE);
    let exe = std::env::current_exe().unwrap();
    for lang in [Lang::En, Lang::Ja] {
        let mut app = App::headless(args());
        app.s.lang = lang;
        app.u.sigrok_file = Some(file.clone());
        // a sigrok kind with no tool of its own (nothing scanned in a test): the section drawn, the list's failure said
        app.s.set_capture_registry(
            wireskein_capture::Registry::new()
                .with(Box::new(wireskein_capture::demo::Demo))
                .with(Box::new(sigrok::Sigrok::new(vec![]))),
        );
        let mut h = harness(app);
        h.state_mut().t.shell.settings = Some(wireskein_gui::prefs::Page::Devices);
        h.run_steps(4);
        assert!(
            h.query_all_by_label(if lang == Lang::En { "Program" } else { "プログラム" })
                .count()
                > 0
        );
        h.run_steps(2);
        h.state_mut().t.capture.sigrok_path = exe.to_string_lossy().into();
        h.state_mut().t.capture.sigrok_name = "fork1".into();
        h.run_steps(2);
        let add = if lang == Lang::En { "Add" } else { "追加" };
        h.get_all_by_label(add).last().unwrap().click_accesskit();
        h.run_steps(3);
        let have = sigrok::load_tools_file(&file).unwrap();
        assert_eq!(have.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), vec!["fork1"]);
        assert!(h.state().t.capture.sigrok_path.is_empty());
        // a sigrok source typed: the program chosen beside it
        h.state_mut().t.capture.source = Some("sigrok:demo?cli=fork1".into());
        h.run_steps(2);
        h.get_by_label(if lang == Lang::En { "Take it out" } else { "削除" })
            .click_accesskit();
        h.run_steps(3);
        assert!(sigrok::load_tools_file(&file).unwrap().is_empty());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Whether a panel is one that is seen in the main window.
fn in_front(h: &Harness<'static, App>, t: Tab) -> bool {
    h.state().shows(&t)
}

#[test]
fn the_summary_comes_forward_after_a_capture_its_rows_lead_there_and_save_asks_where() {
    use wireskein_gui::app::{Prompt, SaveWhat};
    use wireskein_view::capture::{CaptureCmd as K, Length};
    let mut h = harness(App::headless(args()));
    h.state_mut().s.apply(Command::SetLang(Lang::En)).unwrap();
    h.run_steps(2);
    assert!(!h.state().shows(&Tab::Summary), "nothing open: the start screen alone");
    let cap = |h: &mut Harness<'static, App>, c: K| h.state_mut().s.apply(Command::Capture(c)).unwrap();
    // the demo's buses (D0..D7), at 10 MHz, then at 250 kHz (too slow for the SPI's clock)
    let capture = |h: &mut Harness<'static, App>, rate: u64| {
        h.state_mut().u.actions.push(wireskein_view::command::UiAction::Capture);
        h.run_steps(3);
        cap(h, K::OpenDevice("demo:buses?type=memory&pace=fast".into()));
        h.run_steps(3);
        cap(h, K::AllLines(false));
        for i in 0..8 {
            cap(
                h,
                K::SetLine {
                    id: format!("D{i}"),
                    on: true,
                },
            );
        }
        cap(h, K::SetRate(rate));
        cap(h, K::SetLength(Length::Seconds(0.02)));
        h.run_steps(2);
        assert!(in_front(h, Tab::Capture));
        h.key_press(Key::F5);
        h.run_steps(4);
        settle(h);
    };
    capture(&mut h, 10_000_000);
    // the results' list in front once the capture is read; the results in full dropped from the Analysis band
    let l = h.state().s.lists[0].id.0;
    assert!(in_front(&h, Tab::List(l)), "the results' list brought forward");
    h.state_mut().show_tab(Tab::Summary);
    h.run_steps(3);
    assert!(in_front(&h, Tab::Summary));
    assert!(h.state().s.analysis().is_some_and(|a| a.claims.len() == 4));
    // a line a bus: its name, its channels by the device's names, how many it read (the words are the core's)
    for bus in ["UART · D0 · 115", "I2C · D1 D2", "SPI · D3"] {
        assert!(h.query_by_label_contains(bus).is_some(), "{bus}");
    }
    // a bus's row clicked: chosen (its details), its first item shown, the results list in front
    h.get_by_label_contains("UART · D0 ·").click();
    h.run_steps(3);
    let it = h.state().s.item.expect("an item chosen");
    assert_eq!(h.state().s.analysis().unwrap().claims[it.claim].roles[0].1, "D0");
    assert_eq!(h.state().s.subject(), wireskein_view::detail::Subject::Bus(it.claim));
    let _ = h.get_by_label("Not this bus");
    let l = h.state().s.lists[0].id.0;
    assert!(in_front(&h, Tab::List(l)));
    // Ctrl+S: a capture in memory asks where at its first save
    h.key_press_modifiers(Modifiers::COMMAND, Key::S);
    h.run_steps(2);
    assert!(
        matches!(
            h.state().t.prompt,
            Some(Prompt::Save {
                what: SaveWhat::Recording,
                ..
            })
        ),
        "{:?}",
        h.state().t.prompt
    );
    h.state_mut().t.prompt = None;
    // in Japanese, drawn again
    h.state_mut().s.apply(Command::SetLang(Lang::Ja)).unwrap();
    front(&mut h, Tab::Summary);
    assert!(h.query_all_by_label("結果").count() > 0);
    assert!(h.query_by_label_contains("UART · D0 ·").is_some());
    assert!(h.query_by_label("条件を決める").is_some());

    // too slow a rate: its row, and "Capture again at this rate" sets it and brings the capture panel forward
    h.state_mut().s.apply(Command::SetLang(Lang::En)).unwrap();
    h.state_mut().s.ask_unsaved = false;
    capture(&mut h, 250_000);
    // (said first, and with the rate it needs: on the line of results, and in the results in full)
    assert!(h.query_all_by_label_contains("is too low for D3").count() >= 1);
    front(&mut h, Tab::Summary);
    assert!(in_front(&h, Tab::Summary));
    assert!(h.query_all_by_label_contains("is too low for D3").count() >= 3);
    let l = h.state().s.lists[0].id.0;
    front(&mut h, Tab::List(l));
    assert!(!in_front(&h, Tab::Capture));
    // (below the panel's fold here: clicked through accesskit)
    h.get_by_label("Capture again at this rate").click_accesskit();
    h.run_steps(3);
    let rate = h.state().s.capture.settings.rate_hz;
    assert!(rate > 250_000, "{rate}");
    assert!(in_front(&h, Tab::Capture));
}

/// The app open takes the files a later start hands over (`single`, as `wireskein-gui FILE` does with the app
/// open): each in a tab of its own, the one open before kept.
#[test]
fn files_a_later_start_hands_over_open_in_tabs_of_the_app_open() {
    use wireskein_gui::single::{self, Ask, Claim};
    let dir = std::env::temp_dir().join(format!("wsk-gui-single-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let Claim::Primary(first) = single::claim(&dir, &Ask::default(), single::WAIT) else {
        panic!("the first start is the app")
    };
    let mut a = args();
    a.file = Some(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/data/examples/mixed-0.wireskein"
        )
        .into(),
    );
    let mut app = App::headless(a);
    app.inbox = Some(first.inbox.clone());
    let mut h = harness(app);
    h.run_steps(2);
    assert_eq!(h.state().tabs.len(), 1);
    // a later start, from another working directory: relative paths made whole
    let data = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/data");
    let ask = Ask {
        paths: single::absolute(
            &[
                "examples/mixed-1.wireskein".into(),
                "i2c_bench/x035_100k/c0001.wireskein".into(),
            ],
            &data,
        ),
        part: 0,
    };
    assert!(matches!(single::claim(&dir, &ask, single::WAIT), Claim::Handed));
    h.run_steps(2);
    let app = h.state();
    assert_eq!(app.tabs.len(), 3);
    let titles: Vec<String> = (0..3)
        .map(|i| {
            app.tab_session(i)
                .and_then(|s| s.doc.as_ref())
                .map(|d| d.title.clone())
                .unwrap_or_default()
        })
        .collect();
    assert_eq!(titles, ["mixed-0.wireskein", "mixed-1.wireskein", "c0001.wireskein"]);
    assert_eq!(app.active_tab(), 2);
    drop(h);
    drop(first);
    let _ = std::fs::remove_dir_all(&dir);
}
