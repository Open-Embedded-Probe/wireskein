//! Automated actions (`automation`, gui study §18.120) driven by commands and `Session::automate`, as a frontend
//! calls it each frame: captures of the demo device saved as each ends and started again twice (three files, the
//! rule off after its times), a marker at each failed sweep of the mask and at each failure of a limit (the
//! places from how the waves were made), conditions, the checks of a rule, the rules as a file; a capture's losses,
//! an analysis's end, a pattern's hits, a run's NG, a condition on the measurements.

use std::sync::Arc;
use wireskein_view::automation::{Action, AutoCmd, Event, Rule, save_name, utc_stamp};
use wireskein_view::capture::{CaptureCmd as K, Length};
use wireskein_view::command::Command;
use wireskein_view::document::{Document, Source};
use wireskein_view::limits::Quantity;
use wireskein_view::mask::MaskCmd;
use wireskein_view::persist::PersistCmd;
use wireskein_view::stats::{MeasureCmd, Scope};
use wireskein_view::{Outcome, Session, Tick};

fn rule(on: Event, then: Vec<Action>) -> Rule {
    Rule {
        name: String::new(),
        on,
        at_least: None,
        every: None,
        times: None,
        when: None,
        then,
        enabled: true,
    }
}

fn auto(s: &mut Session, c: AutoCmd) -> Result<Outcome, String> {
    s.apply(Command::Auto(c))
}

fn run_jobs(s: &mut Session) {
    while s.step_jobs(1 << 14) {}
}

fn marker_ticks(s: &Session) -> Vec<Tick> {
    let mut v: Vec<Tick> = s.doc.as_ref().unwrap().markers.iter().map(|m| m.t).collect();
    v.sort();
    v
}

// ---------------------------------------------------------------------------------------------------------------
// a capture's end

#[cfg(feature = "native")]
#[test]
fn captures_saved_as_each_ends_and_started_again_twice() {
    let dir = std::env::temp_dir().join(format!("wsk-view-auto-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut s = Session::new();
    s.set_capture_registry(wireskein_capture::Registry::new().with(Box::new(wireskein_capture::demo::Demo)));
    let cap = |s: &mut Session, c: K| s.apply(Command::Capture(c)).map(|_| ());
    cap(&mut s, K::OpenDevice("demo:?lines=8&pace=fast".into())).unwrap();
    s.step_capture_tasks();
    cap(&mut s, K::SetLength(Length::Samples(5000))).unwrap();
    // saved each time (`{n}`: the rule's acting), started again twice: three captures
    let pattern = dir.join("sub").join("run-{n}.wireskein").to_string_lossy().to_string();
    auto(
        &mut s,
        AutoCmd::Add(Rule {
            name: "save".into(),
            ..rule(Event::CaptureEnd, vec![Action::Save(pattern)])
        }),
    )
    .unwrap();
    auto(
        &mut s,
        AutoCmd::Add(Rule {
            name: "again".into(),
            times: Some(2),
            ..rule(Event::CaptureEnd, vec![Action::Command("capture.repeat".into())])
        }),
    )
    .unwrap();
    // nothing ended yet: nothing done
    assert_eq!(s.automate(1.0), 0);
    cap(&mut s, K::Start).unwrap();
    let mut acted = 0;
    for frame in 0..200 {
        s.step_capture_tasks();
        run_jobs(&mut s);
        acted += s.automate(100.0 + frame as f64);
        if !s.capture.capturing() && !s.capture.busy() && !s.busy() && !s.auto.rules[1].enabled && frame > 3 {
            // one more pass for the last end
            acted += s.automate(400.0);
            break;
        }
    }
    // three ends: saved three times, started again twice, then that rule off
    assert_eq!(acted, 5);
    assert_eq!(s.auto.states[0].fired, 3);
    assert_eq!(s.auto.states[1].fired, 2);
    assert!(!s.auto.rules[1].enabled && s.auto.rules[0].enabled);
    for n in 1..=3 {
        let p = dir.join("sub").join(format!("run-{n}.wireskein"));
        assert_eq!(Document::open_path(&p, 0).unwrap().n_ticks, 5000, "{n}");
    }
    assert!(!dir.join("sub").join("run-4.wireskein").exists());
    let log = &s.auto.states[0].log;
    assert_eq!(log.len(), 3);
    assert!(log.iter().all(|e| e.ok && e.event == Event::CaptureEnd && e.count == 0));
    assert!(log[2].text.contains("run-3.wireskein"), "{}", log[2].text);
    assert_eq!(s.doc.as_ref().unwrap().title, "run-3.wireskein");
    // the last end taken: nothing again
    assert_eq!(s.automate(500.0), 0);

    // the rules put in place from another tab, one more among them: the others' counts and logs are kept
    let mut more = s.auto.rules.clone();
    more.insert(0, rule(Event::MaskFail, vec![Action::Mark]));
    auto(&mut s, AutoCmd::SetRules(more.clone())).unwrap();
    let fired: Vec<u64> = s.auto.states.iter().map(|x| x.fired).collect();
    assert_eq!((fired, s.auto.states[1].log.len()), (vec![0, 3, 2], 3));
    auto(&mut s, AutoCmd::SetRules(more[1..].to_vec())).unwrap();
    assert_eq!(s.auto.states[1].fired, 2);

    // a file there is not written over: the rule's log says why, and the actions after it are not done
    let again = s.command_for("capture.repeat").unwrap();
    auto(&mut s, AutoCmd::Remove(1)).unwrap();
    auto(&mut s, AutoCmd::Remove(0)).unwrap();
    let fixed = dir.join("fixed.wireskein");
    std::fs::write(&fixed, b"kept").unwrap();
    auto(
        &mut s,
        AutoCmd::Add(rule(
            Event::CaptureEnd,
            vec![
                Action::Save(fixed.to_string_lossy().into()),
                Action::Command("capture.repeat".into()),
            ],
        )),
    )
    .unwrap();
    s.apply(again).unwrap();
    for _ in 0..50 {
        s.step_capture_tasks();
        run_jobs(&mut s);
        s.automate(600.0);
        if s.auto.states[0].fired > 0 {
            break;
        }
    }
    let e = &s.auto.states[0].log[0];
    assert!(!e.ok && e.text.contains("fixed.wireskein"), "{e:?}");
    assert_eq!(std::fs::read(&fixed).unwrap(), b"kept");
    assert!(!s.capture.capturing(), "not started again after the save failed");
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------------------------------------------------------
// the mask's and the limits' failures

fn analog(name: &str, values: Vec<f64>) -> wireskein_io::Analog {
    wireskein_io::Analog {
        name: name.into(),
        encoding: "analog-f32".into(),
        rate_hz: (100_000, 1),
        t0_ticks: (0, 1),
        width: 4,
        value_bits: None,
        zero: None,
        scale_nv: None,
        unit: "V".into(),
        values,
        acquisition: Default::default(),
    }
}

/// A square wave of 100 samples a period (a sample 10 ticks) with glitches at the samples `glitches`.
fn square(glitches: &[usize]) -> Document {
    let n = 4096;
    let sq: Vec<f64> = (0..n)
        .map(|k| {
            if glitches.contains(&k) {
                0.5
            } else if k % 100 >= 50 {
                1.0
            } else {
                0.0
            }
        })
        .collect();
    let part = wireskein_io::Part {
        part: 0,
        parts: None,
        ticks: 40_960,
        tick0: Some(0),
        meta: Default::default(),
        lines: vec![wireskein_io::Line {
            name: "g".into(),
            initial: 0,
            // high pulses of 100 ticks, and one of 2 (a glitch) at 5000
            edges: vec![1000, 1100, 5000, 5002, 9000, 9100],
            step: 1,
            phase: 0,
            reduction: None,
            acquisition: Default::default(),
        }],
        events: vec![],
        analog: vec![analog("Q", sq)],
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
    Document::from_capture(cap.clone(), "sq.wireskein", Source::Memory(Arc::new(cap)), 0, &[], &[]).unwrap()
}

fn open(s: &mut Session, d: Document) {
    s.open(d);
    s.apply(Command::Resize { width: 1000.0 }).unwrap();
    s.apply(Command::Fit).unwrap();
    run_jobs(s);
}

fn mask_on(s: &mut Session) {
    s.apply(Command::Persist(PersistCmd::Line(Some("Q".into())))).unwrap();
    s.apply(Command::Persist(PersistCmd::Scope(Scope::Whole))).unwrap();
    s.apply(Command::Persist(PersistCmd::Mask(MaskCmd::On(true)))).unwrap();
}

#[test]
fn a_marker_at_each_failed_sweep_of_the_mask() {
    let mut s = Session::new();
    s.ask_unsaved = false;
    // the rules set before (as the app's kept ones are), then a recording with a glitch at sample 725
    auto(&mut s, AutoCmd::Add(rule(Event::MaskFail, vec![Action::Mark]))).unwrap();
    open(&mut s, square(&[725]));
    mask_on(&mut s);
    let fails: Vec<Tick> = {
        let v = s.persist_view().unwrap();
        v.mask
            .as_ref()
            .unwrap()
            .fails
            .iter()
            .map(|f| f.at.round() as Tick)
            .collect()
    };
    // two sweeps hold the glitch (it is a sweep each side of the rise at 7500): their crossings
    assert_eq!(fails.len(), 2, "{fails:?}");
    assert_eq!(s.automate(10.0), 1);
    assert_eq!(marker_ticks(&s), fails);
    let st = &s.auto.states[0];
    assert_eq!((st.fired, st.last), (1, Some(10.0)));
    assert_eq!(st.log[0].count, 2);
    // seen: not again, nor when the view moves (the most seen on the recording)
    assert_eq!(s.automate(11.0), 0);
    s.apply(Command::Persist(PersistCmd::Scope(Scope::View))).unwrap();
    s.apply(Command::ZoomIn).unwrap();
    assert_eq!(s.automate(12.0), 0);
    s.apply(Command::Persist(PersistCmd::Scope(Scope::Whole))).unwrap();
    assert_eq!(s.automate(13.0), 0);
    assert_eq!(marker_ticks(&s).len(), 2);

    // another recording with two glitches: from 0 again, four sweeps; at least 5 not met, at least 4 met
    auto(
        &mut s,
        AutoCmd::Replace {
            index: 0,
            rule: Rule {
                at_least: Some(5),
                ..rule(Event::MaskFail, vec![Action::Mark])
            },
        },
    )
    .unwrap();
    open(&mut s, square(&[725, 2225]));
    assert_eq!(s.automate(20.0), 0);
    assert!(marker_ticks(&s).is_empty());
    open(&mut s, square(&[725, 2225, 3025]));
    assert_eq!(s.automate(21.0), 1);
    assert_eq!(marker_ticks(&s).len(), 6);
    // off: nothing
    auto(&mut s, AutoCmd::Enable { index: 0, on: false }).unwrap();
    open(&mut s, square(&[725, 2225, 3025]));
    assert_eq!(s.automate(22.0), 0);
}

#[test]
fn a_marker_at_each_failure_of_a_limit_every_second_time() {
    let mut s = Session::new();
    s.ask_unsaved = false;
    open(&mut s, square(&[]));
    s.apply(Command::Measure(MeasureCmd::On(true))).unwrap();
    s.apply(Command::Measure(MeasureCmd::Scope(Scope::Whole))).unwrap();
    // a high pulse at least 10 µs: the glitch at 5000 fails
    s.apply(Command::Measure(MeasureCmd::LimitText {
        line: "g".into(),
        quantity: Quantity::High,
        min: "10us".into(),
        max: "".into(),
    }))
    .unwrap();
    run_jobs(&mut s);
    assert_eq!(s.measures.table.as_ref().unwrap().fails_total, 1);
    // every second time: the first recording's not, the second's marked
    auto(
        &mut s,
        AutoCmd::Add(Rule {
            every: Some(2),
            times: Some(1),
            ..rule(Event::LimitFail, vec![Action::Mark])
        }),
    )
    .unwrap();
    assert_eq!(s.automate(1.0), 0);
    assert_eq!(s.auto.states[0].met, 1);
    open(&mut s, square(&[]));
    run_jobs(&mut s);
    assert_eq!(s.automate(2.0), 1);
    let at = s.measures.table.as_ref().unwrap().fails[0].at;
    assert_eq!(marker_ticks(&s), vec![at]);
    assert!((5000..=5002).contains(&at), "{at}");
    // its times reached: off
    assert!(!s.auto.rules[0].enabled);
}

// ---------------------------------------------------------------------------------------------------------------
// the rules themselves

#[test]
fn rules_checked_kept_as_a_file_and_names_made() {
    let mut s = Session::new();
    for (bad, why) in [
        (rule(Event::CaptureEnd, vec![]), "action"),
        (rule(Event::CaptureEnd, vec![Action::Mark]), "place"),
        (
            rule(Event::MaskFail, vec![Action::Command("no.such".into())]),
            "No such",
        ),
        (
            rule(Event::MaskFail, vec![Action::Command("app.open".into())]),
            "screen",
        ),
        (rule(Event::CaptureEnd, vec![Action::Save(" ".into())]), "name"),
        (
            Rule {
                times: Some(0),
                ..rule(Event::MaskFail, vec![Action::Mark])
            },
            "1",
        ),
    ] {
        let e = auto(&mut s, AutoCmd::Add(bad)).unwrap_err();
        assert!(e.contains(why), "{e}");
    }
    assert!(auto(&mut s, AutoCmd::Remove(0)).is_err());
    let a = Rule {
        name: "a".into(),
        ..rule(
            Event::MaskFail,
            vec![Action::Mark, Action::Command("marker.save".into())],
        )
    };
    let b = Rule {
        name: "b".into(),
        at_least: Some(3),
        ..rule(Event::LimitFail, vec![Action::Mark])
    };
    auto(&mut s, AutoCmd::Add(a.clone())).unwrap();
    auto(&mut s, AutoCmd::Add(b.clone())).unwrap();
    let Ok(Outcome::Text { name, text, .. }) = auto(&mut s, AutoCmd::Export) else {
        panic!("the rules as text")
    };
    assert_eq!(name, "wireskein-rules.json");
    assert!(
        text.contains("\"wireskein_rules\": 1") && text.contains("\"on\": \"mask_fail\""),
        "{text}"
    );
    // read elsewhere: one of the same name replaced, the others kept
    let mut s2 = Session::new();
    let old_b = Rule {
        name: "b".into(),
        ..rule(Event::MaskFail, vec![Action::Mark])
    };
    let c = Rule {
        name: "c".into(),
        ..rule(Event::MaskFail, vec![Action::Mark])
    };
    auto(&mut s2, AutoCmd::SetRules(vec![old_b, c.clone()])).unwrap();
    auto(&mut s2, AutoCmd::Import(text.clone())).unwrap();
    assert_eq!(s2.auto.rules, vec![b, c, a]);
    for bad in ["", "[]", r#"{"rules": []}"#, &text.replace(": 1,", ": 2,")] {
        assert!(auto(&mut s2, AutoCmd::Import(bad.into())).is_err(), "{bad}");
    }
    // the app's kept rules: one that does not check is kept, off
    auto(
        &mut s2,
        AutoCmd::SetRules(vec![rule(Event::CaptureEnd, vec![Action::Mark])]),
    )
    .unwrap();
    assert!(!s2.auto.rules[0].enabled);
    assert!(auto(&mut s2, AutoCmd::Enable { index: 0, on: true }).is_err());
    // a log replays them
    let c = Command::Auto(AutoCmd::Add(rule(Event::LimitFail, vec![Action::Mark])));
    let c2: Command = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
    assert_eq!(c, c2);

    // names: UTC, the acting's number, the recording's name without its extension
    assert_eq!(utc_stamp(0.0), "19700101T000000Z");
    assert_eq!(utc_stamp(1_796_830_200.5), "20261209T153000Z");
    assert_eq!(utc_stamp(951_782_400.0), "20000229T000000Z");
    assert_eq!(
        save_name("out/{date}_{n}_{title}.wireskein", 0.0, 7, "cap 1/2.sr"),
        "out/19700101T000000Z_7_cap 1_2.wireskein"
    );
}

// ---------------------------------------------------------------------------------------------------------------
// the other events: a capture's losses, an analysis's end, a pattern's hits, a run's NG

#[cfg(feature = "native")]
#[test]
fn a_capture_that_lost_data_is_a_loss_before_its_end() {
    let mut s = Session::new();
    s.ask_unsaved = false;
    s.set_capture_registry(wireskein_capture::Registry::new().with(Box::new(wireskein_capture::demo::Demo)));
    let cap = |s: &mut Session, c: K| s.apply(Command::Capture(c)).map(|_| ());
    // the demo device drops its second chunk
    cap(
        &mut s,
        K::OpenDevice("demo:?lines=8&pace=fast&chunk=4096&drop=1".into()),
    )
    .unwrap();
    s.step_capture_tasks();
    cap(&mut s, K::SetLength(Length::Samples(200_000))).unwrap();
    auto(
        &mut s,
        AutoCmd::Add(rule(Event::Loss, vec![Action::Command("marker.add".into())])),
    )
    .unwrap();
    auto(
        &mut s,
        AutoCmd::Add(Rule {
            at_least: Some(1),
            ..rule(Event::CaptureEnd, vec![Action::Command("marker.add".into())])
        }),
    )
    .unwrap();
    cap(&mut s, K::Start).unwrap();
    let mut acted = 0;
    for _ in 0..400 {
        s.step_capture_tasks();
        run_jobs(&mut s);
        acted += s.automate(1.0);
        if acted >= 2 {
            break;
        }
    }
    let lost = s.doc.as_ref().map_or(0, |d| d.losses.len()) as u64;
    assert!(lost > 0, "{:?}", s.capture.run.as_ref().map(|r| &r.state));
    // both acted, each once; their counts the losses
    assert_eq!(acted, 2);
    for st in &s.auto.states {
        assert_eq!((st.fired, st.log[0].count), (1, lost), "{st:?}");
    }
    assert_eq!(s.doc.as_ref().unwrap().markers.len(), 2);
    assert_eq!(s.automate(2.0), 0);

    // a capture with nothing lost: no loss, and the end's "at least 1" not met
    cap(&mut s, K::OpenDevice("demo:?lines=8&pace=fast".into())).unwrap();
    s.step_capture_tasks();
    cap(&mut s, K::SetLength(Length::Samples(5000))).unwrap();
    cap(&mut s, K::Start).unwrap();
    for _ in 0..200 {
        s.step_capture_tasks();
        run_jobs(&mut s);
        s.automate(3.0);
        if !s.capture.capturing() && !s.capture.busy() && !s.busy() && s.doc.as_ref().is_some_and(|d| d.n_ticks == 5000)
        {
            break;
        }
    }
    s.automate(4.0);
    assert_eq!(s.doc.as_ref().unwrap().n_ticks, 5000);
    assert_eq!(s.auto.states[0].fired, 1);
    assert_eq!(s.auto.states[1].fired, 1);
}

#[test]
fn an_analysis_put_in_place_and_not_one_from_before() {
    let mut s = Session::new();
    s.ask_unsaved = false;
    let i2c = |s: &mut Session| {
        let cap = wireskein_view::synth::i2c_capture(20, 3);
        let d = Document::from_capture(cap.clone(), "i2c", Source::Memory(Arc::new(cap)), 0, &[], &[]).unwrap();
        open(s, d);
    };
    // an analysis before any rule: no event once a rule is put in place
    i2c(&mut s);
    assert!(s.analysis().is_some_and(|a| !a.claims.is_empty()));
    assert_eq!(s.automate(1.0), 0);
    auto(
        &mut s,
        AutoCmd::Add(Rule {
            at_least: Some(1),
            ..rule(Event::AnalysisEnd, vec![Action::Command("marker.add".into())])
        }),
    )
    .unwrap();
    assert_eq!(s.automate(2.0), 0);
    // read again: an event, its count the claims
    s.apply(s.command_for("analysis.run").unwrap()).unwrap();
    run_jobs(&mut s);
    assert_eq!(s.automate(3.0), 1);
    let claims = s.analysis().unwrap().claims.len() as u64;
    assert_eq!(s.auto.states[0].log[0].count, claims);
    assert_eq!(s.automate(4.0), 0);
    // another recording's own analysis: an event too
    i2c(&mut s);
    assert_eq!(s.automate(5.0), 1);
    assert_eq!(s.auto.states[0].fired, 2);
}

#[test]
fn a_marker_at_each_hit_of_the_pattern() {
    use wireskein_view::pattern::{Edge, Level, PatternCmd};
    let mut s = Session::new();
    s.ask_unsaved = false;
    open(&mut s, square(&[]));
    auto(&mut s, AutoCmd::Add(rule(Event::PatternHit, vec![Action::Mark]))).unwrap();
    s.apply(Command::Pattern(PatternCmd::Scope(Scope::Whole))).unwrap();
    s.apply(Command::Pattern(PatternCmd::Term {
        line: "g".into(),
        level: Level::X,
        edge: Edge::Rising,
    }))
    .unwrap();
    s.apply(Command::Pattern(PatternCmd::Run)).unwrap();
    assert_eq!(s.automate(1.0), 0, "not ended yet");
    run_jobs(&mut s);
    assert_eq!(s.automate(2.0), 1);
    assert_eq!(marker_ticks(&s), vec![1000, 5000, 9000]);
    assert_eq!(s.auto.states[0].log[0].count, 3);
    // searched again: an event, its places not marked twice
    s.apply(Command::Pattern(PatternCmd::Run)).unwrap();
    run_jobs(&mut s);
    assert_eq!(s.automate(3.0), 1);
    assert_eq!(marker_ticks(&s).len(), 3);
    // a falling edge with the line high: no hits, no event
    s.apply(Command::Pattern(PatternCmd::Term {
        line: "g".into(),
        level: Level::High,
        edge: Edge::Falling,
    }))
    .unwrap();
    s.apply(Command::Pattern(PatternCmd::Run)).unwrap();
    run_jobs(&mut s);
    assert_eq!(s.pattern.found.as_ref().map(|f| f.count), Some(0));
    assert_eq!(s.automate(4.0), 0);
}

#[test]
fn a_run_verified_with_results_ng() {
    let mut s = Session::new();
    auto(
        &mut s,
        AutoCmd::Add(Rule {
            at_least: Some(2),
            ..rule(Event::RunNg, vec![Action::Command("marker.add".into())])
        }),
    )
    .unwrap();
    let report = |ng: usize| {
        let mut results = vec![serde_json::json!({"path": "t/ok", "check": "c", "status": "ok", "reason": ""})];
        for k in 0..ng {
            results.push(serde_json::json!({"path": format!("t/{k}"), "check": "c", "status": "ng", "reason": "x"}));
        }
        serde_json::json!({"results": results, "summary": {}})
    };
    // 1 NG: not at least 2; 3: acted; none: no event
    for (ng, fired) in [(1, 0), (3, 1), (0, 1)] {
        s.apply(Command::OpenRunGiven {
            dir: "r".into(),
            captures: vec![],
        })
        .unwrap();
        s.apply(Command::RunVerified {
            dir: "r".into(),
            report: report(ng),
            sections: serde_json::json!([]),
            error: None,
        })
        .unwrap();
        s.automate(1.0);
        assert_eq!(s.auto.states[0].fired, fired, "{ng}");
    }
    assert_eq!(s.auto.states[0].log[0].count, 3);
}

// ---------------------------------------------------------------------------------------------------------------
// a condition on the measurements

#[test]
fn a_condition_on_the_measurements_table() {
    use wireskein_view::automation::{CmpOp, parse_cond};
    assert_eq!(parse_cond("g.edges >= 2 * 3").unwrap().op, CmpOp::Ge);
    assert_eq!(parse_cond(" \"my <item>\" != 1").unwrap().op, CmpOp::Ne);
    for bad in [
        "g.edges",
        "mean(Q) > 1",
        "span < 1",
        "edges(g) > 1",
        "g.nothing > 1",
        "> 1",
    ] {
        assert!(parse_cond(bad).is_err(), "{bad}");
    }
    let mut s = Session::new();
    s.ask_unsaved = false;
    let e = auto(
        &mut s,
        AutoCmd::Add(Rule {
            when: Some("mean(Q) > 1".into()),
            ..rule(Event::LimitFail, vec![Action::Mark])
        }),
    )
    .unwrap_err();
    assert!(e.contains("condition"), "{e}");
    open(&mut s, square(&[]));
    s.apply(Command::Measure(MeasureCmd::On(true))).unwrap();
    s.apply(Command::Measure(MeasureCmd::Scope(Scope::Whole))).unwrap();
    s.apply(Command::Measure(MeasureCmd::LimitText {
        line: "g".into(),
        quantity: Quantity::High,
        min: "10us".into(),
        max: "".into(),
    }))
    .unwrap();
    run_jobs(&mut s);
    // g has 6 edges: "more than 6" not met, "half of them 3" met
    assert_eq!(s.table_value("g", Some(Quantity::Edges)), Some(6.0));
    auto(
        &mut s,
        AutoCmd::Add(Rule {
            when: Some("g.edges > 6".into()),
            ..rule(Event::LimitFail, vec![Action::Mark])
        }),
    )
    .unwrap();
    auto(
        &mut s,
        AutoCmd::Add(Rule {
            when: Some("g.edges / 2 == 3".into()),
            ..rule(Event::LimitFail, vec![Action::Command("marker.add".into())])
        }),
    )
    .unwrap();
    assert!(s.rule_texts(&s.auto.rules[0]).when.contains("g.edges > 6"));
    assert_eq!(s.automate(1.0), 1);
    assert_eq!(s.auto.states[0].fired, 0);
    assert_eq!(s.auto.states[1].fired, 1);
    // not counted for `every` when not met
    assert_eq!(s.auto.states[0].met, 0);
}

// ---------------------------------------------------------------------------------------------------------------
// a notice, a program

/// A session with a limit that fails once on `square`: a recording opened again is the event again.
fn limit_session() -> Session {
    let mut s = Session::new();
    s.ask_unsaved = false;
    open(&mut s, square(&[]));
    s.apply(Command::Measure(MeasureCmd::On(true))).unwrap();
    s.apply(Command::Measure(MeasureCmd::Scope(Scope::Whole))).unwrap();
    s.apply(Command::Measure(MeasureCmd::LimitText {
        line: "g".into(),
        quantity: Quantity::High,
        min: "10us".into(),
        max: "".into(),
    }))
    .unwrap();
    run_jobs(&mut s);
    s
}

#[test]
fn a_notice_in_its_own_words() {
    let mut s = limit_session();
    auto(
        &mut s,
        AutoCmd::Add(rule(
            Event::LimitFail,
            vec![Action::Notify("{event}: {count} on {title} ({n})".into())],
        )),
    )
    .unwrap();
    assert_eq!(s.automate(1.0), 1);
    assert_eq!(
        s.take_delivery(),
        Some(wireskein_view::session::Delivery::Note(
            "limit_fail: 1 on sq.wireskein (1)".into()
        ))
    );
    assert!(s.rule_texts(&s.auto.rules[0]).then.contains("{event}"));
}

#[test]
fn a_sound_handed_to_the_frontend_and_kept_in_a_rules_file() {
    let mut s = limit_session();
    auto(
        &mut s,
        AutoCmd::Add(rule(Event::LimitFail, vec![Action::Notify("x".into()), Action::Sound])),
    )
    .unwrap();
    assert_eq!(s.automate(1.0), 1);
    use wireskein_view::session::Delivery;
    assert_eq!(s.take_delivery(), Some(Delivery::Note("x".into())));
    assert_eq!(s.take_delivery(), Some(Delivery::Sound));
    let log = &s.auto.states[0].log;
    assert!(
        log.back().is_some_and(|e| e.ok && e.text.contains("Play a sound")),
        "{log:?}"
    );
    // in a rules file: "sound", read back
    let text = match auto(&mut s, AutoCmd::Export).unwrap() {
        Outcome::Text { text, .. } => text,
        o => panic!("{o:?}"),
    };
    assert!(text.contains("\"sound\""), "{text}");
    auto(&mut s, AutoCmd::Remove(0)).unwrap();
    auto(&mut s, AutoCmd::Import(text)).unwrap();
    assert_eq!(s.auto.rules[0].then, vec![Action::Notify("x".into()), Action::Sound]);
}

#[cfg(all(feature = "native", unix))]
#[test]
fn a_program_run_with_its_arguments_as_given_and_stopped_past_its_time() {
    let dir = std::env::temp_dir().join(format!("wsk-view-auto-run-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let run = |program: &str, args: &[&str], timeout: f64| Action::Run {
        program: program.into(),
        args: args.iter().map(|a| a.to_string()).collect(),
        timeout,
    };
    let mut s = limit_session();
    // not where programs may run (a browser, the API's own sessions)
    let e = auto(
        &mut s,
        AutoCmd::Add(rule(Event::LimitFail, vec![run("true", &[], 5.0)])),
    )
    .unwrap_err();
    assert!(e.contains("desktop"), "{e}");
    s.auto.programs = true;
    for bad in [run(" ", &[], 5.0), run("true", &[], 0.0), run("true", &[], 4000.0)] {
        assert!(auto(&mut s, AutoCmd::Add(rule(Event::LimitFail, vec![bad]))).is_err());
    }
    // an argument with a shell's characters is one argument, as given: no shell reads it
    let odd = dir.join("a b; touch x $(n)-{n}-{count}");
    auto(
        &mut s,
        AutoCmd::Add(rule(
            Event::LimitFail,
            vec![run("touch", &[odd.to_str().unwrap()], 5.0)],
        )),
    )
    .unwrap();
    auto(
        &mut s,
        AutoCmd::Add(rule(Event::LimitFail, vec![run("false", &[], 5.0)])),
    )
    .unwrap();
    auto(
        &mut s,
        AutoCmd::Add(rule(Event::LimitFail, vec![run("sleep", &["5"], 0.3)])),
    )
    .unwrap();
    auto(
        &mut s,
        AutoCmd::Add(rule(Event::LimitFail, vec![run("no-such-program-wsk", &[], 5.0)])),
    )
    .unwrap();
    assert_eq!(s.automate(1.0), 4);
    // the program that could not start: said at once
    assert!(!s.auto.states[3].log[0].ok && s.auto.states[3].log[0].text.contains("no-such-program-wsk"));
    let t0 = std::time::Instant::now();
    while s.auto.programs_running() > 0 && t0.elapsed().as_secs() < 10 {
        std::thread::sleep(std::time::Duration::from_millis(20));
        s.automate(2.0);
    }
    assert!(t0.elapsed().as_secs() < 3, "stopped past its time, not waited for");
    let last = |s: &Session, i: usize| s.auto.states[i].log.back().cloned().unwrap();
    let ok = last(&s, 0);
    assert!(ok.ok && ok.text.contains("ended, 0"), "{ok:?}");
    assert!(dir.join("a b; touch x $(n)-1-1").exists());
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "nothing else made");
    let f = last(&s, 1);
    assert!(!f.ok && f.text.contains("false: ended, 1"), "{f:?}");
    let t = last(&s, 2);
    assert!(!t.ok && t.text.contains("stopped after"), "{t:?}");

    // the API cannot put one in place or turn one on; it can still add other rules
    let post = |s: &mut Session, c: &Command| {
        let body = serde_json::to_vec(c).unwrap();
        wireskein_view::remote::handle(
            s,
            &wireskein_view::remote::Request {
                method: "POST",
                path: "/api/command",
                query: "",
                body: &body,
            },
        )
        .status
    };
    let n = s.auto.rules.len();
    let c = Command::Auto(AutoCmd::Add(rule(Event::LimitFail, vec![run("true", &[], 5.0)])));
    assert_eq!(post(&mut s, &c), 403);
    auto(&mut s, AutoCmd::Enable { index: 0, on: false }).unwrap();
    assert_eq!(
        post(&mut s, &Command::Auto(AutoCmd::Enable { index: 0, on: true })),
        403
    );
    assert!(!s.auto.rules[0].enabled);
    assert_eq!(
        post(&mut s, &Command::Auto(AutoCmd::Enable { index: 0, on: false })),
        200
    );
    let c = Command::Auto(AutoCmd::Add(rule(Event::LimitFail, vec![Action::Mark])));
    assert_eq!(post(&mut s, &c), 200);
    assert_eq!(s.auto.rules.len(), n + 1);

    // imported: off, its log says why; turned on in the app's panel
    let text = wireskein_view::automation::rules_text(&[Rule {
        name: "prog".into(),
        ..rule(Event::LimitFail, vec![run("true", &[], 5.0)])
    }]);
    auto(&mut s, AutoCmd::Import(text)).unwrap();
    let i = s.auto.rules.len() - 1;
    assert!(!s.auto.rules[i].enabled);
    assert!(s.auto.states[i].log[0].text.contains("Imported off"));
    auto(&mut s, AutoCmd::Enable { index: i, on: true }).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}
