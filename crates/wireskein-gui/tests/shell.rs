//! The window's structure without a window: the bar on the left and its sides, what is under the waveform, the
//! details of what is chosen, the settings, the bar's capture settings, and the arrangement made free and fixed
//! again (what a version before kept, too).

use eframe::egui::{self, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use wireskein_gui::App;
use wireskein_gui::app::Tab;
use wireskein_gui::args::Args;
use wireskein_gui::config::Config;
use wireskein_gui::prefs::{Ask, Page, Theme};
use wireskein_gui::shell::Side;
use wireskein_view::Lang;
use wireskein_view::capture::{CaptureCmd as K, Length};
use wireskein_view::command::{Command, UiAction};
use wireskein_view::detail::Subject;

fn args() -> Args {
    Args {
        lines: 8,
        size: (1366.0, 768.0),
        no_config: true,
        lang: Some("en".into()),
        ..Default::default()
    }
}

fn harness(app: App, w: f32, h: f32) -> Harness<'static, App> {
    Harness::builder()
        .with_size(egui::vec2(w, h))
        .with_max_steps(10_000)
        .with_accessibility_check(false)
        .build_ui_state(|ui, app: &mut App| app.frame(ui), app)
}

fn settle(h: &mut Harness<'static, App>) {
    for _ in 0..600 {
        h.step();
        if !h.state().s.busy() {
            break;
        }
    }
    h.run_steps(3);
}

/// The demo captured from the bar at the top, as a user does.
fn captured(lang: Lang, w: f32, hh: f32) -> Harness<'static, App> {
    let mut h = harness(App::headless(args()), w, hh);
    h.state_mut().s.apply(Command::SetLang(lang)).unwrap();
    h.state_mut().s.ask_unsaved = false;
    h.run_steps(3);
    let cap = |h: &mut Harness<'static, App>, c: K| h.state_mut().s.apply(Command::Capture(c)).unwrap();
    cap(&mut h, K::OpenDevice("demo:buses?type=memory&pace=fast".into()));
    h.run_steps(3);
    cap(&mut h, K::SetLength(Length::Seconds(0.02)));
    h.run_steps(2);
    let go = if lang == Lang::En {
        "● Capture"
    } else {
        "● 取り込む"
    };
    h.get_by_label(go).click();
    h.run_steps(4);
    settle(&mut h);
    assert!(h.state().s.analysis().is_some(), "{:?}", h.state().s.last_error);
    h
}

#[test]
fn the_bar_on_the_left_shows_a_side_and_folds_it() {
    let mut h = captured(Lang::En, 1366.0, 768.0);
    let sh = |h: &Harness<'static, App>| h.state().t.shell.clone();
    // a recording captured: the results in front, its channels by the device's names
    assert!(sh(&h).side_open && sh(&h).side == Side::Results);
    assert_eq!(h.state().s.doc.as_ref().unwrap().lines[0].name, "D0");
    for (name, tab) in [
        ("Find", Tab::Search),
        ("Measure", Tab::Tools),
        ("Channels", Tab::Channels),
        ("Results", Tab::Summary),
    ] {
        h.get_all_by_label(name).next().unwrap().click();
        h.run_steps(2);
        assert!(h.state().shows(&tab), "{name}");
    }
    // the item shown pressed again: its side folded away
    h.get_all_by_label("Results").next().unwrap().click();
    h.run_steps(2);
    assert!(!sh(&h).side_open);
    // a page in the side, and the way back
    h.state_mut().show_tab(Tab::Compare);
    h.run_steps(2);
    assert_eq!(sh(&h).side, Side::Measure);
    assert!(h.state().shows(&Tab::Compare) && !h.state().shows(&Tab::Tools));
    h.get_by_label("‹ Measure").click();
    h.run_steps(2);
    assert!(h.state().shows(&Tab::Tools));
    // a tool opens under the waveform, is closed, and the list is there again
    h.get_by_label_contains("Measurements · ").click();
    h.run_steps(2);
    assert!(h.state().shows(&Tab::Stats) && h.state().s.measures.on);
    h.get_all_by_label("×").last().unwrap().click();
    h.run_steps(2);
    let l = h.state().s.lists[0].id.0;
    assert!(h.state().shows(&Tab::List(l)));
    assert!(!h.state().s.measures.on, "worked out only while the table is there");
    // every panel's name opens it somewhere (the automation API's names)
    for t in Tab::SINGLE {
        h.state_mut().show_tab(t.clone());
        h.run_steps(2);
        let sh = sh(&h);
        let there = h.state().shows(&t) || matches!(t, Tab::Buses) && sh.side == Side::Results || sh.settings.is_some();
        assert!(there, "{t:?}");
        assert_eq!(Tab::from_api_name(&t.api_name().unwrap()), Some(t));
    }
}

#[test]
fn one_thing_is_chosen_and_the_details_show_it() {
    let mut h = captured(Lang::En, 1366.0, 768.0);
    let run = |h: &mut Harness<'static, App>, c: Command| {
        h.state_mut().s.apply(c).unwrap();
        h.run_steps(2);
        h.state().s.subject()
    };
    assert_eq!(h.state().s.subject(), Subject::Recording);
    assert_eq!(
        run(&mut h, Command::Choose(Subject::Channel("D1".into()))),
        Subject::Channel("D1".into())
    );
    assert_eq!(run(&mut h, Command::SelectRange { t0: 10, t1: 5000 }), Subject::Range);
    let Subject::Marker(id) = run(
        &mut h,
        Command::AddMarker {
            t: Some(1000),
            name: Some("here".into()),
        },
    ) else {
        panic!("the marker added")
    };
    let _ = h.get_by_label("Go to it");
    // gone: the recording again
    assert_eq!(run(&mut h, Command::RemoveMarker(id)), Subject::Recording);
    // the lines named by their roles from the bus's details, only then
    let i2c = h
        .state()
        .s
        .analysis()
        .unwrap()
        .claims
        .iter()
        .position(|c| c.protocol == "i2c")
        .unwrap();
    run(&mut h, Command::Choose(Subject::Bus(i2c)));
    assert_eq!(h.state().s.layout.shown_name("D1"), "D1");
    h.get_by_label("Name the channels so").click_accesskit();
    h.run_steps(2);
    assert_eq!(h.state().s.layout.shown_name("D1"), "SCL");
    // a wide window: the same in a column of its own
    h.set_size(egui::vec2(1920.0, 1080.0));
    h.run_steps(3);
    let _ = h.get_by_label("Not this bus");
}

#[test]
fn set_conditions_leads_to_them_in_the_capture_settings() {
    let mut h = captured(Lang::En, 1366.0, 1000.0);
    assert!(h.query_by_label("Pass conditions").is_none());
    h.get_by_label("Set conditions").click_accesskit();
    h.run_steps(20);
    assert!(h.state().shows(&Tab::Capture));
    // unfolded, and one ticked: the next capture is judged
    let _ = h.get_by_label("Pass conditions");
    h.get_by_label("No data lost").click_accesskit();
    h.run_steps(2);
    assert!(h.state().s.capture.settings.conditions.no_loss);
    h.get_by_label("● Capture").click();
    h.run_steps(4);
    settle(&mut h);
    assert!(h.state().shows(&Tab::Summary));
    let _ = h.get_by_label_contains("Pass (1 checks)");
    assert!(h.query_by_label("Set conditions").is_none());
}

#[test]
fn the_settings_are_a_screen_and_done_at_once() {
    let mut h = harness(App::headless(args()), 1366.0, 768.0);
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Comma);
    h.run_steps(2);
    assert_eq!(h.state().t.shell.settings, Some(Page::General));
    for lang in [Lang::En, Lang::Ja] {
        h.state_mut().s.apply(Command::SetLang(lang)).unwrap();
        for p in Page::ALL {
            h.state_mut().t.shell.settings = Some(p);
            h.run_steps(2);
        }
        // found by a word of a row, whatever its page
        h.state_mut().u.prefs.find = if lang == Lang::En { "theme" } else { "テーマ" }.into();
        h.run_steps(2);
        let name = if lang == Lang::En { "Theme" } else { "テーマ" };
        assert!(h.query_all_by_label(name).count() > 0);
        h.state_mut().u.prefs.find.clear();
    }
    h.state_mut().u.asks.push(Ask::Theme(Theme::Light));
    h.run_steps(2);
    assert!(!h.state().u.pal.dark);
    // Esc closes them
    h.key_press(Key::Escape);
    h.run_steps(2);
    assert_eq!(h.state().t.shell.settings, None);
}

#[test]
fn the_capture_settings_on_the_bar_are_the_side_s() {
    let mut h = harness(App::headless(args()), 1366.0, 768.0);
    h.run_steps(3);
    // no device open: only the device can be chosen, "Capture" shows the settings
    let q = h.state().s.quick();
    assert_eq!(
        q.iter().map(|q| q.enabled).collect::<Vec<_>>(),
        [true, false, false, false]
    );
    h.get_by_label("● Capture").click();
    h.run_steps(3);
    assert!(h.state().shows(&Tab::Capture));
    h.state_mut()
        .s
        .apply(Command::Capture(K::OpenDevice("demo:buses".into())))
        .unwrap();
    h.run_steps(3);
    // the first eight taken; a channel turned off in the list under "Channels", which stays open
    h.get_by_label("Channels 8/16").click();
    h.run_steps(2);
    h.get_all_by_label("D7").last().unwrap().click();
    h.run_steps(2);
    let on = |h: &Harness<'static, App>| h.state().s.capture.settings.lines.iter().filter(|l| l.on).count();
    assert_eq!(on(&h), 7);
    h.get_all_by_label("First 4").last().unwrap().click();
    h.run_steps(2);
    assert_eq!(on(&h), 4);
    h.key_press(Key::Escape);
    h.run_steps(2);
    // a way to take it chosen there is the side's: the fastest
    let label = h.state().s.quick()[2].value.clone();
    h.get_by_label(&format!("How {label}")).click();
    h.run_steps(2);
    h.get_all_by_label_contains("fine · 40 MS/s").last().unwrap().click();
    h.run_steps(2);
    let s = &h.state().s.capture.settings;
    assert_eq!((s.rate_hz, s.how), (40_000_000, wireskein_view::rate::How::Fine));
    // what was given last time is said while it is folded, and let go
    h.state_mut()
        .s
        .apply(Command::Capture(K::AddBus {
            protocol: "spi".into(),
            speed: None,
        }))
        .unwrap();
    h.run_steps(2);
    assert_eq!(
        h.state().s.capture.settings.lines[0].name,
        "D0",
        "no name given by itself"
    );
    h.get_by_label("Clear what is given").click_accesskit();
    h.run_steps(2);
    assert!(h.state().s.capture.settings.buses.is_empty());
}

/// The device in use is marked in the Capture side's list, in words too, and is the one the bar names; the list
/// under the bar's marks the same.
#[test]
fn the_device_in_use_is_marked_in_the_side_as_on_the_bar() {
    let mut h = harness(App::headless(args()), 1366.0, 768.0);
    h.state_mut().show_tab(Tab::Capture);
    h.run_steps(3);
    let open = |h: &mut Harness<'static, App>, source: &str| {
        h.state_mut()
            .s
            .apply(Command::Capture(K::OpenDevice(source.into())))
            .unwrap();
        h.run_steps(3);
        settle(h);
    };
    for (source, own) in [
        ("demo:counter", false),
        ("demo:buses", false),
        // by an address the listing does not give: a row of its own
        ("demo:buses?type=memory&pace=fast", true),
    ] {
        open(&mut h, source);
        let s = &h.state().s;
        let rows = wireskein_view::start::device_rows(s);
        assert_eq!(rows.len(), if own { 3 } else { 2 });
        let chosen: Vec<_> = rows.iter().filter(|d| d.chosen).collect();
        assert_eq!(chosen.len(), 1, "{source}");
        assert_eq!((chosen[0].source.as_str(), chosen[0].open), (source, true));
        // the bar: its name tells it from the other demo; its list has the same one set
        let q = &s.quick()[0];
        assert_eq!(q.value, source.split('?').next().unwrap());
        let on: Vec<_> = q.choices.iter().filter(|c| c.on).map(|c| c.label.as_str()).collect();
        assert_eq!(on, [chosen[0].label.as_str()]);
        // drawn: one row of the side says "in use", and it is that one
        let row = h.get_by_label_contains("in use");
        let node = row.accesskit_node();
        assert!(
            node.label().unwrap().starts_with(&chosen[0].label),
            "{:?}",
            node.label()
        );
        assert_eq!(node.toggled(), Some(egui::accesskit::Toggled::True));
        // the list under the bar's says it once more
        let label = format!("Device {}", q.value);
        h.get_by_label(&label).click();
        h.run_steps(3);
        settle(&mut h);
        assert_eq!(h.get_all_by_label_contains("in use").count(), 2, "{source}");
        h.key_press(Key::Escape);
        h.run_steps(2);
    }
}

#[test]
fn the_arrangement_made_free_begins_as_it_is_and_is_fixed_again() {
    let mut h = captured(Lang::En, 1366.0, 768.0);
    h.state_mut().u.asks.push(Ask::Fixed(false));
    h.run_steps(3);
    let app = h.state();
    assert!(!app.u.fixed);
    for t in [Tab::Summary, Tab::Detail, Tab::Wave(1), Tab::List(1), Tab::Capture] {
        assert!(app.dock.find_tab(&t).is_some(), "{t:?}");
    }
    assert!(app.shows(&Tab::Summary));
    // the bar on the left brings its panel forward in the dock; one closed comes back
    let i = h.state().dock.find_tab(&Tab::Search).unwrap();
    h.state_mut().dock.remove_tab(i);
    h.state_mut().u.actions.push(UiAction::FocusSearch);
    h.run_steps(3);
    assert!(h.state().shows(&Tab::Search));
    // fixed again: the one moved kept by a name, and back to it
    h.state_mut().u.asks.push(Ask::Fixed(true));
    h.run_steps(3);
    let name = "Arrangement moved last";
    assert!(h.state().config.layouts.contains_key(name));
    h.state_mut().arrange(&format!("kept:{name}"));
    h.run_steps(3);
    assert!(!h.state().u.fixed && h.state().dock.find_tab(&Tab::Search).is_some());
    // the first arrangement
    h.state_mut().u.asks.push(Ask::Reset);
    h.run_steps(3);
    assert!(h.state().u.fixed);
    // two waveforms, one under the other
    h.state_mut().arrange("two");
    h.run_steps(3);
    assert_eq!(h.state().s.views.len(), 2);
    assert!(h.state().t.wave_rects.len() >= 2);
    h.state_mut().arrange("standard");
    h.run_steps(3);
    assert_eq!(h.state().s.views.len(), 1);
}

/// The panels a version before this one kept (`dock`, no `fixed`): not let go, kept by a name; the fixed
/// arrangement first.
#[test]
fn an_arrangement_of_a_version_before_is_kept_by_a_name() {
    // (as drawn: a dock's rectangles are numbers only once it was)
    let drawn = |tabs: Vec<Tab>| {
        let mut app = App::headless(args());
        app.u.fixed = false;
        app.dock = egui_dock::DockState::new(tabs);
        let mut h = harness(app, 800.0, 600.0);
        h.run_steps(3);
        serde_json::to_value(&h.state().dock).unwrap()
    };
    let dock = drawn(vec![Tab::Wave(1), Tab::Summary, Tab::AnalysisSettings]);
    let mine = drawn(vec![Tab::Wave(1), Tab::Keys]);
    let text = serde_json::json!({
        "lang": "ja",
        "dark": false,
        "dock": dock,
        "layouts": {"mine": mine},
    })
    .to_string();
    let mut c: Config = serde_json::from_str(&text).unwrap();
    c.arrangement_carried(Lang::Ja);
    assert_eq!(c.fixed, Some(true));
    assert!(c.dock.is_none());
    assert_eq!(c.layouts.len(), 2);
    let mut app = App::headless(args());
    app.config.layouts = c.layouts.clone();
    app.arrange("kept:前の版の配置");
    assert!(!app.u.fixed && app.dock.find_tab(&Tab::AnalysisSettings).is_some());
    // once carried, a dock left free later is the user's own
    c.dock = Some(serde_json::json!({}));
    c.arrangement_carried(Lang::Ja);
    assert!(c.dock.is_some() && c.layouts.len() == 2);
}

/// Pictures of the screens, to look at (`WIRESKEIN_SHOTS=DIR cargo test ... -- --ignored screens`; `WIRESKEIN_SHOTS_ONLY`: those whose
/// names hold one of these words): drawn on the
/// CPU, no window.
#[test]
#[ignore = "pictures to look at"]
fn screens() {
    let Some(dir) = std::env::var_os("WIRESKEIN_SHOTS").map(std::path::PathBuf::from) else {
        return;
    };
    let only = std::env::var("WIRESKEIN_SHOTS_ONLY").unwrap_or_default();
    type Do = fn(&mut App);
    let states: &[(&str, Do)] = &[
        ("results", |a| {
            let _ =
                a.s.apply(Command::ShowSummaryTarget(wireskein_view::summary::Target::Bus {
                    claim: 0,
                }));
        }),
        ("channels", |a| {
            a.show_tab(Tab::Channels);
            let _ = a.s.apply(Command::Choose(Subject::Channel("D3".into())));
        }),
        ("find", |a| {
            let _ = a.s.apply(Command::AddMarker {
                t: Some(3000),
                name: Some("boot".into()),
            });
            a.show_tab(Tab::Search)
        }),
        ("measure", |a| {
            a.show_tab(Tab::Tools);
            a.show_tab(Tab::Stats);
        }),
        ("capture", |a| a.show_tab(Tab::Capture)),
        ("given", |a| {
            let mut f = a.s.capture.settings.clone();
            f.buses = wireskein_view::plan::demo_buses();
            let _ = a.s.apply(Command::Capture(K::Set(f)));
            let _ = a.s.apply(Command::Capture(K::NameByRoles));
            a.t.capture.open_optional = true;
            a.show_tab(Tab::Capture)
        }),
        ("light", |a| {
            a.set_theme(&egui::Context::default(), Theme::Light);
            let _ =
                a.s.apply(Command::ShowSummaryTarget(wireskein_view::summary::Target::Bus {
                    claim: 0,
                }));
        }),
        ("lightcapture", |a| {
            a.show_tab(Tab::Capture);
        }),
        ("start", |a| {
            a.set_theme(&egui::Context::default(), Theme::Dark);
            a.new_tab();
        }),
        ("startcapture", |a| {
            let _ = a.s.apply(Command::Capture(K::Demo));
            a.show_tab(Tab::Capture);
        }),
        ("menu@36", |_| {}),
        ("menu@88", |_| {}),
        ("menu@124", |_| {}),
        ("menu@160", |_| {}),
        ("menu@870", |a| {
            let _ = a.s.apply(Command::Capture(K::Demo));
        }),
        ("menu@960", |_| {}),
        ("menu@1190", |_| {}),
        ("decode", |a| a.show_tab(Tab::Decode)),
        // a test run (`python examples/demo_run.py DIR`): its verdict, its table
        ("run", |a| {
            if let Ok(p) = std::env::var("WIRESKEIN_SHOTS_RUN") {
                a.open_path(&p);
                a.show_tab(Tab::Run);
            }
        }),
        ("markers", |a| a.show_tab(Tab::Markers)),
        ("compare", |a| a.show_tab(Tab::Compare)),
        ("auto", |a| a.show_tab(Tab::Auto)),
        ("analyzed", |a| a.show_tab(Tab::AnalysisSettings)),
        ("drafts", |a| a.show_tab(Tab::Drafts)),
        ("pattern", |a| a.show_tab(Tab::Pattern)),
        ("periods", |a| a.show_tab(Tab::Periods)),
        ("free", |a| a.set_fixed(false)),
        ("settings", |a| a.t.shell.settings = Some(Page::General)),
        ("devices", |a| a.t.shell.settings = Some(Page::Devices)),
        ("analysis", |a| a.t.shell.settings = Some(Page::Analysis)),
        ("keys", |a| a.t.shell.settings = Some(Page::Keys)),
        ("files", |a| a.t.shell.settings = Some(Page::Files)),
        ("developer", |a| a.t.shell.settings = Some(Page::Developer)),
        ("about", |a| a.t.shell.settings = Some(Page::About)),
    ];
    for (w, hh) in [(1366.0, 768.0), (1920.0, 1080.0)] {
        for (lang, l) in [(Lang::Ja, "ja"), (Lang::En, "en")] {
            let mut h: Option<Harness<'static, App>> = None;
            for (name, set) in states {
                let file = format!("{name}-{w}-{l}");
                if !only.is_empty() && !only.split(',').any(|o| file.contains(o)) {
                    continue;
                }
                // one capture for them all, the screen as it is after it for each
                let h = h.get_or_insert_with(|| captured(lang, w, hh));
                let app = h.state_mut();
                app.set_fixed(true);
                app.t.shell = wireskein_gui::shell::Shell {
                    side_open: true,
                    ..Default::default()
                };
                set(app);
                settle(h);
                let app = h.state_mut();
                // (a context of its own: what was unfolded is unfolded in it again)
                app.t.capture.open_optional = *name == "given" || *name == "conditions";
                let mut off = wireskein_gui::shot::Offscreen::new();
                let (dark, bg) = (app.u.pal.dark, app.u.pal.panel);
                // a menu or a list of the bar opened by a click on it (`@x`: where, from the left)
                if let Some((_, x)) = name.split_once('@') {
                    let p = egui::pos2(x.parse().unwrap(), 17.0);
                    let press = |pressed| egui::Event::PointerButton {
                        pos: p,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    };
                    off.run(egui::vec2(w, hh), 1.0, dark, 2, |ui, _| app.frame(ui));
                    off.pointer = Some(p);
                    off.events = vec![press(true)];
                    off.run(egui::vec2(w, hh), 1.0, dark, 1, |ui, _| app.frame(ui));
                    off.events = vec![press(false)];
                }
                let out = off.run(egui::vec2(w, hh), 1.0, dark, 3, |ui, _| app.frame(ui));
                let px = off.paint(out, w as usize, hh as usize, bg);
                let png = wireskein_gui::png::encode(w as u32, hh as u32, &px);
                std::fs::write(dir.join(format!("{file}.png")), png).unwrap();
            }
        }
    }
}
