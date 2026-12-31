//! What the screen's frame says, from the core so that every frontend says the same: the results top to bottom
//! (`results`), the one thing chosen and its details (`detail`), the capture settings on the bar (`quick`). On the
//! demo's scene (wireskein_capture::demo_buses), driven by commands.

use wireskein_view::capture::{CaptureCmd as K, Length};
use wireskein_view::command::Command;
use wireskein_view::detail::Subject;
use wireskein_view::plan::Conditions;
use wireskein_view::quick::QuickKind;
use wireskein_view::results::Results;
use wireskein_view::summary::{Level, Target};
use wireskein_view::{Lang, Session};

fn session() -> Session {
    let mut s = Session::new();
    s.ask_unsaved = false;
    s.set_capture_registry(wireskein_capture::Registry::new().with(Box::new(wireskein_capture::demo_now::DemoNow)));
    s.apply(Command::Resize { width: 1000.0 }).unwrap();
    s
}

fn cap(s: &mut Session, c: K) {
    s.apply(Command::Capture(c)).unwrap();
}

fn captured(before: impl Fn(&mut Session)) -> Session {
    let mut s = session();
    cap(&mut s, K::Demo);
    s.step_capture_tasks();
    cap(&mut s, K::SetLength(Length::Seconds(0.1)));
    s.step_capture_tasks();
    before(&mut s);
    cap(&mut s, K::Start);
    assert!(s.step_capture_tasks());
    s
}

fn read(s: &mut Session) {
    while s.step_jobs(1 << 12) {}
}

#[test]
fn the_results_say_how_it_went_and_the_verdict_only_where_there_is_one() {
    let r = Results::of(&session());
    assert_eq!(r.level, Level::Dim);
    assert!(!r.offer_conditions && r.buses.is_empty());

    let mut s = captured(|_| {});
    assert!(Results::of(&s).no_buses.is_some(), "being analyzed, said once");
    assert!(Results::of(&s).quality.is_empty());
    read(&mut s);
    let r = Results::of(&s);
    assert_eq!(r.buses.len(), 4, "{:?}", r.buses);
    assert!(r.verdict.is_empty() && r.offer_conditions && r.no_buses.is_none());
    assert!(matches!(r.level, Level::Ok | Level::Warn), "{}", r.headline);
    let spi = r.buses.iter().find(|b| b.name == "SPI").unwrap();
    assert!(
        spi.lines.starts_with("D3 ") && spi.lines.ends_with("50 kHz"),
        "{}",
        spi.lines
    );
    assert_eq!(spi.value, "SPI NOR flash ×20");
    s.apply(Command::SetLang(Lang::Ja)).unwrap();
    let r = Results::of(&s);
    let spi = r.buses.iter().find(|b| b.name == "SPI").unwrap();
    assert_eq!(spi.value, "SPI NOR flash ×20");
    let i2c = r.buses.iter().find(|b| b.name == "I2C").unwrap();
    assert!(i2c.value.starts_with("トランザクション "), "{}", i2c.value);

    // too slow a rate: that first
    let mut s = captured(|s| cap(s, K::SetRate(100_000)));
    read(&mut s);
    let r = Results::of(&s);
    assert!(r.level != Level::Ok, "{}", r.headline);

    // judged: the verdict's rows, no way to set conditions
    let mut s = captured(|s| {
        for key in Conditions::KEYS {
            cap(
                s,
                K::SetCondition {
                    key: key.into(),
                    on: true,
                },
            );
        }
    });
    read(&mut s);
    let r = Results::of(&s);
    assert!(!r.verdict.is_empty() && !r.offer_conditions, "{r:?}");
}

/// "Try the demo" then Capture, as a first user does it (nothing else set): every bus of the demo is read for
/// sure and the line of results has nothing to look at.
#[test]
fn the_demo_as_it_is_first_tried_reads_every_bus_for_sure() {
    for lang in [Lang::En, Lang::Ja] {
        let mut s = session();
        s.apply(Command::SetLang(lang)).unwrap();
        cap(&mut s, K::Demo);
        s.step_capture_tasks();
        cap(&mut s, K::Start);
        assert!(s.step_capture_tasks());
        read(&mut s);
        let l = s.result_line();
        assert_eq!(l.level, Level::Ok, "{}", l.headline);
        assert!(l.problems.is_empty(), "{:?}", l.problems);
        assert_eq!(l.buses.len(), 4, "{:?}", l.buses);
        for b in &l.buses {
            assert_eq!((b.level, &b.warn), (Level::Ok, &None), "{b:?}");
            assert_eq!(b.tip, b.lines, "nothing to explain");
        }
        let want = if lang == Lang::En {
            "4 buses read"
        } else {
            "4 個のバスを読めました"
        };
        assert_eq!(l.headline, want);
    }
}

/// From the press of Capture to the results, the screen always says what runs (docs/design.md §6): the line of
/// results is the capture's from the command on (before any of its work), the waveform's middle says so while no
/// sample is there, the Capture button is "Stop"; once the recording is there the line says it is being read, with
/// its moving mark, until the buses are found.
#[test]
fn from_the_press_to_the_results_the_screen_says_what_runs() {
    use wireskein_view::ribbon::Field;
    let go = |s: &Session| {
        let m = s.field_models(s.screen.tab).into_iter().find(|m| m.field == Field::Go);
        m.and_then(|m| m.actions.first().map(|a| a.label.clone()))
            .unwrap_or_default()
    };
    let mut s = session();
    cap(&mut s, K::Demo);
    s.step_capture_tasks();
    assert!(s.result_line().live.is_none() && s.wave_note().is_none() && !s.result_line().working);
    assert_eq!(go(&s), "● Capture");

    // the command alone, none of its work done: it is said already
    cap(&mut s, K::Start);
    assert!(s.capture.capturing());
    let l = s.result_line();
    assert_eq!(l.live.as_ref().map(|x| x.state.as_str()), Some("Waiting"), "{l:?}");
    assert_eq!(go(&s), "■ Stop");
    let note = s.wave_note().expect("no sample yet: said in the waveform's middle");
    assert!(note.starts_with("Capturing from ") && note.contains("demo"), "{note}");
    assert!(
        s.doc.as_ref().is_some_and(|d| d.total_edges == 0),
        "its growing recording, empty"
    );

    // taken to be run (a frontend without threads shows this state, then runs it): "Capturing"
    let mut task = s
        .step_device_tasks(|_, _| false)
        .expect("the capture, taken and not run");
    let live = s.result_line().live.expect("capturing");
    assert_eq!(live.state, "Capturing");
    assert!(live.rate.ends_with("S/s") && live.elapsed.ends_with(" s"), "{live:?}");
    assert!(s.wave_note().is_some() && s.capture.capturing());
    assert!(s.step_device_tasks(|_, _| false).is_none(), "one capture at a time");

    // run and given back: the recording is there, and it is being read
    task.run();
    assert!(s.finish_capture_task(task));
    let l = s.result_line();
    assert!(l.live.is_none() && s.wave_note().is_none() && !s.capture.capturing());
    assert!(l.working && l.headline == "Analyzing…", "{l:?}");
    assert_eq!(go(&s), "● Capture");
    assert!(s.doc.as_ref().is_some_and(|d| d.total_edges > 0));

    // read: the results, nothing moving
    read(&mut s);
    let l = s.result_line();
    assert!(!l.working && l.headline == "4 buses read", "{l:?}");

    // in Japanese; a trigger waited for says that
    s.apply(Command::SetLang(Lang::Ja)).unwrap();
    cap(&mut s, K::Start);
    assert!(s.wave_note().unwrap().contains("取り込み中"));
    assert_eq!(s.result_line().live.unwrap().state, "待機中");
    let t = s.step_device_tasks(|_, _| false).unwrap();
    assert_eq!(s.result_line().live.unwrap().state, "取り込み中");
    drop(t);
}

#[test]
fn one_thing_is_chosen_by_the_command_done_last() {
    let mut s = captured(|_| {});
    read(&mut s);
    let done = |s: &mut Session, c: Command| {
        s.apply(c).unwrap();
        s.subject()
    };
    assert_eq!(s.subject(), Subject::Recording);
    assert_eq!(s.detail().unwrap().title, s.doc.as_ref().unwrap().title);
    // a bus of the results: it, though its first item is chosen too
    let i2c = s
        .analysis()
        .unwrap()
        .claims
        .iter()
        .position(|c| c.protocol == "i2c")
        .unwrap();
    assert_eq!(
        done(&mut s, Command::ShowSummaryTarget(Target::Bus { claim: i2c })),
        Subject::Bus(i2c)
    );
    let d = s.detail().unwrap();
    assert_eq!((d.kind.as_str(), d.title.as_str()), ("Bus", "I2C"));
    assert!(
        d.rows.iter().any(|r| r.label == "SCL" && r.value == "D1"),
        "{:?}",
        d.rows
    );
    // an item of a list
    let item = wireskein_view::search::ItemRef {
        claim: i2c,
        layer: 0,
        row: 1,
    };
    assert_eq!(
        done(&mut s, Command::SelectItem { item, from: None }),
        Subject::Item(item)
    );
    assert!(s.detail().unwrap().kind.starts_with("I2C "));
    // a channel, by its key: what it is used as, what its pulse is
    let ch = Subject::Channel("D3".into());
    assert_eq!(done(&mut s, Command::Choose(ch.clone())), ch);
    let d = s.detail().unwrap();
    assert!(d.rows.iter().any(|r| r.value.starts_with("SPI CLK")), "{:?}", d.rows);
    // a range, a marker; what does not choose leaves it
    assert_eq!(done(&mut s, Command::SelectRange { t0: 5, t1: 500 }), Subject::Range);
    let m = done(&mut s, Command::AddMarker { t: Some(9), name: None });
    assert!(matches!(m, Subject::Marker(_)));
    assert_eq!(done(&mut s, Command::ZoomIn), m);
    let Subject::Marker(id) = m else { unreachable!() };
    assert_eq!(
        done(&mut s, Command::SetMarkerNote { id, note: "x".into() }),
        Subject::Marker(id)
    );
    // gone with what it was
    assert_eq!(done(&mut s, Command::RemoveMarker(id)), Subject::Recording);
    done(&mut s, Command::SelectRange { t0: 5, t1: 500 });
    assert_eq!(done(&mut s, Command::ClearRange), Subject::Recording);
    // every one in words, in both languages
    for lang in [Lang::En, Lang::Ja] {
        s.apply(Command::SetLang(lang)).unwrap();
        for c in 0..s.analysis().unwrap().claims.len() {
            s.apply(Command::Choose(Subject::Bus(c))).unwrap();
            let d = s.detail().unwrap();
            assert!(d.state.is_some() && !d.rows.is_empty());
            assert!(d.rows.iter().all(|r| !r.label.starts_with("layer.")), "{:?}", d.rows);
        }
    }
}

/// The device of the form is one row of the list whatever its state: not open yet, in use, or one that could not be
/// opened; the bar's list has the same one set.
#[test]
fn the_device_of_the_form_is_marked_with_its_state() {
    let mut s = session();
    cap(&mut s, K::Refresh);
    s.step_capture_tasks();
    let set = |s: &Session| -> Vec<(String, String)> {
        let rows = wireskein_view::start::device_rows(s);
        let on: Vec<bool> = rows.iter().map(|d| d.chosen).collect();
        let bar: Vec<bool> = s.quick()[0].choices.iter().map(|c| c.on).collect();
        assert_eq!(on, bar);
        rows.iter()
            .filter(|d| d.chosen)
            .map(|d| (d.source.clone(), d.said(s.lang)))
            .collect()
    };
    assert_eq!(set(&s), []);
    cap(&mut s, K::OpenDevice("demo:buses".into()));
    let got = set(&s);
    assert!(got.len() == 1 && got[0].1.starts_with("not open"), "{got:?}");
    s.step_capture_tasks();
    let got = set(&s);
    assert!(got.len() == 1 && got[0].1.starts_with("in use · 16 "), "{got:?}");
    assert_eq!(s.quick()[0].value, "demo:buses");
}

#[test]
fn the_bar_s_settings_are_the_form_s() {
    let mut s = session();
    let q = |s: &Session, k: QuickKind| s.quick().into_iter().find(|q| q.kind == k).unwrap();
    // nothing open: only the device, the rest said why
    assert!(q(&s, QuickKind::Device).enabled);
    for k in [QuickKind::Channels, QuickKind::How, QuickKind::Trigger] {
        let q = q(&s, k);
        assert!(!q.enabled && q.value == "—" && q.note.is_some(), "{q:?}");
    }
    assert!(!s.quick_ready());
    cap(&mut s, K::Demo);
    s.step_capture_tasks();
    assert!(s.quick_ready());
    assert_eq!(q(&s, QuickKind::Channels).value, "8/16");
    assert_eq!(
        q(&s, QuickKind::How).value,
        "automatic · 100 MS/s · 83.9 ms (memory full)"
    );
    assert_eq!(q(&s, QuickKind::Trigger).value, "none");
    // each choice is a command of the form, and then the one marked
    for k in [QuickKind::Channels, QuickKind::How, QuickKind::Trigger] {
        for i in 0..q(&s, k).choices.len() {
            let c = q(&s, k).choices[i].clone();
            if matches!(c.cmd, K::AllLines(false)) {
                continue;
            }
            cap(&mut s, c.cmd);
            let now = q(&s, k);
            assert!(
                now.choices.iter().any(|x| x.on && x.label == c.label),
                "{k:?} {}",
                c.label
            );
        }
    }
    // a length of samples said as a time
    cap(&mut s, K::SetRate(1_000_000));
    cap(&mut s, K::SetLength(Length::Samples(2000)));
    assert_eq!(q(&s, QuickKind::How).value, "by hand · 1 MS/s · 2 ms");
}

/// The new screen's parts on the demo's scene, as a frontend takes them: the ribbon's bands, the tab what is chosen
/// marks, the line of results, the channels' table changed for several rows at once, the buses' table; and the
/// screen's state changed by commands as they are sent as JSON.
#[test]
fn the_ribbon_the_tables_and_the_line_of_results_follow_what_is_read() {
    use wireskein_view::bustable::BusFrom;
    use wireskein_view::capture::TrigMark;
    use wireskein_view::chantable::ChanEdit;
    use wireskein_view::ribbon::{Bottom, ItemKind, RibbonTab, ScreenCmd};

    // nothing open: every band is there, the line says so, the tables say why they are empty
    let s = session();
    let bands = s.ribbon();
    assert_eq!(bands.iter().map(|b| b.tab).collect::<Vec<_>>(), RibbonTab::ALL.to_vec());
    assert!(bands.iter().all(|b| !b.groups.is_empty()));
    let line = s.result_line();
    assert!(line.facts.is_empty() && line.buses.is_empty() && line.live.is_none());
    assert!(!line.headline.is_empty());
    assert!(s.chan_table().rows.is_empty() && !s.chan_table().note.is_empty());
    assert!(s.bus_table().rows.is_empty() && s.bus_table().note.is_some());

    // read: the buses as chips of the line and as rows of their table, the recording's facts
    let mut s = captured(|_| {});
    read(&mut s);
    let line = s.result_line();
    assert_eq!(line.buses.len(), 4);
    assert!(
        line.facts.starts_with("100 ms · ") && line.facts.contains("8 channels"),
        "{}",
        line.facts
    );
    let buses = s.bus_table();
    assert_eq!(buses.rows.len(), 4);
    assert!(
        buses
            .rows
            .iter()
            .all(|r| matches!(r.from, BusFrom::Claim(_)) && !r.roles.is_empty())
    );
    let table = s.chan_table();
    assert!(!table.before_capture);
    assert_eq!(table.rows.len(), 8);
    assert_eq!(table.rows[1].role, "I2C SCL");
    assert!(table.rows.iter().all(|r| r.look && r.shown && !r.picked));

    // a channel chosen: the tab shown stays, and its settings are its card's once that is opened
    s.apply(Command::Choose(Subject::Channel("D1".into()))).unwrap();
    assert_eq!(s.screen.tab, RibbonTab::Capture);
    assert_eq!(s.chan_targets(), ["D1"]);
    assert!(s.chan_card().is_none());
    s.apply(Command::Screen(ScreenCmd::Card(true))).unwrap();
    let card = s.chan_card().unwrap();
    assert_eq!(card.title, "D1");
    assert!(
        card.rows
            .iter()
            .flat_map(|g| &g.items)
            .any(|i| matches!(i.kind, ItemKind::Field(_)))
    );
    // no tab of the ribbon is a channel's
    assert_eq!(s.ribbon().len(), 4);

    // several ticked: one change goes to them all, and is undone as one
    s.apply(Command::PickChannels {
        keys: vec!["D3".into(), "D4".into(), "D5".into()],
    })
    .unwrap();
    assert!(s.chan_card().unwrap().title.contains('3'));
    let bulk = s.chan_bulk().unwrap();
    assert_eq!((bulk.n, bulk.shown, bulk.height.is_some()), (3, Some(true), true));
    assert!(bulk.role.is_none(), "the roles differ: nothing said for them all");
    s.apply(Command::EditChannels {
        keys: vec![],
        edit: ChanEdit::Height(40.0),
    })
    .unwrap();
    s.apply(Command::EditChannels {
        keys: vec![],
        edit: ChanEdit::Shown(false),
    })
    .unwrap();
    let rows = s.chan_table().rows;
    let of = |k: &str| rows.iter().find(|r| r.key == k).unwrap();
    assert!(["D3", "D4", "D5"].iter().all(|k| of(k).height == 40.0 && !of(k).shown));
    assert!(of("D2").shown && of("D2").height != 40.0);
    s.apply(Command::Undo).unwrap();
    assert!(s.chan_table().rows.iter().all(|r| r.shown));
    // the trigger is the device's one: a mark on a line takes it from the other
    for (line, mark) in [("D3", TrigMark::Rise), ("D5", TrigMark::Fall)] {
        s.apply(Command::EditChannels {
            keys: vec![line.into()],
            edit: ChanEdit::Trigger(mark),
        })
        .unwrap();
    }
    let rows = s.chan_table().rows;
    let marks: Vec<_> = rows
        .iter()
        .filter(|r| r.trigger != TrigMark::None)
        .map(|r| (r.key.as_str(), r.trigger))
        .collect();
    assert_eq!(marks, [("D5", TrigMark::Fall)]);
    assert_eq!(s.capture.trigger_mark("D5"), TrigMark::Fall);

    // the screen's state by commands, as JSON carries them (the web's and the automation API's way)
    for (c, want) in [
        (ScreenCmd::Tab(RibbonTab::Analysis), "analysis"),
        (ScreenCmd::Fold(true), "analysis"),
        (ScreenCmd::Bottom(Bottom::Channels), "analysis"),
        (ScreenCmd::BottomOpen(false), "analysis"),
    ] {
        let json = serde_json::to_string(&Command::Screen(c)).unwrap();
        let back: Command = serde_json::from_str(&json).unwrap();
        s.apply(back).unwrap();
        assert_eq!(s.screen.tab.id(), want, "{json}");
    }
    assert!(s.screen.folded && !s.screen.bottom_open && s.screen.bottom == Bottom::Channels);
    // a list asked for comes with the lists unfolded
    s.apply(Command::Screen(ScreenCmd::Bottom(Bottom::Buses))).unwrap();
    assert!(s.screen.bottom_open);
}

/// With no recording open the lists below are folded (the start screen's steps have the height) until a press asks
/// for them, and that press says nothing about how they are left for a recording.
#[test]
fn the_lists_are_folded_while_nothing_is_open() {
    use wireskein_view::ribbon::{Bottom, ScreenCmd};
    let mut s = Session::new();
    assert!(!s.lists_open() && s.screen.bottom_open);
    s.apply(Command::Screen(ScreenCmd::ListsOpen(true))).unwrap();
    assert!(s.lists_open());
    s.apply(Command::Screen(ScreenCmd::ListsOpen(false))).unwrap();
    assert!(!s.lists_open() && s.screen.bottom_open);
    // a list asked for by its tab comes unfolded
    s.apply(Command::Screen(ScreenCmd::Bottom(Bottom::Channels))).unwrap();
    assert!(s.lists_open());
}
