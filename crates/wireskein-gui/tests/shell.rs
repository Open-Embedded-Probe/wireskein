//! The window's structure without a window: the ribbon and its bands, what is under the waveform, the details of
//! what is chosen, the settings, the capture's settings on the band, and the arrangement made free and fixed again
//! (what a version before kept, too). The screen's pictures: tests/screen.rs.

use eframe::egui::{self, Key, Modifiers, accesskit::Role};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use wireskein_gui::App;
use wireskein_gui::app::Tab;
use wireskein_gui::args::Args;
use wireskein_gui::config::Config;
use wireskein_gui::prefs::{Ask, Page, Theme};
use wireskein_view::Lang;
use wireskein_view::capture::{CaptureCmd as K, Length};
use wireskein_view::command::{Command, UiAction};
use wireskein_view::detail::Subject;
use wireskein_view::ribbon::RibbonTab;

fn args() -> Args {
    Args {
        lines: 8,
        size: (1366.0, 768.0),
        no_config: true,
        lang: Some("en".into()),
        ..Default::default()
    }
}

fn harness(mut app: App, w: f32, h: f32) -> Harness<'static, App> {
    // (folded at first: here what is on the band is pressed)
    app.s.screen.folded = false;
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

/// A tool opened below, another brought to the front, a table pressed, a tool closed: the waveform never moves (one
/// height whatever is in front), and a tool closed is there again only when it is asked for.
#[test]
fn a_tool_below_keeps_the_height_and_stays_closed() {
    use wireskein_gui::shell::tools_open;
    let mut h = captured(Lang::En, 1366.0, 768.0);
    let wave = |h: &Harness<'static, App>| {
        let v = h.state().s.views[0].id.0;
        h.state().t.wave_rects[&v]
    };
    let before = wave(&h);
    assert!(before.height() > 200.0, "{before:?}");
    for tab in [Tab::Periods, Tab::Stats, Tab::Delays] {
        h.state_mut().show_tab(tab.clone());
        h.run_steps(3);
        assert!(h.state().shows(&tab));
        assert_eq!(wave(&h), before, "{tab:?} opened");
    }
    assert_eq!(tools_open(&h.state().s), [Tab::Periods, Tab::Stats, Tab::Delays]);
    for name in ["Bus settings", "Channel settings", "Results read"] {
        h.get_by_label(name).click();
        h.run_steps(3);
        assert_eq!(wave(&h), before, "{name} pressed");
    }
    // a tool behind brought to the front and closed by its cross (the lowest one at its right)
    h.state_mut().show_tab(Tab::Stats);
    h.run_steps(3);
    h.state_mut()
        .s
        .apply(Command::Screen(wireskein_view::ribbon::ScreenCmd::CloseTool(
            "stats".into(),
        )))
        .unwrap();
    h.run_steps(3);
    assert_eq!(tools_open(&h.state().s), [Tab::Periods, Tab::Delays]);
    assert_eq!(wave(&h), before, "a tool closed");
    let l = h.state().s.lists[0].id.0;
    assert!(h.state().shows(&Tab::List(l)), "the results in front after it");
    // whatever is pressed next, it does not come back
    for name in [
        "Bus settings",
        "Results read",
        "Analysis",
        "Measure",
        "Fold",
        "Results read",
    ] {
        h.get_all_by_label(name).next().unwrap().click();
        h.run_steps(3);
        assert_eq!(tools_open(&h.state().s), [Tab::Periods, Tab::Delays], "{name}");
    }
    assert!(!h.state().shows(&Tab::Stats));
    assert_eq!(wave(&h), before);
    // asked for again: back, at the end
    h.state_mut().show_tab(Tab::Stats);
    h.run_steps(3);
    assert_eq!(tools_open(&h.state().s), [Tab::Periods, Tab::Delays, Tab::Stats]);
    assert!(h.state().shows(&Tab::Stats));
    assert_eq!(wave(&h), before);
}

/// At first the band is folded, and the line of results stands at the right of the tabs where a window is wide enough
/// for it, else in a row of its own.
#[test]
fn at_first_the_waveform_has_the_height() {
    let app = App::headless(args());
    assert!(app.s.screen.folded);
    let kept = wireskein_gui::config::ShellKept::default();
    assert!(kept.band_folded);
    // (a version before kept its own default by another name: not taken for a choice)
    let old: wireskein_gui::config::ShellKept = serde_json::from_str(r#"{"folded": false}"#).unwrap();
    assert!(old.band_folded);
    // a new tab has it as the one before
    let mut app = app;
    for folded in [true, false] {
        app.s.screen.folded = folded;
        app.new_tab();
        assert_eq!(app.s.screen.folded, folded);
    }
    let at = |w: f32| {
        let mut h = captured(Lang::En, w, 768.0);
        h.state_mut().s.screen.folded = true;
        h.run_steps(3);
        let line = h.get_by_label("Analyze again").rect().center().y;
        let tab = h.get_all_by_label("Analysis").next().unwrap().rect().center().y;
        (line - tab).abs()
    };
    assert!(at(1366.0) < 4.0, "beside the tabs");
    assert!(at(800.0) > 20.0, "a row of its own");
}

#[test]
fn the_ribbon_shows_a_band_and_folds() {
    let mut h = captured(Lang::En, 1366.0, 768.0);
    let screen = |h: &Harness<'static, App>| h.state().s.screen.clone();
    // a recording captured: its results' list in front below, the band where it was; its channels by the device's
    // names
    let l = h.state().s.lists[0].id.0;
    assert!(h.state().shows(&Tab::List(l)) && screen(&h).bottom_open);
    assert_eq!(screen(&h).tab, RibbonTab::Capture);
    assert_eq!(h.state().s.doc.as_ref().unwrap().lines[0].name, "D0");
    for (name, tab) in [
        ("Analysis", RibbonTab::Analysis),
        ("Measure", RibbonTab::Tools),
        ("View", RibbonTab::View),
        ("Capture", RibbonTab::Capture),
    ] {
        h.get_all_by_label(name).next().unwrap().click();
        h.run_steps(2);
        assert_eq!(screen(&h).tab, tab, "{name}");
    }
    // folded: the tabs stay; one pressed unfolds the band at it (the waveform moves down: nothing laid over it), the
    // tab shown pressed again folds it, another is switched to
    let all_settings = |h: &Harness<'static, App>| h.query_all_by_label("All settings…").count();
    assert_eq!(all_settings(&h), 1);
    h.get_by_label("Fold the band").click();
    h.run_steps(2);
    assert!(screen(&h).folded && all_settings(&h) == 0);
    h.get_all_by_label("Analysis").next().unwrap().click();
    h.run_steps(2);
    assert!(!screen(&h).folded && screen(&h).tab == RibbonTab::Analysis);
    // (on the band by what it does there, and on the line of results as ever)
    assert_eq!(h.get_all_by_label("Read again").count(), 1);
    assert_eq!(h.get_all_by_label("Analyze again").count(), 1);
    h.get_all_by_label("Analysis").next().unwrap().click();
    h.run_steps(2);
    assert!(screen(&h).folded && screen(&h).tab == RibbonTab::Analysis);
    assert_eq!(h.query_all_by_label("Read again").count(), 0);
    assert_eq!(h.get_all_by_label("Analyze again").count(), 1);
    h.get_all_by_label("Measure").next().unwrap().click();
    h.run_steps(2);
    assert!(!screen(&h).folded && screen(&h).tab == RibbonTab::Tools);
    h.get_all_by_label("View").next().unwrap().click();
    h.run_steps(2);
    assert!(!screen(&h).folded && screen(&h).tab == RibbonTab::View);
    h.get_by_label("Fold the band").click();
    h.run_steps(2);
    assert!(screen(&h).folded);
    h.get_by_label("Keep the band open").click();
    h.run_steps(2);
    assert!(!screen(&h).folded);
    // a panel of the band drops below it and goes with its cross; a tool opens under the waveform, is closed, and
    // the list is there again
    h.state_mut().show_tab(Tab::Compare);
    h.run_steps(2);
    assert!(h.state().shows(&Tab::Compare) && screen(&h).tab == RibbonTab::Tools);
    h.state_mut().show_tab(Tab::Stats);
    h.run_steps(2);
    assert!(h.state().shows(&Tab::Stats) && h.state().s.measures.on);
    // (the cross of its tab under the waveform: the lowest one on the screen; the panel dropped has one as well)
    h.get_all_by_label("×")
        .max_by(|a, b| a.rect().center().y.total_cmp(&b.rect().center().y))
        .unwrap()
        .click();
    h.run_steps(2);
    assert!(h.state().shows(&Tab::List(l)), "{:?}", h.state().s.screen);
    assert!(!h.state().s.measures.on, "worked out only while the table is there");
    // the lists below fold and come back by a tab of theirs
    h.get_by_label("Fold").click();
    h.run_steps(2);
    assert!(!screen(&h).bottom_open);
    h.get_by_label("Bus settings").click();
    h.run_steps(2);
    assert!(screen(&h).bottom_open && h.state().shows(&Tab::Buses));
    // every panel's name opens it somewhere (the automation API's names)
    for t in Tab::SINGLE {
        h.state_mut().show_tab(t.clone());
        h.run_steps(2);
        let there = h.state().shows(&t) || h.state().t.shell.settings.is_some();
        assert!(there, "{t:?}");
        assert_eq!(Tab::from_api_name(&t.api_name().unwrap()), Some(t));
    }
}

/// No pane at either side: the waveform is as wide as the window, with the ribbon over it and the lists under it.
#[test]
fn the_waveform_takes_the_window_s_width() {
    let mut h = captured(Lang::En, 1366.0, 768.0);
    h.run_steps(2);
    let r = *h.state().t.wave_rects.values().next().unwrap();
    assert!(r.left() < 10.0 && r.right() > 1356.0, "{r:?}");
    let top = r.top();
    h.get_by_label("Fold the band").click();
    h.run_steps(3);
    let r = *h.state().t.wave_rects.values().next().unwrap();
    assert!(r.top() < top - 80.0, "the band's room given to the waveform: {r:?}");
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
    // (the results in full: dropped from the Analysis band)
    h.state_mut().show_tab(Tab::Summary);
    h.run_steps(3);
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
    h.state_mut().show_tab(Tab::Summary);
    h.run_steps(3);
    assert!(h.get_all_by_label_contains("Pass (1 check)").count() >= 1);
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
    // no device open: only the device can be chosen, "Capture" is greyed and a press of it does nothing; every
    // setting is behind the button beside it
    let q = h.state().s.quick();
    assert_eq!(
        q.iter().map(|q| q.enabled).collect::<Vec<_>>(),
        [true, false, false, false]
    );
    let go = h.get_by_label("● Capture");
    assert!(go.accesskit_node().is_disabled());
    go.click();
    h.run_steps(3);
    assert!(!h.state().shows(&Tab::Capture) && !h.state().s.capture.capturing());
    h.get_by_label("All settings…").click();
    h.run_steps(3);
    assert!(h.state().shows(&Tab::Capture));
    h.state_mut()
        .s
        .apply(Command::Capture(K::OpenDevice("demo:buses".into())))
        .unwrap();
    h.run_steps(3);
    // the first eight taken; a channel turned off in the list under "Lines used", which stays open
    h.get_by_label("Lines used 8/16").click();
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
    h.get_by_label(&format!("Rate and length {label}")).click();
    h.run_steps(2);
    // (pressed by its name: the start screen has the same row, maybe under the list)
    h.get_all_by_label_contains("fine · 40 MS/s")
        .last()
        .unwrap()
        .click_accesskit();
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
    // (what is given: under "More" at the band's end)
    h.get_all_by_label("More").last().unwrap().click();
    h.run_steps(3);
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
        assert_eq!(rows.len(), if own { 4 } else { 3 });
        let chosen: Vec<_> = rows.iter().filter(|d| d.chosen).collect();
        assert_eq!(chosen.len(), 1, "{source}");
        assert_eq!((chosen[0].source.as_str(), chosen[0].open), (source, true));
        // the bar: its name tells it from the other demo; its list has the same one set
        let q = &s.quick()[0];
        assert_eq!(q.value, source.split('?').next().unwrap());
        let on: Vec<_> = q.choices.iter().filter(|c| c.on).map(|c| c.label.as_str()).collect();
        assert_eq!(on, [chosen[0].label.as_str()]);
        // drawn: one row of the side and one of the start screen's first step say "in use", and it is that one
        let rows: Vec<_> = h.get_all_by_label_contains("in use").collect();
        assert_eq!(rows.len(), 2, "{source}");
        for row in rows {
            let node = row.accesskit_node();
            assert!(
                node.label().unwrap().starts_with(&chosen[0].label),
                "{:?}",
                node.label()
            );
            assert_eq!(node.toggled(), Some(egui::accesskit::Toggled::True));
        }
        // the list under the bar's says it once more
        let label = format!("Device {}", q.value);
        h.get_by_label(&label).click();
        h.run_steps(3);
        settle(&mut h);
        assert_eq!(h.get_all_by_label_contains("in use").count(), 3, "{source}");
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
    // a command brings its panel forward in the dock; one closed comes back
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

/// Ranges and markers on the screen (docs/design.md §6.1): a view narrowed is said on the line of results with the
/// way back beside it, a range opens in a new tab with the original's tab left, and the markers' table among the
/// lists below does its row's things.
#[test]
fn a_range_is_narrowed_to_said_in_words_and_opened_in_a_tab() {
    let mut h = captured(Lang::En, 1600.0, 900.0);
    let n = h.state().s.doc.as_ref().unwrap().n_ticks;
    let (a, b) = (n / 4, n / 2);
    h.state_mut().s.apply(Command::SelectRange { t0: a, t1: b }).unwrap();
    h.run_steps(2);
    // narrowed by its key's command: said in words, on the line of results
    h.key_press_modifiers(Modifiers::ALT, Key::R);
    h.run_steps(3);
    settle(&mut h);
    assert_eq!(h.state().s.doc.as_ref().unwrap().shown, Some((a, b)));
    assert_eq!(h.state().s.doc.as_ref().unwrap().n_ticks, n, "the recording as it is");
    let said = h.state().s.shown_text().unwrap();
    assert!(said.starts_with("Showing "), "{said}");
    let _ = h.get_by_label(said.as_str());
    // the way back is beside it
    h.get_by_label_contains("Show the whole recording (").click_accesskit();
    h.run_steps(3);
    settle(&mut h);
    assert_eq!(h.state().s.doc.as_ref().unwrap().shown, None);
    // the range in a new tab: the original's tab stays, the new one is in front with the range alone
    h.state_mut().s.apply(Command::SelectRange { t0: a, t1: b }).unwrap();
    let before = h.state().tabs.len();
    let c = h.state().s.command_for("range.open_tab").unwrap();
    assert_eq!(c, Command::OpenRangeTab(wireskein_view::range::RangeFrom::Auto));
    assert_eq!(
        h.state_mut().s.apply(c).unwrap(),
        wireskein_view::Outcome::Ui(UiAction::OpenRangeTab)
    );
    h.state_mut().u.actions.push(UiAction::OpenRangeTab);
    h.run_steps(4);
    settle(&mut h);
    assert_eq!(h.state().tabs.len(), before + 1);
    assert_eq!(h.state().s.doc.as_ref().unwrap().n_ticks, b - a);
    h.state_mut().u.actions.push(UiAction::PrevTab);
    h.run_steps(3);
    assert_eq!(h.state().s.doc.as_ref().unwrap().n_ticks, n);
    // the markers' table among the lists below: a row selects its range and hides its marker
    h.state_mut()
        .s
        .apply(Command::AddSpanMarker {
            t0: a,
            t1: b,
            name: Some("scene".into()),
        })
        .unwrap();
    h.state_mut().s.apply(Command::ClearRange).unwrap();
    h.state_mut().t.tabs_wanted.push(Tab::Markers);
    h.run_steps(4);
    assert_eq!(
        h.state().s.screen.bottom,
        wireskein_view::ribbon::Bottom::Tool("markers".into())
    );
    h.get_by_label("Select scene").click_accesskit();
    h.run_steps(2);
    assert_eq!(h.state().s.selection, Some((a, b)));
    h.get_by_label("Hide scene").click_accesskit();
    h.run_steps(3);
    assert_eq!(h.state().s.n_markers_hidden(), 1);
    let _ = h.get_by_label("1 marker hidden");
    let _ = h.get_by_label("Show scene");
}

/// "Cursor A here" of the waveform's menu puts the cursor where the right click was, not where the pointer is when
/// the entry is pressed (on the menu) and not at the view's middle.
#[test]
fn the_waveform_s_menu_puts_a_cursor_where_it_was_opened() {
    let mut h = captured(Lang::En, 1366.0, 768.0);
    let v = h.state().s.views[0].id;
    let r = h.state().t.wave_rects[&v.0];
    let vp = h.state().s.view_by(v).unwrap().vp;
    // the plot is the view's width at the right of the waveform's rect; a point a fifth along it, low in the lanes
    let plot_l = r.right() - vp.width;
    let p = egui::pos2(plot_l + vp.width * 0.2, r.bottom() - 30.0);
    let want = vp.t_of(vp.width * 0.2).round() as i64;
    let middle = vp.t_of(vp.width * 0.5).round() as i64;
    for pressed in [true, false] {
        h.input_mut().events.push(egui::Event::PointerMoved(p));
        h.input_mut().events.push(egui::Event::PointerButton {
            pos: p,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: Default::default(),
        });
        h.step();
    }
    h.run_steps(3);
    let at = h.state().t.menu_at.expect("the menu's place kept");
    assert_eq!(at.t.round() as i64, want);
    // (the press moves the pointer onto the entry: the session's hover is no longer the place)
    h.get_by_label_contains("Cursor A here").click();
    h.run_steps(3);
    let a = h.state().s.cursors[0].expect("cursor A put");
    let px = |t: i64| (vp.x_of(t as f64) - vp.x_of(want as f64)).abs();
    assert!(
        px(a) <= 1.5,
        "cursor A at {a}, the click at {want} (the middle {middle})"
    );
}

/// Files opened at once that were captured together (one holds its alignment to the other, whatever its name): one
/// tab, the one under the other; another beside them in a tab of its own.
#[test]
fn files_captured_together_open_in_one_tab() {
    let dir = std::env::temp_dir().join(format!("wsk-with-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let from = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/data/examples");
    let file = |from_: &str, name: &str| {
        std::fs::copy(from.join(from_), dir.join(name)).unwrap();
        dir.join(name)
    };
    let main = file("mixed-1.wireskein", "main.wireskein");
    let other = file("mixed-0.wireskein", "current.wireskein");
    let alone = file("mixed-0.wireskein", "alone.wireskein");
    let mut entry = wireskein_io::j::J::dict();
    entry.set("offset_ticks", 5.0);
    entry.set("scale", 1.0);
    wireskein_io::alignment::save_between(&other, &main, &entry).unwrap();
    let mut h = harness(App::headless(args()), 1366.0, 768.0);
    h.run_steps(3);
    let all = [&other, &alone, &main].map(|p| p.to_string_lossy().to_string());
    h.state_mut().open_paths(&all);
    settle(&mut h);
    assert_eq!(h.state().tabs.len(), 2);
    assert_eq!(h.state().t.not_opened, None);
    // (the set stands where its first file did)
    assert_eq!(h.state().s.doc.as_ref().unwrap().title, "alone.wireskein");
    h.state_mut().open_paths(&all[..1]);
    h.state_mut().open_paths(&[all[2].clone(), all[0].clone()]);
    settle(&mut h);
    let d = h.state().s.doc.as_ref().unwrap();
    let under: Vec<&str> = d.beside.iter().map(|r| r.doc.title.as_str()).collect();
    assert_eq!((d.title.as_str(), under), ("main.wireskein", vec!["current.wireskein"]));
    assert_eq!(h.state().tabs.len(), 4);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A long file is read on a thread of its own: the window is drawn meanwhile and says so, a short one asked for after
/// it opens at once, and what could not be opened with the long one is said once it is read. Stopped, it is not opened.
#[test]
fn a_long_file_is_read_while_the_window_is_drawn() {
    let dir = std::env::temp_dir().join(format!("wsk-long-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = |name: &str, text: &str| {
        let p = dir.join(name);
        std::fs::write(&p, text).unwrap();
        p.to_string_lossy().to_string()
    };
    let head = "$timescale 1 us $end\n$var wire 1 a A $end\n$enddefinitions $end\n";
    let mut long = head.to_string();
    for i in 0..150_000 {
        long += &format!("#{}\n{}a\n", i * 10, i % 2);
    }
    let (long, short) = (
        file("long.vcd", &long),
        file("short.vcd", &format!("{head}#0\n0a\n#5\n1a\n#9\n")),
    );
    let notes = file("notes.txt", "hello");
    let mut h = harness(App::headless(args()), 1366.0, 768.0);
    h.run_steps(3);
    h.state_mut().reader = Some(wireskein_view::ahead::Reader::new(std::sync::Arc::new(|| {})));
    let read = |h: &mut Harness<'static, App>| {
        let t = std::time::Instant::now();
        while h.state().reader.as_ref().unwrap().reading().is_some() {
            assert!(t.elapsed().as_secs() < 60, "still reading");
            std::thread::sleep(std::time::Duration::from_millis(10));
            h.run_steps(1);
        }
        settle(h);
    };
    h.state_mut().open_paths(&[notes, long.clone()]);
    assert!(h.state().s.doc.is_none());
    h.state_mut().open_paths(&[short]);
    assert_eq!(h.state().s.doc.as_ref().unwrap().title, "short.vcd");
    read(&mut h);
    assert_eq!(h.state().tabs.len(), 2);
    assert_eq!(h.state().s.doc.as_ref().unwrap().title, "long.vcd");
    assert_eq!(h.state().u.reading, None);
    let (m, error, _) = h.state().u.status.clone().unwrap();
    assert!(error && m.contains("notes.txt"), "{m}");
    // read again, and opened to compare with: each read the same way before it is done
    let wait = |h: &mut Harness<'static, App>, done: &dyn Fn(&App) -> bool| {
        let t = std::time::Instant::now();
        while !done(h.state()) {
            assert!(t.elapsed().as_secs() < 60, "still reading");
            std::thread::sleep(std::time::Duration::from_millis(10));
            h.run_steps(1);
        }
        settle(h);
    };
    let generation = |a: &App| a.s.doc.as_ref().unwrap().generation;
    let first = generation(h.state());
    assert!(h.state_mut().ctx().run(Command::Reload));
    assert_eq!(generation(h.state()), first);
    wait(&mut h, &|a| generation(a) != first);
    assert_eq!(h.state().s.doc.as_ref().unwrap().title, "long.vcd");
    assert!(h.state_mut().ctx().run(Command::OpenReference { path: long.clone() }));
    assert!(h.state().s.reference.is_none());
    wait(&mut h, &|a| a.s.reference.is_some());
    h.state_mut().s.apply(Command::CloseReference).unwrap();
    // saved: written on a thread of its own, the window drawn meanwhile; nothing else left beside it
    h.state_mut().writer = Some(std::sync::Arc::new(|| {}));
    let to = dir.join("long.wireskein");
    let save = |path: &std::path::Path| wireskein_gui::app::Prompt::Save {
        what: wireskein_gui::app::SaveWhat::Recording,
        path: path.to_string_lossy().into(),
    };
    let i = h.state().active_tab();
    h.state_mut().prompt_go_at(i, save(&to));
    assert_eq!(h.state().s.doc.as_ref().unwrap().title, "long.vcd");
    let t = std::time::Instant::now();
    while h.state().s.doc.as_ref().unwrap().title != "long.wireskein" {
        assert!(t.elapsed().as_secs() < 60, "still writing");
        std::thread::sleep(std::time::Duration::from_millis(10));
        h.run_steps(1);
    }
    assert!(to.is_file());
    assert_eq!(h.state().u.writing, None);
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 4);
    // stopped before it is read: no tab of it
    h.state_mut().open_paths(&[long]);
    h.state_mut().u.stop_reading = true;
    h.run_steps(3);
    assert!(h.state().reader.as_ref().unwrap().reading().is_none());
    assert_eq!(h.state().tabs.len(), 2);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Several files opened at once: each in a tab of its own, and those that do not open are all named with why, on the
/// start screen when the tab in front is empty and on the status line; one that opens after them hides nothing. A
/// recent file pressed on the start screen opens at once.
#[test]
fn files_opened_at_once_and_those_that_do_not_are_all_named() {
    let dir = std::env::temp_dir().join(format!("wsk-many-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = |name: &str, text: &str| {
        let p = dir.join(name);
        std::fs::write(&p, text).unwrap();
        p.to_string_lossy().to_string()
    };
    let rows = "Time [s],A,B\n0,0,1\n0.001,1,1\n0.002,0,0\n";
    let (one, two) = (file("one.csv", rows), file("two.csv", rows));
    let (notes, empty) = (file("notes.txt", "hello"), file("empty.sr", ""));
    let mut h = harness(App::headless(args()), 1366.0, 768.0);
    h.run_steps(3);
    let shown = |h: &Harness<'static, App>, text: &str| h.query_all_by_label_contains(text).count();
    let status = |h: &Harness<'static, App>| h.state().u.status.clone().map(|(m, e, _)| (m, e));

    // two that do not open: one empty tab, both named on its start screen
    h.state_mut().open_paths(&[notes.clone(), empty.clone()]);
    h.run_steps(3);
    assert_eq!(h.state().tabs.len(), 1);
    let why = h.state().t.not_opened.clone().unwrap();
    assert_eq!(why.lines().count(), 2, "{why}");
    assert!(why.contains("notes.txt") && why.contains("empty.sr"), "{why}");
    assert!(shown(&h, "notes.txt could not be opened") >= 1);

    // one that does not, between two that do: two tabs, and it is still named
    h.state_mut().open_paths(&[one.clone(), notes.clone(), two.clone()]);
    settle(&mut h);
    assert_eq!(h.state().tabs.len(), 2);
    assert_eq!(h.state().s.doc.as_ref().unwrap().lines.len(), 2);
    assert_eq!(h.state().t.not_opened, None);
    let (m, error) = status(&h).unwrap();
    assert!(error && m.contains("notes.txt"), "{m}");

    // a folder: the recordings in it, each in a tab; one with none is named
    let folder = dir.join("set");
    std::fs::create_dir_all(folder.join("empty")).unwrap();
    for name in ["b.csv", "a.CSV"] {
        std::fs::write(folder.join(name), rows).unwrap();
    }
    std::fs::write(folder.join("read me.txt"), "hello").unwrap();
    let at = |p: &std::path::Path| p.to_string_lossy().to_string();
    h.state_mut().open_paths(&[at(&folder)]);
    settle(&mut h);
    assert_eq!(h.state().tabs.len(), 4);
    assert_eq!(h.state().s.doc.as_ref().unwrap().title, "b.csv");
    h.state_mut().open_paths(&[at(&folder.join("empty"))]);
    let (m, error) = status(&h).unwrap();
    assert!(error && m.contains("empty could not be opened"), "{m}");
    assert_eq!(h.state().tabs.len(), 4);

    // the recent one pressed on an empty tab's start screen: open, nothing asked
    h.state_mut().new_tab();
    h.run_steps(3);
    assert!(h.state().s.doc.is_none());
    h.get_by_role_and_label(Role::Link, "one.csv").click();
    settle(&mut h);
    assert!(h.state().t.prompt.is_none());
    assert!(h.state().s.doc.is_some(), "{:?}", h.state().s.last_error);
    assert_eq!(h.state().tabs.len(), 5);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A sigrok session with a marker saved (Ctrl+S): offered beside it as a WireSkein file under a name no file has, a
/// name that has one said to be written over; once saved the recording is that file's, among the recent ones, and the
/// next save asks nothing.
#[test]
fn a_file_of_another_format_is_saved_beside_it() {
    use wireskein_gui::app::Prompt;
    let dir = std::env::temp_dir().join(format!("wsk-beside-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let from = dir.join("bus.csv");
    std::fs::write(&from, "Time [s],A,B\n0,0,1\n0.001,1,1\n0.002,0,0\n").unwrap();
    std::fs::write(dir.join("bus.wireskein"), "another day's").unwrap();
    let mut h = harness(App::headless(args()), 1366.0, 768.0);
    h.run_steps(2);
    h.state_mut().open_path(&from.to_string_lossy());
    settle(&mut h);
    let mark = |h: &mut Harness<'static, App>, t: i64| {
        let c = Command::AddMarker { t: Some(t), name: None };
        h.state_mut().s.apply(c).unwrap();
        h.run_steps(2);
    };
    let ctrl_s = |h: &mut Harness<'static, App>| {
        h.key_press_modifiers(Modifiers::CTRL | Modifiers::COMMAND, Key::S);
        h.run_steps(3);
    };
    mark(&mut h, 1);
    ctrl_s(&mut h);
    let Some(Prompt::Save { path, what }) = h.state().t.prompt.clone() else {
        panic!("asked where: {:?}", h.state().u.status)
    };
    let to = dir.join("bus-2.wireskein");
    assert_eq!(std::path::Path::new(&path), to);
    // a name that has a file: said so
    let over = "There is a file of this name";
    assert_eq!(h.query_all_by_label_contains(over).count(), 0);
    h.state_mut().t.prompt = Some(Prompt::Save {
        what,
        path: dir.join("bus.wireskein").to_string_lossy().into(),
    });
    h.run_steps(2);
    assert_eq!(h.query_all_by_label_contains(over).count(), 1);
    h.state_mut().t.prompt = None;
    ctrl_s(&mut h);
    h.query_all_by_label("Save").last().unwrap().click();
    h.run_steps(3);
    let app = h.state();
    assert!(
        app.t.prompt.is_none() && app.s.unsaved().is_none(),
        "{:?}",
        app.u.status
    );
    assert_eq!(app.s.doc.as_ref().unwrap().title, "bus-2.wireskein");
    assert_eq!(app.u.recent.first().map(std::path::Path::new), Some(to.as_path()));
    assert_eq!(std::fs::read(dir.join("bus.wireskein")).unwrap(), b"another day's");
    mark(&mut h, 2);
    ctrl_s(&mut h);
    let app = h.state();
    assert!(
        app.t.prompt.is_none() && app.s.unsaved().is_none(),
        "{:?}",
        app.u.status
    );
    let _ = std::fs::remove_dir_all(&dir);
}
