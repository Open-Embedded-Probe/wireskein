//! The analog trigger searched in the recording (`Pattern::analog`, `PatternCmd::Analog` / `AnalogText` / `Mark`):
//! an analog line crossing a level, rising, falling or either, with a hysteresis and a holdoff, where the logic
//! lines' levels asked hold. All through `apply`, on a made-up recording at 1 MHz: a square wave of 1 V at 1 kHz, a
//! sample every 10 ticks (rising at tick 500, 1500, ...; falling at 1000, 2000, ...), with a runt to 0.5 V at sample
//! 725 (tick 7250) in the low half of one period; and a logic line `en` high from tick 10,000 to 20,000. The truth
//! is worked out from how the wave was made, not from the search.

use std::sync::Arc;
use wireskein_view::analog::AnalogLine;
use wireskein_view::command::Command;
use wireskein_view::document::{Document, Source};
use wireskein_view::pattern::{AnalogCond, Edge, Level, PatternCmd};
use wireskein_view::stats::Scope;
use wireskein_view::{Session, Tick};

const TICKS: Tick = 40_960;
const RUNT: usize = 725;

fn open() -> Session {
    let en = wireskein_io::Line {
        name: "en".into(),
        initial: 0,
        edges: vec![10_000, 20_000],
        step: 1,
        phase: 0,
        reduction: None,
        acquisition: Default::default(),
    };
    let part = wireskein_io::Part {
        part: 0,
        parts: None,
        ticks: TICKS,
        tick0: Some(0),
        meta: Default::default(),
        lines: vec![en],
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
    let mut d = Document::from_capture(cap.clone(), "test", Source::Memory(Arc::new(cap)), 0, &[], &[]).unwrap();
    let sq: Vec<f32> = (0..(TICKS / 10) as usize)
        .map(|k| {
            if k == RUNT {
                0.5
            } else if k % 100 >= 50 {
                1.0
            } else {
                0.0
            }
        })
        .collect();
    d.analog.push(AnalogLine::new("Q", "V", 0.0, 10.0, sq));
    let mut s = Session::new();
    s.open(d);
    s.apply(Command::Resize { width: 1000.0 }).unwrap();
    s.apply(Command::Fit).unwrap();
    s.apply(Command::Pattern(PatternCmd::Scope(Scope::Whole))).unwrap();
    s
}

fn hits(s: &mut Session) -> Vec<Tick> {
    s.apply(Command::Pattern(PatternCmd::Run)).unwrap();
    while s.step_jobs(1 << 12) {}
    s.pattern.found.as_ref().unwrap().hits.iter().map(|h| h.at).collect()
}

fn analog(s: &mut Session, edge: Edge, level: &str, hysteresis: &str, holdoff: &str) {
    s.apply(Command::Pattern(PatternCmd::AnalogText {
        stage: None,
        line: Some("Q".into()),
        edge,
        level: level.into(),
        hysteresis: hysteresis.into(),
        holdoff: holdoff.into(),
    }))
    .unwrap();
}

/// The rising edges of the square wave (ticks), the falling ones.
fn rises() -> Vec<Tick> {
    (0..=TICKS / 1000)
        .map(|i| i * 1000 + 500)
        .filter(|&t| t < TICKS)
        .collect()
}
fn falls() -> Vec<Tick> {
    (1..TICKS / 1000 + 1).map(|i| i * 1000).filter(|&t| t < TICKS).collect()
}

#[test]
fn the_square_wave_s_edges_and_the_runt_by_its_level() {
    let mut s = open();
    // the middle (0.5 V), a tenth of the swing: the runt only touches it, not a crossing
    analog(&mut s, Edge::Rising, "", "", "");
    assert_eq!(hits(&mut s), rises());
    analog(&mut s, Edge::Falling, "", "", "");
    assert_eq!(hits(&mut s), falls());
    // either: both, in order
    analog(&mut s, Edge::Any, "", "", "");
    let mut both = rises();
    both.extend(falls());
    both.sort();
    assert_eq!(hits(&mut s), both);
    // a level of 250 mV with a hysteresis of 50 mV: the runt rises through it too, at its sample
    analog(&mut s, Edge::Rising, "250 mV", "0.05", "");
    let mut want = rises();
    want.push(RUNT as Tick * 10);
    want.sort();
    assert_eq!(hits(&mut s), want);
    // as the fields show it back
    let texts = s.pattern.pattern.analog_texts(s.doc.as_ref()).unwrap();
    assert_eq!(texts, ["250 mV".to_string(), "50 mV".to_string(), String::new()]);
    // a holdoff of 400 µs: the runt (250 µs before a rising edge) takes it, that edge left
    analog(&mut s, Edge::Rising, "250 mV", "50 mV", "400 us");
    let mut want = rises();
    want.retain(|&t| t != 7500);
    want.push(7250);
    want.sort();
    assert_eq!(hits(&mut s), want);
    // a level outside the swing: none
    analog(&mut s, Edge::Rising, "2", "", "");
    assert!(hits(&mut s).is_empty());
}

#[test]
fn the_logic_lines_levels_qualify_it_and_stages_chain_it() {
    let mut s = open();
    analog(&mut s, Edge::Rising, "", "", "");
    s.apply(Command::Pattern(PatternCmd::Term {
        line: "en".into(),
        level: Level::High,
        edge: Edge::None,
    }))
    .unwrap();
    let want: Vec<Tick> = rises().into_iter().filter(|&t| (10_000..20_000).contains(&t)).collect();
    assert_eq!(hits(&mut s), want);
    // an edge of a logic line with it: refused
    s.apply(Command::Pattern(PatternCmd::Term {
        line: "en".into(),
        level: Level::X,
        edge: Edge::Rising,
    }))
    .unwrap();
    assert!(s.apply(Command::Pattern(PatternCmd::Run)).is_err());
    // en rising, then the wave's rising crossing: 500 µs later (at 10,500), so none within 300 µs, one within 600
    s.apply(Command::Pattern(PatternCmd::Analog {
        stage: None,
        analog: None,
    }))
    .unwrap();
    s.apply(Command::Pattern(PatternCmd::AddStage)).unwrap();
    s.apply(Command::Pattern(PatternCmd::Analog {
        stage: Some(0),
        analog: Some(AnalogCond {
            line: "Q".into(),
            edge: Edge::Rising,
            ..Default::default()
        }),
    }))
    .unwrap();
    s.apply(Command::Pattern(PatternCmd::StageWithin {
        stage: 0,
        within: Some(300e-6),
    }))
    .unwrap();
    assert!(hits(&mut s).is_empty());
    s.apply(Command::Pattern(PatternCmd::StageWithin {
        stage: 0,
        within: Some(600e-6),
    }))
    .unwrap();
    assert_eq!(hits(&mut s), vec![10_000]);
    assert_eq!(s.pattern.found.as_ref().unwrap().ends, vec![10_500]);
    // a line that is not analog: refused
    assert!(
        s.apply(Command::Pattern(PatternCmd::Analog {
            stage: None,
            analog: Some(AnalogCond {
                line: "en".into(),
                ..Default::default()
            }),
        }))
        .is_err()
    );
}

#[test]
fn next_and_previous_and_markers_at_the_hits() {
    let mut s = open();
    analog(&mut s, Edge::Falling, "", "", "");
    let want = falls();
    assert_eq!(hits(&mut s), want);
    s.apply(Command::ShowRange { t0: 4000.0, t1: 6000.0 }).unwrap();
    s.apply(Command::Pattern(PatternCmd::Next)).unwrap();
    assert_eq!(s.cursors[0], Some(6000));
    s.apply(Command::Pattern(PatternCmd::Prev)).unwrap();
    assert_eq!(s.cursors[0], Some(5000));
    // a marker at each hit, named by its number
    s.apply(Command::Pattern(PatternCmd::Mark)).unwrap();
    let m = &s.doc.as_ref().unwrap().markers;
    let at: Vec<Tick> = m.iter().map(|m| m.t).collect();
    assert_eq!(at, want);
    assert_eq!(m.iter().next().unwrap().name, "T1");
}
