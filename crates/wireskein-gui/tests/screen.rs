//! The screen as design §6 has it, without a window: the top line, the ribbon and its bands, the line of results, the
//! lanes' labels, and the lists below. With WIRESKEIN_PICTURES set to a directory, the screen in each state is
//! written there as PNG to look at.

use eframe::egui::{self};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use wireskein_gui::App;
use wireskein_gui::args::Args;
use wireskein_view::Lang;
use wireskein_view::capture::{CaptureCmd as K, Length};
use wireskein_view::command::Command;
use wireskein_view::detail::Subject;
use wireskein_view::ribbon::{RibbonTab, ScreenCmd};

const W: f32 = 1366.0;
const H: f32 = 768.0;

fn args(lang: Lang) -> Args {
    Args {
        lines: 8,
        size: (W, H),
        no_config: true,
        lang: Some(lang.code().into()),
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

fn run(h: &mut Harness<'static, App>, c: Command) {
    h.state_mut().s.apply(c).unwrap();
    h.run_steps(3);
}

/// The screen written to WIRESKEIN_PICTURES when it is set.
fn keep(h: &mut Harness<'static, App>, name: &str, lang: Lang) {
    keep_as(h, name, lang, true)
}

/// `work`: with the work behind the window going on (else as it stands: a state that passes).
fn keep_as(h: &mut Harness<'static, App>, name: &str, lang: Lang, work: bool) {
    if let Some(dir) = std::env::var_os("WIRESKEIN_PICTURES") {
        let size = h.ctx.content_rect().size();
        let (px, w, hh) = h.state_mut().window_image((size.x, size.y), 1.0, 5, work);
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = format!("{name}-{}.png", lang.code());
        std::fs::write(dir.join(file), wireskein_gui::png::encode(w, hh, &px)).unwrap();
    }
}

fn started(lang: Lang, w: f32, hh: f32) -> Harness<'static, App> {
    let mut h = harness(App::headless(args(lang)), w, hh);
    h.state_mut().s.ask_unsaved = false;
    h.run_steps(3);
    h
}

/// The demo opened as the device and captured by the top line's button.
fn captured(lang: Lang, w: f32, hh: f32, source: &str) -> Harness<'static, App> {
    captured_for(lang, w, hh, source, 0.02)
}

/// A capture of `seconds` taken from `source` and read.
fn captured_for(lang: Lang, w: f32, hh: f32, source: &str, seconds: f64) -> Harness<'static, App> {
    let mut h = started(lang, w, hh);
    run(&mut h, Command::Capture(K::OpenDevice(source.into())));
    run(&mut h, Command::Capture(K::SetLength(Length::Seconds(seconds))));
    let go = wireskein_view::text::tr("quick.capture", lang);
    h.get_all_by_label_contains(go).next().unwrap().click();
    h.run_steps(4);
    settle(&mut h);
    assert!(h.state().s.analysis().is_some(), "{:?}", h.state().s.last_error);
    h
}

#[test]
fn the_screen_in_its_states() {
    for lang in [Lang::Ja, Lang::En] {
        // the start: nothing open, no device
        let mut h = started(lang, W, H);
        keep(&mut h, "01-start", lang);
        // a device connected: one press from here
        run(
            &mut h,
            Command::Capture(K::OpenDevice("demo:buses?type=memory&pace=fast".into())),
        );
        keep(&mut h, "02-start-device", lang);
        drop(h);
        // read
        let mut h = captured(lang, W, H, "demo:buses?type=memory&pace=fast");
        keep(&mut h, "03-read", lang);
        // one channel's name pressed on its label: chosen, its card open at the label; the tab shown stays
        for c in h.state().s.label_press("D1", false, false) {
            run(&mut h, c);
        }
        assert_eq!(h.state().s.screen.tab, RibbonTab::Capture);
        assert!(h.state().s.chan_card().is_some());
        keep(&mut h, "04-channel-card", lang);
        // one more with Ctrl: the same card for both
        for c in h.state().s.label_press("D3", true, false) {
            run(&mut h, c);
        }
        assert_eq!(h.state().s.chan_card().map(|c| c.keys.len()), Some(2));
        keep(&mut h, "04b-channel-card-several", lang);
        run(&mut h, Command::Screen(ScreenCmd::Card(false)));
        keep(&mut h, "05-channel-card-closed", lang);
        // three ticked: the band and the table's bulk row change them together
        run(
            &mut h,
            Command::PickChannels {
                keys: vec!["D0".into(), "D1".into(), "D2".into()],
            },
        );
        h.state_mut().show_tab(wireskein_gui::app::Tab::Channels);
        h.run_steps(3);
        keep(&mut h, "06-three", lang);
        for (tab, name) in [
            (RibbonTab::Capture, "07-capture"),
            (RibbonTab::Analysis, "08-analysis"),
            (RibbonTab::Tools, "09-tools"),
            (RibbonTab::View, "10-view"),
        ] {
            run(&mut h, Command::Screen(ScreenCmd::Tab(tab)));
            keep(&mut h, name, lang);
        }
        h.state_mut().show_tab(wireskein_gui::app::Tab::Buses);
        h.run_steps(3);
        keep(&mut h, "11-buses", lang);
        // folded
        run(&mut h, Command::Screen(ScreenCmd::Fold(true)));
        keep(&mut h, "12-folded", lang);
        run(&mut h, Command::Screen(ScreenCmd::BottomOpen(false)));
        keep(&mut h, "13-folded-both", lang);
        // narrow: groups fold to a button each
        let mut h = captured(lang, 900.0, 700.0, "demo:buses?type=memory&pace=fast");
        keep(&mut h, "14-narrow", lang);
        // a loss
        let mut h = captured(lang, W, H, "demo:counter?lines=8&chunk=4096&drop=3&pace=fast");
        keep(&mut h, "15-loss", lang);
    }
}

#[test]
fn the_panels_dropped_and_a_capture_running() {
    use wireskein_gui::app::Tab;
    for lang in [Lang::Ja, Lang::En] {
        // the capture's settings in full, dropped below the band, before a recording
        let mut h = started(lang, W, H);
        run(&mut h, Command::Capture(K::OpenDevice("demo:buses?type=memory".into())));
        h.state_mut().show_tab(Tab::Capture);
        h.run_steps(3);
        assert!(h.state().shows(&Tab::Capture));
        keep(&mut h, "20-capture-panel", lang);
        // a capture running: the line of results is its progress, with Stop
        h.key_press(egui::Key::Escape);
        h.run_steps(2);
        // (slow and short: 1 MS/s for 50 ms)
        run(&mut h, Command::Capture(K::SetRate(1_000_000)));
        run(&mut h, Command::Capture(K::SetLength(Length::Seconds(0.05))));
        // (and a trigger on a line)
        let line = h.state().s.capture.settings.lines[7].id.clone();
        run(
            &mut h,
            Command::Capture(K::SetTriggerMark {
                line,
                mark: wireskein_view::capture::TrigMark::Rise,
            }),
        );
        keep(&mut h, "20b-trigger-set", lang);
        let go = wireskein_view::text::tr("quick.capture", lang);
        h.get_all_by_label_contains(go).next().unwrap().click();
        // (queued at once; a memory of the demo is read in a moment)
        h.step();
        assert!(h.state().s.capture.capturing(), "{:?}", h.state().s.last_error);
        eprintln!("DBG keep");
        keep(&mut h, "21-capturing", lang);
        eprintln!("DBG kept");
        let stop = wireskein_view::text::tr("quick.stop", lang);
        assert!(
            h.query_all_by_label_contains(stop).count() >= 2,
            "Stop on the top line and on the line of results"
        );
        h.run_steps(4);
        settle(&mut h);
        assert!(!h.state().s.capture.capturing() && h.state().s.analysis().is_some());
        keep(&mut h, "22-read-triggered", lang);
        // the results in full and a bus's details
        h.state_mut().show_tab(Tab::Summary);
        h.run_steps(3);
        keep(&mut h, "23-summary", lang);
        if h.state().s.analysis().is_some_and(|a| !a.claims.is_empty()) {
            run(&mut h, Command::Choose(Subject::Bus(0)));
            keep(&mut h, "24-bus-detail", lang);
        }
        // a range chosen: what it holds at the lists' right
        h.key_press(egui::Key::Escape);
        h.run_steps(2);
        run(&mut h, Command::SelectRange { t0: 2_000, t1: 9_000 });
        assert_eq!(h.state().s.subject(), Subject::Range);
        keep(&mut h, "25-range", lang);
        // free: the ribbon over the dock
        h.state_mut().set_fixed(false);
        h.run_steps(3);
        keep(&mut h, "26-free", lang);
    }
}

/// A capture running: the line of results is how it goes, with Stop, as the top line has it.
#[test]
fn a_capture_running_is_on_the_line_of_results() {
    for lang in [Lang::Ja, Lang::En] {
        let mut h = started(lang, W, H);
        run(
            &mut h,
            Command::Capture(K::OpenDevice("demo:buses?type=memory&pace=fast".into())),
        );
        run(&mut h, Command::Capture(K::SetLength(Length::Seconds(0.02))));
        let go = wireskein_view::text::tr("quick.capture", lang);
        h.get_all_by_label_contains(go).next().unwrap().click();
        // (the frame of the press: begun, and nothing of it done yet; the harness does a capture within a frame)
        h.step();
        assert!(h.state().s.capture.capturing(), "{:?}", h.state().s.last_error);
        let line = h.state().s.result_line();
        let live = line.live.expect("the line is the capture's while it runs");
        assert!(!live.state.is_empty() && !live.stopping);
        keep_as(&mut h, "21-capturing", lang, false);
        h.run_steps(4);
        settle(&mut h);
        assert!(!h.state().s.capture.capturing());
        assert!(h.state().s.result_line().live.is_none());
        assert!(h.state().s.analysis().is_some(), "what was taken is read");
    }
}

/// Ranges and markers (docs/design.md §6.1): the view narrowed said on the line of results and on the overview,
/// the "Range" group of the View tab, the markers' table among the lists below, markers hidden said with their
/// count.
#[test]
fn ranges_and_markers_on_the_screen() {
    use wireskein_view::range::RangeFrom;
    for lang in [Lang::Ja, Lang::En] {
        let mut h = captured(lang, W, H, "demo:buses?type=memory&pace=fast");
        let n = h.state().s.doc.as_ref().unwrap().n_ticks;
        for (k, name) in [(2, "start"), (5, "ack")] {
            run(
                &mut h,
                Command::AddMarker {
                    t: Some(n * k / 8),
                    name: Some(name.into()),
                },
            );
        }
        run(
            &mut h,
            Command::AddSpanMarker {
                t0: n * 3 / 8,
                t1: n / 2,
                name: Some("scene".into()),
            },
        );
        run(&mut h, Command::Screen(ScreenCmd::Tab(RibbonTab::View)));
        h.state_mut().show_tab(wireskein_gui::app::Tab::Markers);
        h.run_steps(3);
        keep(&mut h, "30-markers-table", lang);
        // narrowed to the span marker's range: said in words with the way back, the overview of the range only
        run(&mut h, Command::Narrow(RangeFrom::Ticks(n / 4, n * 3 / 4)));
        settle(&mut h);
        let said = h.state().s.shown_text().expect("narrowed");
        let _ = h.get_all_by_label(said.as_str()).next().expect("said on the screen");
        keep(&mut h, "31-narrowed", lang);
        // one marker hidden, then all: the count is said
        let id = h.state().s.marker_rows()[1].id;
        run(&mut h, Command::HideMarker { id, hidden: true });
        keep(&mut h, "32-marker-hidden", lang);
        run(&mut h, Command::HideMarkers(true));
        keep(&mut h, "33-markers-all-hidden", lang);
        run(&mut h, Command::ShowWhole);
        settle(&mut h);
        assert!(h.state().s.shown_text().is_none());
    }
}

/// A lane's eye makes it a thin lane of its name, and the thin lane's eye brings it back; thin lanes left out are
/// said on the line of results with both ways back; lanes out of sight are counted at the top and the foot of the
/// labels' column, and a press there scrolls.
#[test]
fn hidden_lanes_are_thin_and_lanes_out_of_sight_are_said() {
    use wireskein_view::layout::THIN_H;
    use wireskein_view::plan::fill;
    use wireskein_view::text::tr;
    for lang in [Lang::Ja, Lang::En] {
        let mut h = captured(lang, W, H, "demo:buses?type=memory&pace=fast");
        let said = |key: &'static str, line: &str| fill(tr(key, lang), &[("line", line.to_string())]);
        let thin = |h: &Harness<'static, App>, key: &str| {
            let d = h.state().s.doc.as_ref().unwrap();
            let i = d.line_index(key).unwrap();
            h.state()
                .s
                .lanes()
                .into_iter()
                .find(|l| l.kind == wireskein_view::layout::LaneKind::Digital(i))
                .map(|l| (l.thin, l.height))
        };
        let lanes_before = h.state().s.lanes().len();
        // the eye of D2's label
        h.get_by_label(said("ll.hide", "D2").as_str()).click();
        h.run_steps(3);
        assert_eq!(thin(&h, "D2"), Some((true, THIN_H)));
        assert!(h.state().s.lanes().len() <= lanes_before);
        h.get_by_label(said("ll.hide", "D5").as_str()).click();
        h.run_steps(3);
        keep(&mut h, "40-lanes-thin", lang);
        // the thin lane's eye: back as it was
        h.get_by_label(said("ll.show", "D5").as_str()).click();
        h.run_steps(3);
        assert!(matches!(thin(&h, "D5"), Some((false, x)) if x > THIN_H));
        // the hidden ones left out: said in words, with both ways back
        run(&mut h, Command::Screen(ScreenCmd::Tab(RibbonTab::View)));
        // (its group is on the band, or folded to a button at this language's width: then as a key asks for it)
        let leave_out = |h: &mut Harness<'static, App>| {
            let c = h.state().s.command_for("view.hidden_out").unwrap();
            let pressed = h
                .query_by_label(tr("rb.short.view.hidden_out", lang))
                .map(|b| b.click())
                .is_some();
            if !pressed {
                h.state_mut().s.apply(c).unwrap();
            }
            h.run_steps(3);
        };
        leave_out(&mut h);
        assert!(h.state().s.layout.omit_hidden && thin(&h, "D2").is_none());
        let note = fill(tr("range.rows_out", lang), &[("n", "1".to_string())]);
        let _ = h.get_all_by_label(note.as_str()).next().expect("said on the screen");
        keep(&mut h, "41-hidden-lanes-out", lang);
        h.get_all_by_label_contains(tr("range.rows_thin", lang))
            .next()
            .unwrap()
            .click();
        h.run_steps(3);
        assert!(!h.state().s.layout.omit_hidden && thin(&h, "D2") == Some((true, THIN_H)));
        leave_out(&mut h);
        h.get_all_by_label_contains(tr("range.rows_show", lang))
            .next()
            .unwrap()
            .click();
        h.run_steps(3);
        assert!(h.state().s.layout.hidden_keys().is_empty());
        run(&mut h, Command::OmitHidden(false));

        // a low window: more lanes than it holds
        let mut h = captured(lang, W, 520.0, "demo:buses?type=memory&pace=fast");
        let view = h.state().s.focus;
        let more = |h: &Harness<'static, App>| {
            // (the room the lanes are drawn in is the frontend's: any height near it counts the same way)
            let s = &h.state().s;
            let total: f32 = s.lanes().iter().map(|l| l.height).sum();
            (s.view_by(view).unwrap().scroll_y, total)
        };
        let (y0, _) = more(&h);
        assert_eq!(y0, 0.0);
        keep(&mut h, "42-lanes-more-below", lang);
        let below = h
            .query_all_by_label_contains(tr("ll.more_below_said", lang).split("{n}").last().unwrap())
            .next()
            .expect("the lanes below are said");
        below.click();
        h.run_steps(3);
        let (y1, _) = more(&h);
        assert!(y1 > 0.0, "a press scrolls the lanes");
        let _ = h
            .query_all_by_label_contains(tr("ll.more_above_said", lang).split("{n}").last().unwrap())
            .next()
            .expect("the lanes above are said");
        keep(&mut h, "43-lanes-more-above", lang);
    }
}

/// The results list is told what to show in steps: the buses as chips, the layers of the one chosen as buttons,
/// confirmed or candidates as a switch; in a narrow window the chips that find no room are under "N more".
#[test]
fn a_results_list_is_chosen_by_chips_and_layer_buttons() {
    use wireskein_view::text::tr;
    for lang in [Lang::Ja, Lang::En] {
        let mut h = captured(lang, W, H, "demo:buses?type=memory&pace=fast");
        let list = h.state().s.lists[0].id;
        let pick = |h: &Harness<'static, App>| h.state().s.list_pick(list).expect("buses read");
        let shows = |h: &Harness<'static, App>| {
            let m = h.state().s.list(list).unwrap();
            (m.claim, m.layer)
        };
        let bus_label = |chip: &str| format!("{}: {chip}", tr("pick.buses", lang));
        let p = pick(&h);
        keep(&mut h, "44-list-pick", lang);
        // a chip of another bus: the list shows it, and the chip is the one chosen
        let other = p.buses.iter().find(|b| !b.on && b.sure).unwrap().clone();
        h.get_by_label(bus_label(&other.chip).as_str()).click();
        h.run_steps(3);
        assert_eq!(shows(&h).0, other.claim);
        let p = pick(&h);
        assert!(p.buses.iter().find(|b| b.claim == other.claim).unwrap().on);
        // a layer's button
        let l = p.layers.iter().find(|l| !l.on).unwrap().clone();
        let layer_label = format!("{}: {} ({})", tr("pick.layers", lang), l.name, l.count);
        h.get_by_label(layer_label.as_str()).click();
        h.run_steps(3);
        assert_eq!(shows(&h), (other.claim, l.layer));
        keep(&mut h, "45-list-pick-layer", lang);
        // the switch: the candidates' side, then back (the demo's four buses are all confirmed at this length, and
        // the switch is not there; in one scene of it, 5 ms, its one SPI transfer and the second UART are candidates)
        assert!(p.sides.is_empty(), "{:?}", p.sides);
        let mut h = captured_for(lang, W, H, "demo:buses?type=memory&pace=fast", 0.005);
        let list = h.state().s.lists[0].id;
        let pick = |h: &Harness<'static, App>| h.state().s.list_pick(list).expect("buses read");
        let p = pick(&h);
        let cand = p
            .sides
            .iter()
            .find(|x| !x.sure)
            .expect("one scene of the demo has candidates")
            .clone();
        h.get_by_label(cand.label.as_str()).click();
        h.run_steps(3);
        let p = pick(&h);
        assert!(!p.sure && !p.buses.iter().find(|b| b.on).unwrap().sure);
        keep(&mut h, "46-list-pick-candidates", lang);
        let sure = p.sides.iter().find(|x| x.sure).unwrap().clone();
        h.get_by_label(sure.label.as_str()).click();
        h.run_steps(3);
        assert!(pick(&h).sure);

        // a narrow window: the chips that find no room are under "N more", the one chosen stays
        let mut h = captured(lang, 620.0, H, "demo:buses?type=memory&pace=fast");
        let p = pick(&h);
        let last = p.buses.iter().rfind(|b| b.sure).unwrap().clone();
        run(&mut h, last.cmd.clone());
        h.run_steps(3);
        let _ = h.get_by_label(bus_label(&last.chip).as_str());
        keep(&mut h, "47-list-pick-narrow", lang);
        let more = (1..p.buses.len())
            .map(|n| format!("{} ▼", p.more_text(n)))
            .find(|t| h.query_by_label(t.as_str()).is_some())
            .expect("some chips under \"N more\"");
        h.get_by_label(more.as_str()).click();
        h.run_steps(3);
        // every bus is listed there, under a field that narrows them by words
        let _ = h.get_by_label(p.filter_hint.as_str());
        keep(&mut h, "48-list-pick-more", lang);
    }
}

/// Where the clocked buses took their bits: small arrows on the clocks' lanes once each has room, turned off and on
/// by the View tab's switch.
#[test]
fn where_the_bits_were_read_is_marked_on_the_clocks() {
    use wireskein_view::text::tr;
    for lang in [Lang::Ja, Lang::En] {
        let mut h = captured(lang, W, H, "demo:buses?type=memory&pace=fast");
        let view = h.state().s.focus;
        let (i2c, t, spi_t) = {
            let a = h.state().s.analysis().unwrap();
            let of = |p: &str| a.claims.iter().position(|c| c.protocol == p).unwrap();
            let r = |i: usize| a.claims[i].reads.as_ref().expect("its bits").t.clone();
            (of("i2c"), r(of("i2c")), r(of("spi")))
        };
        // the whole recording: no mark has room
        assert!(h.state_mut().s.scene(view, 7.0).unwrap().reads.is_empty());
        // zoomed on I2C's first clocks
        let width = h.state().s.view_by(view).unwrap().vp.width;
        let pitch = (t[8] - t[0]) as f64 / 8.0;
        let vp = wireskein_view::Viewport::new(t[0] as f64 - 3.0 * pitch, 14.0 * pitch / width as f64, width);
        run(&mut h, Command::SetViewport(vp));
        let n = {
            let sc = h.state_mut().s.scene(view, 7.0).unwrap();
            let m = sc.reads.iter().find(|m| m.claim == i2c).expect("I2C's marks");
            assert!(m.rise);
            m.marks.len()
        };
        assert!(n >= 9, "{n}");
        keep(&mut h, "50-read-marks-i2c", lang);
        // on SPI's first clocks
        let pitch = (spi_t[7] - spi_t[0]) as f64 / 7.0;
        let vp = wireskein_view::Viewport::new(spi_t[0] as f64 - 3.0 * pitch, 14.0 * pitch / width as f64, width);
        run(&mut h, Command::SetViewport(vp));
        assert!(!h.state_mut().s.scene(view, 7.0).unwrap().reads.is_empty());
        keep(&mut h, "51-read-marks-spi", lang);
        // the View tab's switch: off, and on again
        run(&mut h, Command::Screen(ScreenCmd::Tab(RibbonTab::View)));
        let switch = |h: &mut Harness<'static, App>, key: &'static str| {
            // (its group is on the band, or folded to a button at this language's width: then as a key asks for it)
            let c = h.state().s.command_for("view.read_marks").unwrap();
            let pressed = h.query_by_label(tr(key, lang)).map(|b| b.click()).is_some();
            if !pressed {
                h.state_mut().s.apply(c).unwrap();
            }
            h.run_steps(3);
        };
        switch(&mut h, "rb.short.view.read_marks");
        assert!(h.state().s.layout.read_marks_off);
        assert!(h.state_mut().s.scene(view, 7.0).unwrap().reads.is_empty());
        keep(&mut h, "52-read-marks-off", lang);
        switch(&mut h, "rb.reads_show");
        assert!(!h.state().s.layout.read_marks_off);
    }
}

/// The ribbon says what to do (docs/design.md §6): at 1366 px no group of any band folds, in Japanese and in
/// English, with nothing open and with a recording; "More" at each band's end holds the rest of the tab.
#[test]
fn no_group_folds_at_1366_and_more_holds_the_rest() {
    for lang in [Lang::Ja, Lang::En] {
        for recorded in [false, true] {
            let mut h = if recorded {
                captured(lang, W, H, "demo:buses?type=memory&pace=fast")
            } else {
                started(lang, W, H)
            };
            for tab in RibbonTab::ALL {
                run(&mut h, Command::Screen(ScreenCmd::Tab(tab)));
                h.run_steps(3);
                let fit = h.state().t.shell.band;
                let band = h.state().s.band(tab);
                assert_eq!(fit.groups, band.groups.len());
                assert_eq!(
                    fit.folded,
                    0,
                    "{tab:?} ({}, recorded: {recorded}): {fit:?}",
                    lang.code()
                );
                assert!(fit.used <= fit.room + 1.0, "{tab:?} ({}): {fit:?}", lang.code());
                // every group by its caption, and "More"
                for g in &band.groups {
                    assert!(
                        h.query_all_by_label_contains(g.caption.as_str()).count() >= 1,
                        "{}",
                        g.caption
                    );
                }
                assert!(h.query_all_by_label(band.more_label.as_str()).count() >= 1, "{tab:?}");
            }
            if !recorded {
                continue;
            }
            // "More" of the View tab opened: the rest of the tab, each by its label
            let band = h.state().s.band(RibbonTab::View);
            h.get_all_by_label(band.more_label.as_str()).last().unwrap().click();
            h.run_steps(4);
            for g in &band.more {
                for it in &g.items {
                    if !it.label.is_empty() && !matches!(it.kind, wireskein_view::ribbon::ItemKind::Field(_)) {
                        assert!(
                            h.query_all_by_label(it.label.as_str()).count() >= 1,
                            "{}: {}",
                            g.id,
                            it.label
                        );
                    }
                }
            }
            keep(&mut h, "50-view-more", lang);
        }
    }
}

/// A results list read as a table or as text: the switch after the layers, the list's own text view in the table's
/// place, and the lists below named for what they are.
#[test]
fn a_results_list_is_read_as_a_table_or_as_text() {
    use wireskein_view::terminal::TermSource;
    use wireskein_view::text::tr;
    for lang in [Lang::Ja, Lang::En] {
        let mut h = captured(lang, W, H, "demo:buses?type=memory&pace=fast");
        let list = h.state().s.lists[0].id;
        let sources: Vec<TermSource> = h.state().s.terminal_sources().into_iter().map(|(x, _)| x).collect();
        let TermSource::Claim(claim) = sources[0] else {
            panic!("a bus with bytes")
        };
        run(&mut h, Command::ListShow { list, claim, layer: 0 });
        let pick = |h: &Harness<'static, App>| h.state().s.list_pick(list).expect("buses read");
        let mode = |p: &wireskein_view::listpick::ListPick, i: usize| {
            format!("{}: {}", tr("mode.title", lang), p.modes[i].label)
        };
        let p = pick(&h);
        assert!(!p.text);
        keep(&mut h, "51-list-table", lang);
        h.get_by_label(mode(&p, 1).as_str()).click();
        h.run_steps(4);
        let p = pick(&h);
        assert!(p.text && p.term.is_some());
        // (the list's text view is not a tab of its own: the lists below are as they were)
        assert!(h.query_all_by_label(tr("bottom.text", lang)).count() == 0);
        keep(&mut h, "52-list-text", lang);
        h.get_by_label(mode(&p, 0).as_str()).click();
        h.run_steps(4);
        assert!(!pick(&h).text);
        // the lists below by their names: what was read, then the two tables of settings
        for key in ["bottom.list", "bottom.channels", "bottom.buses", "bottom.detail"] {
            assert!(h.query_all_by_label_contains(tr(key, lang)).count() >= 1, "{key}");
        }
    }
}

/// An I2C bus's two rows as the app draws them at three zooms (docs/design.md §6): close, its words with S / Sr / P
/// and its bits; further out, a box a transaction; the whole recording, counts. The rows are the core's
/// (`wireskein_view::rows`); here they are drawn and a press on a word chooses it in the results list.
#[test]
fn an_i2c_bus_is_drawn_in_two_rows_at_three_zooms() {
    use wireskein_view::layout::LaneKind;
    for lang in [Lang::Ja, Lang::En] {
        let mut h = captured(lang, W, H, "demo:buses?type=memory&pace=fast");
        let (i2c, tx, words) = {
            let a = h.state().s.analysis().unwrap();
            let i = a.claims.iter().position(|c| c.protocol == "i2c").expect("an I2C bus");
            let at = |n: &str| a.claims[i].layers.iter().position(|l| l.name == n).unwrap();
            (i, at("transactions"), at("words"))
        };
        let item =
            |h: &Harness<'static, App>, k: usize| *h.state().s.analysis().unwrap().claims[i2c].layers[tx].track.item(k);
        // the bus's rows: its one row and its bits
        let rows: Vec<LaneKind> = h
            .state()
            .s
            .lanes()
            .into_iter()
            .map(|l| l.kind)
            .filter(|k| matches!(k, LaneKind::Ann { claim, .. } | LaneKind::Bits { claim } if *claim == i2c))
            .collect();
        assert_eq!(
            rows,
            [LaneKind::Ann { claim: i2c, layer: tx }, LaneKind::Bits { claim: i2c }]
        );
        let (a, b, f) = (item(&h, 0), item(&h, 1), item(&h, 5));
        run(
            &mut h,
            Command::ShowRange {
                t0: a.s as f64 - 40.0,
                t1: b.e as f64 + 40.0,
            },
        );
        keep(&mut h, "30-i2c-close", lang);
        // a press on the first word (on the bus's one row) chooses the word
        let view = h.state().s.focus;
        let vp = h.state().s.view_by(view).unwrap().vp;
        let w0 = *h.state().s.analysis().unwrap().claims[i2c].layers[words].track.item(0);
        let hit = h
            .state()
            .s
            .ann_hit(&rows[0], (w0.s + w0.e) / 2, &vp)
            .expect("a word under the pointer");
        assert_eq!((hit.layer, hit.row), (words, 0));
        run(
            &mut h,
            Command::ShowRange {
                t0: a.s as f64 - 400.0,
                t1: f.e as f64 + 400.0,
            },
        );
        keep(&mut h, "31-i2c-transactions", lang);
        run(&mut h, Command::Fit);
        keep(&mut h, "32-i2c-whole", lang);
    }
}

/// A bus's row is hidden by the eye of its name and comes back by the "+N" of the bus's first row; the bus's
/// details have a tick for each row (docs/design.md §6).
#[test]
fn a_bus_s_row_is_hidden_by_its_eye_and_shown_by_the_count() {
    use wireskein_view::layout::LaneKind;
    let mut h = captured(Lang::En, W, H, "demo:buses?type=memory&pace=fast");
    let uart = {
        let a = h.state().s.analysis().unwrap();
        // (the UART whose rows are the first under the lines: its lanes are in sight)
        let first = h.state().s.lanes().into_iter().find_map(|l| match l.kind {
            LaneKind::Ann { claim, .. } if a.claims[claim].protocol == "uart" => Some(claim),
            _ => None,
        });
        first.expect("a UART")
    };
    let rows = |h: &Harness<'static, App>| -> Vec<(String, usize)> {
        h.state()
            .s
            .lanes()
            .into_iter()
            .filter(|l| matches!(l.kind, LaneKind::Ann { claim, .. } if claim == uart))
            .map(|l| (l.label, l.more))
            .collect()
    };
    assert_eq!(rows(&h).len(), 2);
    // the eye of its bytes pressed: the text alone, "+1" on its name
    h.get_by_label("Hide UART bytes").click();
    h.run_steps(3);
    assert_eq!(rows(&h), [("UART".to_string(), 1)]);
    keep(&mut h, "33-rows-hidden", Lang::En);
    // the bus's details: a tick each, the hidden one unticked
    run(&mut h, Command::Choose(Subject::Bus(uart)));
    let ticks: Vec<bool> = h.state().s.bus_rows(uart).iter().map(|r| r.shown).collect();
    assert_eq!(ticks, [true, false]);
    h.get_by_label("Rows on the waveform");
    keep(&mut h, "34-rows-detail", Lang::En);
    // the count pressed: all back
    h.get_by_label("Rows hidden: 1. Press to show").click();
    h.run_steps(3);
    assert_eq!(rows(&h).len(), 2);
    assert!(rows(&h).iter().all(|r| r.1 == 0));
}
