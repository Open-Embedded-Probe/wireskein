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
    assert!(spi.value.ends_with("transfers"), "{}", spi.value);
    s.apply(Command::SetLang(Lang::Ja)).unwrap();
    let r = Results::of(&s);
    let spi = r.buses.iter().find(|b| b.name == "SPI").unwrap();
    assert!(spi.value.starts_with("転送 "), "{}", spi.value);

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
    for k in [
        QuickKind::Channels,
        QuickKind::Rate,
        QuickKind::Length,
        QuickKind::Trigger,
    ] {
        let q = q(&s, k);
        assert!(!q.enabled && q.value == "—" && q.note.is_some(), "{q:?}");
    }
    assert!(!s.quick_ready());
    cap(&mut s, K::Demo);
    s.step_capture_tasks();
    assert!(s.quick_ready());
    assert_eq!(q(&s, QuickKind::Channels).value, "8/16");
    assert_eq!(q(&s, QuickKind::Rate).value, "20 MS/s");
    assert_eq!(q(&s, QuickKind::Length).value, "100 ms");
    assert_eq!(q(&s, QuickKind::Trigger).value, "none");
    // each choice is a command of the form, and then the one marked
    for k in [
        QuickKind::Channels,
        QuickKind::Rate,
        QuickKind::Length,
        QuickKind::Trigger,
    ] {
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
    assert_eq!(q(&s, QuickKind::Length).value, "2 ms");
}
