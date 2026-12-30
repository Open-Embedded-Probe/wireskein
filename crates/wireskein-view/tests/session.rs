//! A session driven only by commands, on made-up recordings: what a frontend would see after each.

use std::sync::Arc;
use wireskein_view::ann::Status;
use wireskein_view::command::{Command, Cursor, TableFormat, ViewId};
use wireskein_view::document::{Document, Source};
use wireskein_view::job::{JobKind, JobState};
use wireskein_view::layout::{LaneKind, Radix, RowKey};
use wireskein_view::list::ListId;
use wireskein_view::measure::EdgeKind;
use wireskein_view::scene::LaneContent;
use wireskein_view::search::ItemRef;
use wireskein_view::shapes::Seg;
use wireskein_view::time::TimeBase;
use wireskein_view::{Outcome, Session, Tick, Viewport};

const V: ViewId = ViewId(1);
const L: ListId = ListId(1);

fn line(name: &str, initial: u8, edges: Vec<Tick>) -> wireskein_io::Line {
    wireskein_io::Line {
        name: name.into(),
        initial,
        edges,
        step: 1,
        phase: 0,
        reduction: None,
        acquisition: Default::default(),
    }
}

fn capture(ticks: Tick, lines: Vec<wireskein_io::Line>) -> wireskein_io::Capture {
    let part = wireskein_io::Part {
        part: 0,
        parts: None,
        ticks,
        tick0: Some(0),
        meta: Default::default(),
        lines,
        events: vec![],
        analog: vec![],
        skipped: vec![],
    };
    wireskein_io::Capture {
        kind: wireskein_io::Kind::WireSkein,
        tick_hz: (1_000_000, 1),
        id: None,
        complete: true,
        lost: vec![],
        layout: "timeline".into(),
        n_parts: 1,
        meta: Default::default(),
        parts: vec![part],
    }
}

fn open(cap: wireskein_io::Capture) -> Session {
    let mut s = Session::new();
    let doc = Document::from_capture(cap.clone(), "test", Source::Memory(Arc::new(cap)), 0, &[], &[]).unwrap();
    s.open(doc);
    s.apply(Command::Resize { width: 1000.0 }).unwrap();
    s.apply(Command::Fit).unwrap();
    s
}

fn run_jobs(s: &mut Session) {
    while s.step_jobs(1 << 12) {}
}

/// A clock of period 20 ticks over 10,000 ticks, a line with a 2-tick glitch at 5000 and a wide pulse at 7000.
fn clock_and_glitch() -> wireskein_io::Capture {
    let clk: Vec<Tick> = (1..1000).map(|k| k * 10).collect();
    let g = vec![3000, 3100, 5000, 5002, 7000, 7400];
    capture(10_000, vec![line("clk", 0, clk), line("g", 0, g)])
}

#[test]
fn views_zoom_pan_and_go_back_within_limits() {
    let mut s = open(clock_and_glitch());
    let vp = s.view().vp;
    assert_eq!((vp.t0, vp.width), (0.0, 1000.0));
    assert!((vp.tpp - 10.0).abs() < 1e-9);
    // zoomed out past the whole: it stays the whole
    s.apply(Command::ZoomOut).unwrap();
    assert!((s.view().vp.tpp - 10.0).abs() < 1e-9);
    // zoomed in as far as it goes: 64 px a tick at most
    for _ in 0..20 {
        s.apply(Command::ZoomIn).unwrap();
    }
    assert!((s.view().vp.tpp - 1.0 / 64.0).abs() < 1e-12);
    // panned past the end: held at the end
    s.apply(Command::Pan { px: 1e9 }).unwrap();
    let v = s.view().vp;
    assert!((v.t1() - 10_000.0).abs() < 1e-6);
    s.apply(Command::ShowRange { t0: 4000.0, t1: 6000.0 }).unwrap();
    assert!((s.view().vp.t0 - 4000.0).abs() < 1e-9 && (s.view().vp.t1() - 6000.0).abs() < 1e-6);
    s.apply(Command::ViewBack).unwrap();
    assert!((s.view().vp.t1() - 10_000.0).abs() < 1e-6);
    // a wider panel shows more at the same ticks a pixel
    s.apply(Command::Fit).unwrap();
    s.apply(Command::ZoomAt { x: 0.0, factor: 4.0 }).unwrap();
    s.apply(Command::Resize { width: 500.0 }).unwrap();
    assert!((s.view().vp.tpp - 2.5).abs() < 1e-9);
    // a second view, not linked: moving it leaves the first
    s.apply(Command::AddView).unwrap();
    let second = s.focus;
    assert_ne!(second, V);
    s.apply(Command::Fit).unwrap();
    assert!((s.view_by(V).unwrap().vp.tpp - 2.5).abs() < 1e-9);
    s.apply(Command::CloseView(second)).unwrap();
    assert_eq!(s.focus, V);
    assert!(s.apply(Command::CloseView(V)).is_err());
}

#[test]
fn scene_shapes_at_a_few_zooms() {
    let mut s = open(clock_and_glitch());
    // before any summary: lines in memory are read straight
    let sc = s.scene(V, 7.0).unwrap();
    assert_eq!(sc.lanes.len(), 2);
    run_jobs(&mut s);
    assert!((s.progress(JobKind::Summary) - 1.0).abs() < 1e-9);
    let digital = |s: &mut Session| -> Vec<Seg> {
        let sc = s.scene(V, 7.0).unwrap();
        match &sc.lanes[0].content {
            LaneContent::Digital(v) => v.clone(),
            x => panic!("{x:?}"),
        }
    };
    // the whole across 100 px: 10 changes a pixel, busy blocks
    s.apply(Command::Resize { width: 100.0 }).unwrap();
    s.apply(Command::Fit).unwrap();
    let all = digital(&mut s);
    s.apply(Command::Resize { width: 1000.0 }).unwrap();
    assert!(all.iter().any(|g| matches!(g, Seg::Busy { .. })));
    assert!(!all.iter().any(|g| matches!(g, Seg::Unknown { .. })));
    // 100 ticks across 1000 px: each change drawn, 2000 to 2100 both in
    s.apply(Command::ShowRange { t0: 2000.0, t1: 2100.0 }).unwrap();
    let close = digital(&mut s);
    let edges: Vec<f32> = close
        .iter()
        .filter_map(|g| if let Seg::Edge { x } = g { Some(*x) } else { None })
        .collect();
    assert_eq!(edges.len(), 11, "{close:?}");
    let runs = close.iter().filter(|g| matches!(g, Seg::Run { .. })).count();
    assert_eq!(runs, 10, "runs across tiles joined");
    assert!((edges[1] - edges[0] - 100.0).abs() < 1.0);
    for g in &close {
        if let Seg::Run { x0, x1, .. } = g {
            assert!(0.0 <= *x0 && x1 <= &1000.0 && x0 <= x1);
        }
    }
    // the same zoom panned: the tiles are reused, the shapes move with the view
    s.apply(Command::Pan { px: 50.0 }).unwrap();
    let moved = digital(&mut s);
    let e2: Vec<f32> = moved
        .iter()
        .filter_map(|g| if let Seg::Edge { x } = g { Some(*x) } else { None })
        .collect();
    assert!((e2[0] - (edges[0] - 50.0)).abs() < 1.0 || (e2[0] - (edges[0] + 50.0)).abs() < 1.0);
    // the ruler labels under the base
    let sc = s.scene(V, 7.0).unwrap();
    assert!(
        sc.ruler.iter().any(|t| t.major && t.label.ends_with("µs")),
        "{:?}",
        sc.ruler
    );
}

#[test]
fn cursors_measure_edges_and_duty_between_them() {
    let mut s = open(clock_and_glitch());
    run_jobs(&mut s);
    s.apply(Command::SetCursor {
        which: Cursor::A,
        t: 1000,
    })
    .unwrap();
    s.apply(Command::SetCursor {
        which: Cursor::B,
        t: 2000,
    })
    .unwrap();
    let m = s.cursor_measure().unwrap();
    assert_eq!(m.dt, 1000);
    assert!((m.freq(1e6) - 1000.0).abs() < 1e-6);
    let clk = &m.lines[0];
    // the changes in [a, b): 1000 .. 1990
    assert_eq!(clk.edges, 100);
    assert!(clk.exact);
    assert!((clk.duty(m.dt) - 0.5).abs() < 0.02);
    assert_eq!(clk.rising + clk.falling, 100);
    // the pulse under the pointer
    s.apply(Command::Hover {
        t: 1005.0,
        line: Some(0),
    })
    .unwrap();
    let p = s.hover_pulse().unwrap();
    assert_eq!((p.width(), p.period()), (Some(10), Some(20)));
    assert!((p.duty().unwrap() - 0.5).abs() < 1e-9);
}

#[test]
fn what_the_pointer_is_on_is_measured_on_the_waveform() {
    let mut s = open(clock_and_glitch());
    run_jobs(&mut s);
    let mut at = |t0: f64, t1: f64| {
        s.apply(Command::ShowRange { t0, t1 }).unwrap();
        let sc = s.scene(V, 7.0).unwrap();
        let (y, x) = (sc.lanes[0].y + 3.0, sc.viewport.x_of(1005.0));
        let hover = s.hover_at(1005.0, y);
        s.apply(hover).unwrap();
        (wireskein_view::pointed::at(&s, &sc, x, y).unwrap(), x)
    };
    // the pulse from 1000 to 1010: its width in its middle, the period of 20 under the line
    let (o, x) = at(995.0, 1035.0);
    let said: Vec<&str> = o.words.iter().map(|w| w.text.as_str()).collect();
    assert_eq!(said.len(), 2, "{said:?}");
    assert!(said[0].starts_with("10") && said[1].contains("50.0%"), "{said:?}");
    assert!((o.words[0].x - x).abs() < 1.0 && o.words[0].middle && !o.words[1].middle);
    // too narrow for it: the width is the first line of what is under the line
    let (o, _) = at(0.0, 4000.0);
    assert_eq!(o.words.len(), 1);
    assert_eq!(o.words[0].text.lines().count(), 2, "{:?}", o.words);
    // before the first change: a stretch whose beginning is not in the recording has no width, and nothing is drawn
    let sc = s.scene(V, 7.0).unwrap();
    let hover = s.hover_at(1.0, sc.lanes[0].y + 3.0);
    s.apply(hover).unwrap();
    let (x, y) = (sc.viewport.x_of(1.0), sc.lanes[0].y + 3.0);
    assert_eq!(wireskein_view::pointed::at(&s, &sc, x, y), None);
}

/// An ultrasonic sensor's echo: the distance beside the pulse's width, and what its line is beside its name.
#[test]
fn an_echo_says_its_distance() {
    // (a tick is a microsecond: 24 cm, 31.5, nothing, 47.2)
    let (mut trigger, mut echo) = (vec![], vec![]);
    for (k, long) in [1399, 1837, 38_000, 2752].into_iter().enumerate() {
        let t = 5000 + 60_000 * k as Tick;
        trigger.extend([t, t + 10]);
        echo.extend([t + 460, t + 460 + long]);
    }
    let mut s = open(capture(245_000, vec![line("T", 0, trigger), line("E", 0, echo)]));
    run_jobs(&mut s);
    let mut at = |t: Tick, wide: f64| {
        let (t0, t1) = (t as f64 - wide, t as f64 + wide);
        s.apply(Command::ShowRange { t0, t1 }).unwrap();
        let sc = s.scene(V, 7.0).unwrap();
        let tags: Vec<String> = sc.lanes.iter().map(|l| l.lane.tag.clone()).collect();
        assert_eq!(tags, ["(trigger)", "(echo)"]);
        let y = sc.lanes[1].y + 3.0;
        let hover = s.hover_at(t as f64, y);
        s.apply(hover).unwrap();
        let o = wireskein_view::pointed::at(&s, &sc, sc.viewport.x_of(t as f64), y).unwrap();
        o.words[0].text.clone()
    };
    assert!(at(6000, 1500.0).ends_with(" = 24.0 cm"));
    assert!(at(130_000, 30_000.0).ends_with(" = nothing came back"));
}

/// What the lines in no bus tell is framed on them too: a contact's bounces, an echo with nothing in it.
#[test]
fn what_lines_in_no_bus_tell_is_framed_on_them() {
    // (a button: 3 ms of bouncing as it closes, 1 ms as it opens, twice)
    let mut button = vec![];
    for k in 0..3 {
        let t = 20_000 + 200_000 * k as Tick;
        button.extend([t, t + 400, t + 900, t + 1800, t + 3000]);
        button.extend([t + 100_000, t + 100_300, t + 101_000]);
    }
    let (mut trigger, mut echo) = (vec![], vec![]);
    for (k, long) in [1399, 1837, 38_000, 2752].into_iter().enumerate() {
        let t = 5000 + 60_000 * k as Tick;
        trigger.extend([t, t + 10]);
        echo.extend([t + 460, t + 460 + long]);
    }
    let lines = vec![line("B", 1, button), line("T", 0, trigger), line("E", 0, echo)];
    let mut s = open(capture(650_000, lines));
    run_jobs(&mut s);
    // (no bus is meant here: what each line does was read)
    let r = wireskein_view::results::Results::of(&s);
    assert_eq!(r.headline, "3 lines read (no bus)");
    let mut framed = |t0: f64, t1: f64| -> Vec<(String, usize)> {
        s.apply(Command::ShowRange { t0, t1 }).unwrap();
        let sc = s.scene(V, 7.0).unwrap();
        let lane = |y: f32| sc.lanes.iter().position(|l| (l.y - y).abs() < 1.0).unwrap();
        let shapes = sc.findings.iter();
        shapes.map(|f| (f.said.clone(), lane(f.spans[0].0))).collect()
    };
    assert_eq!(framed(18_000.0, 26_000.0), [("Bounces 3 ms".to_string(), 0)]);
    assert_eq!(framed(124_000.0, 170_000.0), [("Nothing came back".to_string(), 2)]);
}

#[test]
fn edges_and_glitches_found_from_the_view() {
    let mut s = open(clock_and_glitch());
    run_jobs(&mut s);
    s.apply(Command::ShowRange { t0: 0.0, t1: 4000.0 }).unwrap(); // centre 2000
    s.apply(Command::NextEdge {
        line: Some(1),
        kind: EdgeKind::Rising,
    })
    .unwrap();
    assert_eq!(s.cursors[0], Some(3000));
    s.apply(Command::NextEdge {
        line: Some(1),
        kind: EdgeKind::Falling,
    })
    .unwrap();
    assert_eq!(s.cursors[0], Some(3100));
    s.apply(Command::PrevEdge {
        line: Some(1),
        kind: EdgeKind::Any,
    })
    .unwrap();
    assert_eq!(s.cursors[0], Some(3000));
    // the glitch: a pulse under 5 ticks
    s.apply(Command::NextGlitch {
        line: Some(1),
        max_ticks: 5,
    })
    .unwrap();
    assert_eq!(s.selection, Some((5000, 5002)));
    assert!(s.view().vp.t0 <= 5000.0 && s.view().vp.t1() >= 5002.0);
    assert!(
        s.apply(Command::NextGlitch {
            line: Some(1),
            max_ticks: 5
        })
        .is_err()
    );
    s.apply(Command::PrevGlitch {
        line: Some(1),
        max_ticks: 5,
    })
    .unwrap_err();
    s.apply(Command::ClearRange).unwrap();
    s.apply(Command::CenterOn { t: 9000.0 }).unwrap();
    s.apply(Command::PrevGlitch {
        line: Some(1),
        max_ticks: 5,
    })
    .unwrap();
    assert_eq!(s.selection, Some((5000, 5002)));
}

#[test]
fn markers_snap_name_and_set_the_time_base() {
    let mut s = open(clock_and_glitch());
    run_jobs(&mut s);
    s.apply(Command::ShowRange { t0: 2900.0, t1: 3200.0 }).unwrap();
    s.apply(Command::SetSnap(true)).unwrap();
    s.apply(Command::Hover {
        t: 3001.4,
        line: Some(1),
    })
    .unwrap();
    s.apply(Command::AddMarker {
        t: None,
        name: Some("start".into()),
    })
    .unwrap();
    let doc = s.doc.as_ref().unwrap();
    let m = doc.markers.iter().next().unwrap().clone();
    assert_eq!((m.name.as_str(), m.t), ("start", 3000));
    s.apply(Command::SetMarkerNote {
        id: m.id,
        note: "first pulse".into(),
    })
    .unwrap();
    s.apply(Command::RenameMarker {
        id: m.id,
        name: "p1".into(),
    })
    .unwrap();
    s.apply(Command::SetTimeBase(TimeBase::Marker(m.id))).unwrap();
    assert_eq!(s.axis().label(3000.0), "0 s");
    assert_eq!(s.axis().label(3100.0), "100.0000 µs");
    // a second marker unnamed: M2; next / previous go between them
    s.apply(Command::SetSnap(false)).unwrap();
    s.apply(Command::AddMarker {
        t: Some(8000),
        name: None,
    })
    .unwrap();
    let names: Vec<String> = s.doc.as_ref().unwrap().markers.iter().map(|m| m.name.clone()).collect();
    assert_eq!(names, ["p1", "M2"]);
    s.apply(Command::NextMarker).unwrap();
    let c = s.view().vp.t_of(s.view().vp.width / 2.0);
    assert!((c - 8000.0).abs() < 1.0);
    s.apply(Command::PrevMarker).unwrap();
    assert!((s.view().vp.t_of(s.view().vp.width / 2.0) - 3000.0).abs() < 1.0);
    // the base's marker removed: the base goes back to the start
    s.apply(Command::RemoveMarker(m.id)).unwrap();
    assert_eq!(s.time_base, TimeBase::Start);
    assert!(
        s.apply(Command::RenameMarker {
            id: m.id,
            name: "x".into()
        })
        .is_err()
    );
    // shown in the scene and the overview
    let sc = s.scene(V, 7.0).unwrap();
    assert!(sc.markers.is_empty()); // M2 at 8000 is out of view
    s.apply(Command::Fit).unwrap();
    assert_eq!(s.scene(V, 7.0).unwrap().markers.len(), 1);
}

#[test]
fn picked_lines_dragged_by_their_names() {
    let names = ["a", "b", "c", "d"];
    let mut s = open(capture(1000, names.iter().map(|n| line(n, 0, vec![100])).collect()));
    let ch = |n: &str| RowKey::Channel(n.into());
    let order = |s: &Session| -> Vec<RowKey> { s.layout.order.clone() };
    // the lanes' tops and heights, by name
    let lane = |s: &Session, n: &str| {
        let d = s.doc.as_ref().unwrap();
        let mut top = 0.0;
        for l in s.layout.lanes(d) {
            if matches!(l.kind, LaneKind::Digital(i) if d.lines[i].name == n) {
                return (top, l.height);
            }
            top += l.height;
        }
        panic!("{n}")
    };
    // picked in the order picked, each once; a channel not there refused
    s.apply(Command::PickChannels {
        keys: vec!["c".into(), "a".into(), "c".into()],
    })
    .unwrap();
    assert_eq!(s.picked, ["c", "a"]);
    assert!(
        s.apply(Command::PickChannels {
            keys: vec!["nope".into()]
        })
        .is_err()
    );
    // a picked one dragged onto d's lower half: both picked after d (the end), in the order they had
    let (top, h) = lane(&s, "d");
    let c = s.rows_dropped(&ch("a"), top + h * 0.75).unwrap();
    assert_eq!(
        c,
        Command::MoveRowsBefore {
            rows: vec![ch("c"), ch("a")],
            before: None
        }
    );
    s.apply(c).unwrap();
    assert_eq!(order(&s), [ch("b"), ch("d"), ch("a"), ch("c")]);
    // one not picked: by itself, onto d's upper half (before d)
    let (top, h) = lane(&s, "d");
    let c = s.rows_dropped(&ch("b"), top + h * 0.25).unwrap();
    s.apply(c).unwrap();
    assert_eq!(order(&s), [ch("b"), ch("d"), ch("a"), ch("c")]);
    let c = s.rows_dropped(&ch("b"), top + h * 0.75).unwrap();
    s.apply(c).unwrap();
    assert_eq!(order(&s), [ch("d"), ch("b"), ch("a"), ch("c")]);
    // let go on a row it takes: nothing; below the last: the end
    let (top, h) = lane(&s, "c");
    assert!(s.rows_dropped(&ch("a"), top + h / 2.0).is_none());
    let (top, h) = lane(&s, "c");
    let c = s.rows_dropped(&ch("d"), top + h + 50.0).unwrap();
    s.apply(c).unwrap();
    assert_eq!(order(&s), [ch("b"), ch("a"), ch("c"), ch("d")]);
}

#[test]
fn layout_groups_buses_and_hidden_channels() {
    let mut s = open(clock_and_glitch());
    run_jobs(&mut s);
    s.apply(Command::RenameChannel {
        key: "clk".into(),
        name: Some("CLOCK".into()),
    })
    .unwrap();
    s.apply(Command::AddBus {
        name: "B".into(),
        lines: vec!["g".into(), "clk".into()],
        radix: Radix::Bin,
    })
    .unwrap();
    s.apply(Command::ShowRange { t0: 2995.0, t1: 3025.0 }).unwrap();
    let sc = s.scene(V, 7.0).unwrap();
    let clk = sc.lanes.iter().find(|l| l.lane.kind == LaneKind::Digital(0)).unwrap();
    assert_eq!(clk.lane.label, "CLOCK");
    // a bus is shown before its first line
    assert!(matches!(sc.lanes[0].lane.kind, LaneKind::Bus(_)));
    let bus = sc
        .lanes
        .iter()
        .find(|l| matches!(l.lane.kind, LaneKind::Bus(_)))
        .unwrap();
    let LaneContent::Bus(v) = &bus.content else { panic!() };
    // clk falls at 3000? (clk rises at odd tens): values change at 3000 (g rises, clk) and each 10 ticks
    let values: Vec<u64> = v.iter().filter_map(|(s, _)| s.value).collect();
    assert!(values.contains(&0b10) || values.contains(&0b11), "{values:?}");
    assert!(v.iter().any(|(_, t)| t.as_deref().is_some_and(|t| t.starts_with("0b"))));
    s.apply(Command::AddGroup {
        name: "grp".into(),
        members: vec!["g".into()],
    })
    .unwrap();
    let gid = s.layout.groups[0].id;
    s.apply(Command::CollapseGroup {
        id: gid,
        collapsed: true,
    })
    .unwrap();
    let lanes = s.layout.lanes(s.doc.as_ref().unwrap());
    assert!(lanes.iter().any(|l| l.kind == LaneKind::Group(gid)));
    assert!(!lanes.iter().any(|l| l.kind == LaneKind::Digital(1)));
    s.apply(Command::HideChannel {
        key: "clk".into(),
        hidden: true,
    })
    .unwrap();
    // (a hidden channel: a thin lane of its name)
    let lanes = s.layout.lanes(s.doc.as_ref().unwrap());
    assert!(!lanes.iter().any(|l| matches!(l.kind, LaneKind::Digital(_)) && !l.thin));
    assert!(lanes.iter().any(|l| l.kind == LaneKind::Digital(0) && l.thin));
    s.apply(Command::MoveRow {
        row: RowKey::Channel("g".into()),
        to: 0,
    })
    .unwrap();
    assert_eq!(s.layout.order[0], RowKey::Channel("g".into()));
    // dropped in a list: g after clk (before what follows it), then back before clk; a row not there refused
    s.apply(Command::MoveRowsBefore {
        rows: vec![RowKey::Channel("g".into())],
        before: s.layout.order.get(2).cloned(),
    })
    .unwrap();
    assert_eq!(s.layout.order[1], RowKey::Channel("g".into()));
    s.apply(Command::MoveRowsBefore {
        rows: vec![RowKey::Channel("g".into())],
        before: Some(s.layout.order[0].clone()),
    })
    .unwrap();
    assert_eq!(s.layout.order[0], RowKey::Channel("g".into()));
    for (rows, before) in [
        (vec![RowKey::Channel("nope".into())], None),
        (vec![], None),
        (vec![RowKey::Channel("g".into())], Some(RowKey::Channel("nope".into()))),
    ] {
        assert!(s.apply(Command::MoveRowsBefore { rows, before }).is_err());
    }
    assert!(
        s.apply(Command::AddBus {
            name: "x".into(),
            lines: vec!["nope".into()],
            radix: Radix::Hex
        })
        .is_err()
    );
}

#[test]
fn synth_recording_lists_filters_sorts_and_exports() {
    let mut s = Session::new();
    s.apply(Command::OpenSynth {
        changes: 1_000_000,
        lines: 4,
    })
    .unwrap();
    assert!(s.busy());
    // a frontend with threads: each job taken, run, given back
    while let Some(mut j) = s.take_job() {
        let h = std::thread::spawn(move || {
            j.run();
            j
        });
        let j = h.join().unwrap();
        s.finish_job(j);
    }
    assert!(!s.busy());
    assert!(s.jobs().iter().all(|j| j.state == JobState::Done), "{:?}", s.jobs());
    let n = s.list_len(L);
    assert_eq!(n, 5000);
    let rows = s.list_rows(L, 0, 3);
    assert_eq!(rows.len(), 3);
    assert_eq!(s.list_columns(L)[..3], ["#", "time", "duration"]);
    assert!(rows[0].cells[3].starts_with("0x"));
    s.apply(Command::ListFilter {
        list: L,
        query: "addr=0x50 write".into(),
    })
    .unwrap();
    let k = s.list_len(L);
    assert!(k > 100 && k < n / 2, "{k}");
    s.apply(Command::ListSort {
        list: L,
        column: Some("bytes".into()),
        desc: true,
    })
    .unwrap();
    let r = s.list_rows(L, 0, 2);
    assert!(r[0].cells[6] >= r[1].cells[6]);
    s.apply(Command::ListRadix {
        list: L,
        radix: Some(Radix::Dec),
    })
    .unwrap();
    assert_eq!(s.list_rows(L, 0, 1)[0].cells[3], "80");
    s.apply(Command::ListColumn {
        list: L,
        column: "ok".into(),
        shown: false,
    })
    .unwrap();
    let Outcome::Text { name, text, .. } = s
        .apply(Command::ExportTable {
            list: L,
            format: TableFormat::Csv,
        })
        .unwrap()
    else {
        panic!()
    };
    assert!(name.ends_with(".csv"));
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "index,time,duration,addr,rw,addr_ack,bytes");
    assert_eq!(lines.len(), k + 1);
    let Outcome::Text { text, .. } = s
        .apply(Command::ExportTable {
            list: L,
            format: TableFormat::Json,
        })
        .unwrap()
    else {
        panic!()
    };
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["rows"].as_array().unwrap().len(), k);
    assert!(v["rows"][0].get("ok").is_none());
    // the search marks rows and the overview; next error moves the view and the selection
    s.apply(Command::Search("error".into())).unwrap();
    assert!(s.search.count > 0);
    s.apply(Command::NextError).unwrap();
    let it = s.item.unwrap();
    let st = s
        .analysis()
        .unwrap()
        .layer(it.claim, it.layer)
        .unwrap()
        .track
        .item(it.row)
        .status;
    assert!(st >= Status::Warn);
    let ov = s.overview(800).unwrap();
    assert_eq!(ov.density.len(), 800);
    assert!(
        ov.marks
            .iter()
            .any(|m| m.kind == wireskein_view::overview::MarkKind::Error)
    );
    // the analysis's marks carry their share of the stretch's items; the others are whole
    for m in &ov.marks {
        use wireskein_view::overview::MarkKind as K;
        match m.kind {
            K::Error | K::Warn | K::Unread => assert!(m.share > 0.0 && m.share <= 1.0, "{m:?}"),
            _ => assert_eq!(m.share, 1.0),
        }
    }
    assert!(
        ov.marks
            .iter()
            .any(|m| m.kind == wireskein_view::overview::MarkKind::Hit)
    );
    // two lists: one follows, one does not
    s.apply(Command::ListFilter {
        list: L,
        query: String::new(),
    })
    .unwrap();
    s.apply(Command::ListSort {
        list: L,
        column: None,
        desc: false,
    })
    .unwrap();
    s.apply(Command::AddList).unwrap();
    let l2 = s.lists[1].id;
    s.apply(Command::ListFollow { list: l2, on: false }).unwrap();
    s.apply(Command::SelectItem {
        item: ItemRef {
            claim: 0,
            layer: 0,
            row: 1234,
        },
        from: None,
    })
    .unwrap();
    assert_eq!(s.take_scroll(L), Some(1234));
    assert_eq!(s.take_scroll(l2), None);
    let sc = s.scene(V, 7.0).unwrap();
    assert!(
        sc.lanes
            .iter()
            .any(|l| matches!(&l.content, LaneContent::Ann(v) if v.iter().any(|b| b.selected)))
    );
}

/// A session on a made-up recording of `changes` changes, its jobs done, then `cmds`.
fn synth_session(changes: u64, cmds: &[Command]) -> Session {
    let mut s = Session::new();
    s.apply(Command::OpenSynth { changes, lines: 4 }).unwrap();
    run_jobs(&mut s);
    for c in cmds {
        s.apply(c.clone()).unwrap();
    }
    s
}

#[test]
fn a_lists_cells_kept_are_those_written_afresh() {
    // one session asked for its rows after each change (its cells kept between), another made afresh with the same
    // changes and asked once: the same rows, whatever changed (sort, filter, radix, columns, time base, a new
    // analysis, the search, the item chosen)
    let steps: Vec<Command> = vec![
        Command::ListSort {
            list: L,
            column: Some("bytes".into()),
            desc: true,
        },
        Command::ListFilter {
            list: L,
            query: "write".into(),
        },
        Command::ListRadix {
            list: L,
            radix: Some(Radix::Dec),
        },
        Command::SetRadix(Radix::Bin),
        Command::ListColumn {
            list: L,
            column: "rw".into(),
            shown: false,
        },
        Command::Search("0x50".into()),
        Command::SelectItem {
            item: ItemRef {
                claim: 0,
                layer: 0,
                // (a write: the filter has it, and stays)
                row: 8,
            },
            from: None,
        },
        Command::AddMarker {
            t: Some(123_456),
            name: Some("m".into()),
        },
    ];
    let mut s = synth_session(200_000, &[]);
    let windows = [(0, 30), (10, 30), (500, 64), (0, 1)];
    let check = |s: &mut Session, fresh: &mut Session, what: &str| {
        assert_eq!(s.list_len(L), fresh.list_len(L), "{what}");
        for &(a, n) in &windows {
            assert_eq!(s.list_rows(L, a, n), fresh.list_rows(L, a, n), "{what}, rows {a}..+{n}");
        }
    };
    let mut done: Vec<Command> = vec![];
    for c in steps {
        // the rows asked for before the change, so their cells are kept
        for &(a, n) in &windows {
            s.list_rows(L, a, n);
        }
        s.apply(c.clone()).unwrap();
        done.push(c);
        let mut fresh = synth_session(200_000, &done);
        check(&mut s, &mut fresh, &format!("{:?}", done.last().unwrap()));
    }
    // the time base on the marker: the times written from it
    let m = s.doc.as_ref().unwrap().markers.iter().next().unwrap().id;
    let before = s.list_rows(L, 0, 5);
    s.apply(Command::SetTimeBase(TimeBase::Marker(m))).unwrap();
    done.push(Command::SetTimeBase(TimeBase::Marker(m)));
    let mut fresh = synth_session(200_000, &done);
    check(&mut s, &mut fresh, "time base");
    assert_ne!(before[0].cells[1], s.list_rows(L, 0, 5)[0].cells[1]);
    // a new analysis (another recording with the same lines): rows written from it
    s.list_rows(L, 0, 30);
    s.apply(Command::OpenSynth {
        changes: 400_000,
        lines: 4,
    })
    .unwrap();
    run_jobs(&mut s);
    let mut fresh = synth_session(400_000, &[]);
    for c in &done {
        // the item chosen, the marker and the time base went with the recording before
        if !matches!(
            c,
            Command::SelectItem { .. } | Command::AddMarker { .. } | Command::SetTimeBase(_)
        ) {
            fresh.apply(c.clone()).unwrap();
        }
    }
    assert_eq!(s.time_base, fresh.time_base);
    check(&mut s, &mut fresh, "a new analysis");
}

#[test]
fn an_i2c_recording_analyzed_decoded_and_searched() {
    let mut s = open(wireskein_view::synth::i2c_capture(40, 7));
    run_jobs(&mut s);
    let a = s.analysis().unwrap();
    assert!(a.error.is_none(), "{:?}", a.error);
    let c = a.claims.iter().position(|c| c.protocol == "i2c").expect("an i2c claim");
    let claim = &a.claims[c];
    assert_eq!(claim.anchor.as_deref(), Some("sda"));
    assert!(
        claim.layers.len() >= 2,
        "{:?}",
        claim.layers.iter().map(|l| &l.name).collect::<Vec<_>>()
    );
    let n = claim.layers.iter().find(|l| l.name == "transactions").unwrap().len();
    assert_eq!(n, 40);
    let conf = claim.confidence();
    assert_eq!(conf.errors, 0);
    // NACKs found by the words
    s.apply(Command::Search("nack".into())).unwrap();
    let nacks = s.search.count;
    s.apply(Command::Search("addr=0x48".into())).unwrap();
    assert!(s.search.count > 0);
    let _ = nacks;
    // the manual way: decode with the spec's buses
    let spec = serde_json::json!({"buses": [{"protocol": "i2c", "pins": {"scl": "scl", "sda": "sda"}}]});
    s.apply(Command::Decode { spec }).unwrap();
    run_jobs(&mut s);
    let a = s.analysis().unwrap();
    assert_eq!(a.origin, wireskein_view::analysis::Origin::Decode);
    assert_eq!(a.claims.len(), 1);
    assert!(
        a.claims[0].layers.iter().any(|l| l.len() == 40),
        "{:?}",
        a.claims[0]
            .layers
            .iter()
            .map(|l| (&l.name, l.len()))
            .collect::<Vec<_>>()
    );
    // the claim's lines as a group
    s.apply(Command::GroupClaim(0)).unwrap();
    assert_eq!(s.layout.groups[0].members, ["scl", "sda"]);
}

#[test]
fn a_session_replays_from_its_log() {
    let mut s = Session::new();
    s.recording = true;
    s.apply(Command::OpenSynth {
        changes: 100_000,
        lines: 2,
    })
    .unwrap();
    s.apply(Command::Resize { width: 640.0 }).unwrap();
    s.apply(Command::ZoomAt { x: 100.0, factor: 8.0 }).unwrap();
    s.apply(Command::AddMarker {
        t: Some(1234),
        name: Some("here".into()),
    })
    .unwrap();
    s.apply(Command::SetLang(wireskein_view::Lang::Ja)).unwrap();
    s.apply(Command::SetChannelColor {
        key: "D1".into(),
        color: wireskein_view::layout::Rgba::rgb(1, 2, 3),
    })
    .unwrap();
    let log = serde_json::to_string(&s.log).unwrap();
    let back: Vec<Command> = serde_json::from_str(&log).unwrap();
    let mut r = Session::new();
    r.replay(&back).unwrap();
    assert_eq!(r.view().vp, s.view().vp);
    assert_eq!(r.lang, wireskein_view::Lang::Ja);
    assert_eq!(r.layout.style("D1").unwrap().color, s.layout.style("D1").unwrap().color);
    let m: Vec<(String, Tick)> = r
        .doc
        .as_ref()
        .unwrap()
        .markers
        .iter()
        .map(|m| (m.name.clone(), m.t))
        .collect();
    assert_eq!(m, [("here".to_string(), 1234)]);
}

#[test]
fn every_catalogue_command_has_a_command_in_context() {
    let mut s = open(clock_and_glitch());
    s.apply(Command::AddMarker {
        t: Some(10),
        name: None,
    })
    .unwrap();
    // a range selected (`analysis.range` reads it)
    s.apply(Command::SelectRange { t0: 10, t1: 20 }).unwrap();
    for c in wireskein_view::command::CATALOGUE {
        // (no part before the first; no bus read here, so no layer of one to step to and no row of one to hide or show)
        if matches!(
            c.id,
            "file.prev_part" | "list.layer_next" | "list.layer_prev" | "lanes.row_hide" | "lanes.rows_show"
        ) {
            assert!(s.command_for(c.id).is_none());
            continue;
        }
        assert!(s.command_for(c.id).is_some(), "{}", c.id);
    }
    let k = wireskein_view::KeyChord::parse("Shift+N").unwrap();
    assert_eq!(s.command_for_key(&k), Some(Command::PrevError));
    s.apply(Command::BindKey {
        chord: k.clone(),
        id: "view.fit".into(),
    })
    .unwrap();
    assert_eq!(s.command_for_key(&k), Some(Command::Fit));
    assert!(
        s.apply(Command::BindKey {
            chord: k,
            id: "no.such".into()
        })
        .is_err()
    );
    assert_eq!(s.palette("全体を表示")[0].id, "view.fit");
}

#[test]
fn jobs_cancel_and_a_closed_recording_drops_their_result() {
    let mut s = Session::new();
    s.apply(Command::OpenSynth {
        changes: 2_000_000,
        lines: 2,
    })
    .unwrap();
    let j = s.jobs()[0].id;
    s.apply(Command::CancelJob(j)).unwrap();
    assert_eq!(s.jobs()[0].state, JobState::Cancelled);
    // a job taken to a thread, the recording closed meanwhile: its result is dropped
    let mut taken = s.take_job().unwrap();
    s.apply(Command::Close).unwrap();
    taken.run();
    s.finish_job(taken);
    assert!(s.doc.is_none());
    assert!(s.apply(Command::Fit).is_err());
    assert!(s.last_error.is_some());
}

#[test]
fn parts_gaps_and_losses_along_the_strip() {
    let mut cap = clock_and_glitch();
    let mut p1 = cap.parts[0].clone();
    p1.part = 1;
    p1.tick0 = Some(20_000);
    cap.parts.push(p1);
    cap.n_parts = 2;
    cap.complete = false;
    cap.lost = vec![serde_json::json!({"after_part": 1, "reason": "link lost", "stopped": true})];
    let mut s = open(cap);
    assert!(s.doc.as_ref().unwrap().failed());
    let strip = s.part_strip(300.0).unwrap();
    use wireskein_view::overview::SpanKind;
    let kinds: Vec<&SpanKind> = strip.spans.iter().map(|x| &x.kind).collect();
    assert!(matches!(
        kinds[0],
        SpanKind::Part {
            index: 0,
            current: true
        }
    ));
    assert!(matches!(kinds[1], SpanKind::Gap));
    assert!(matches!(
        kinds[2],
        SpanKind::Part {
            index: 1,
            current: false
        }
    ));
    assert!(matches!(kinds[3], SpanKind::Loss { .. }));
    assert!((strip.spans[1].x0 - 100.0).abs() < 1.0 && (strip.spans[1].x1 - 200.0).abs() < 1.0);
    s.apply(Command::OpenPart(1)).unwrap();
    assert_eq!(s.doc.as_ref().unwrap().part, 1);
    assert!(s.apply(Command::OpenPart(2)).is_err());
    assert_eq!(s.view().vp, Viewport::fit(10_000, 1000.0));
}

#[cfg(feature = "native")]
#[test]
fn markers_and_notes_kept_in_the_file_and_a_range_written() {
    let dir = std::env::temp_dir().join(format!("wireskein-view-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.wireskein");
    wireskein_io::write::write(&path, &clock_and_glitch(), &[]).unwrap();
    let mut s = Session::new();
    s.apply(Command::OpenPath {
        path: path.to_string_lossy().into(),
        part: 0,
    })
    .unwrap();
    s.apply(Command::AddMarker {
        t: Some(5000),
        name: Some("glitch".into()),
    })
    .unwrap();
    let id = s.doc.as_ref().unwrap().markers.iter().next().unwrap().id;
    s.apply(Command::SetMarkerColor {
        id,
        color: Some(wireskein_view::layout::Rgba::rgb(255, 0, 0)),
    })
    .unwrap();
    s.apply(Command::SaveMarkers).unwrap();
    s.apply(Command::AddNote {
        text: "looked at the glitch".into(),
    })
    .unwrap();
    s.apply(Command::SelectRange { t0: 4000, t1: 6000 }).unwrap();
    let out = dir.join("cut.wireskein");
    s.apply(Command::ExportRange {
        path: out.to_string_lossy().into(),
    })
    .unwrap();
    // opened again: the marker, its colour and the note are there
    let mut r = Session::new();
    r.apply(Command::OpenPath {
        path: path.to_string_lossy().into(),
        part: 0,
    })
    .unwrap();
    let d = r.doc.as_ref().unwrap();
    let m = d.markers.iter().next().unwrap();
    assert_eq!((m.name.as_str(), m.t), ("glitch", 5000));
    assert_eq!(m.color, Some(wireskein_view::layout::Rgba::rgb(255, 0, 0)));
    assert_eq!(d.notes.len(), 1);
    assert_eq!(d.notes[0].text, "looked at the glitch");
    // the range: 2000 ticks, the glitch at 1000, the marker moved with it
    r.apply(Command::OpenPath {
        path: out.to_string_lossy().into(),
        part: 0,
    })
    .unwrap();
    let d = r.doc.as_ref().unwrap();
    assert_eq!(d.n_ticks, 2000);
    assert_eq!(d.markers.iter().next().unwrap().t, 1000);
    let g = d.line_index("g").unwrap();
    let mut v = vec![];
    d.lines[g].src.edges_in(0, 2000, 100, &mut v);
    assert_eq!(v, [1000, 1002]);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A file another tool changed after it was opened is not written over by a save: the question (`Reason::Changed`,
/// nothing written until answered): cancel keeps the markers unsaved, a copy leaves the file as the other tool
/// wrote it, overwrite writes; the question before letting go asks it too and keeps what waited.
#[cfg(feature = "native")]
#[test]
fn a_file_changed_on_the_disk_is_asked_about_before_a_save() {
    use wireskein_view::session::{Answer, Reason, Then};
    let dir = std::env::temp_dir().join(format!("wireskein-view-changed-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.wireskein");
    wireskein_io::write::write(&path, &clock_and_glitch(), &[]).unwrap();
    let mut s = Session::new();
    s.apply(Command::OpenPath {
        path: path.to_string_lossy().into(),
        part: 0,
    })
    .unwrap();
    assert!(!s.doc.as_ref().unwrap().disk_changed());
    s.apply(Command::AddMarker {
        t: Some(5000),
        name: Some("mine".into()),
    })
    .unwrap();
    // a note our own adds the file follows (no question after it)
    s.apply(Command::AddNote { text: "mine".into() }).unwrap();
    assert!(!s.doc.as_ref().unwrap().disk_changed());
    // another tool writes a note into the file
    let other = |p: &std::path::Path| {
        wireskein_io::attach::note(p, &wireskein_io::j::J::from("theirs"), &[]).unwrap();
    };
    other(&path);
    let theirs = std::fs::read(&path).unwrap();
    assert!(s.doc.as_ref().unwrap().disk_changed());
    assert_eq!(s.apply(Command::SaveMarkers).unwrap(), Outcome::None);
    let c = s.confirm().unwrap().clone();
    assert_eq!((c.reason, &c.then), (Reason::Changed, &Then::Stay));
    assert!(c.unsaved.markers && c.can_cancel());
    assert_eq!(std::fs::read(&path).unwrap(), theirs, "nothing written");
    // cancelled: still unsaved, the file as it was
    s.apply(Command::Unsaved(Answer::Cancel)).unwrap();
    assert!(s.confirm().is_none() && s.unsaved().unwrap().markers);
    assert_eq!(std::fs::read(&path).unwrap(), theirs);
    // a copy: the file as it is now with the markers written in; the file left as the other tool wrote it
    s.apply(Command::SaveMarkers).unwrap();
    let copy = dir.join("a-copy.wireskein");
    assert!(
        s.apply(Command::Unsaved(Answer::SaveCopy { path: None })).is_err(),
        "a path is needed"
    );
    assert!(s.confirm().is_some(), "still asked");
    s.apply(Command::Unsaved(Answer::SaveCopy {
        path: Some(copy.to_string_lossy().into()),
    }))
    .unwrap();
    assert!(s.confirm().is_none() && s.unsaved().is_none());
    assert_eq!(std::fs::read(&path).unwrap(), theirs);
    let m = wireskein_io::markers::markers(&copy).unwrap();
    assert_eq!(m.len(), 1);
    let notes = wireskein_io::attach::notes(&copy).unwrap();
    assert_eq!(notes.len(), 2, "ours and theirs, in the copy");
    assert!(wireskein_io::markers::markers(&path).unwrap().is_empty());
    // the recording stays the one opened: the next save asks again; overwritten, written
    s.apply(Command::AddMarker {
        t: Some(6000),
        name: Some("two".into()),
    })
    .unwrap();
    s.apply(Command::SaveMarkers).unwrap();
    assert_eq!(s.confirm().unwrap().reason, Reason::Changed);
    s.apply(Command::Unsaved(Answer::Overwrite)).unwrap();
    assert!(s.confirm().is_none() && s.unsaved().is_none());
    assert_eq!(wireskein_io::markers::markers(&path).unwrap().len(), 2);
    assert!(
        !s.doc.as_ref().unwrap().disk_changed(),
        "the stamp follows our own write"
    );
    s.apply(Command::SaveMarkers).unwrap();
    assert!(s.confirm().is_none(), "unchanged since: written without asking");
    // the question before letting go: a save that finds the file changed asks again, and what waited waits
    s.apply(Command::AddMarker {
        t: Some(7000),
        name: None,
    })
    .unwrap();
    other(&path);
    s.apply(Command::OpenSynth { changes: 100, lines: 1 }).unwrap();
    assert_eq!(s.confirm().unwrap().reason, Reason::Unsaved);
    s.apply(Command::Unsaved(Answer::Save { path: None })).unwrap();
    let c = s.confirm().unwrap().clone();
    assert_eq!(c.reason, Reason::Changed);
    assert!(matches!(c.then, Then::Command(_)));
    assert!(matches!(s.doc.as_ref().unwrap().source, Source::Path(_)), "not let go");
    s.apply(Command::Unsaved(Answer::Overwrite)).unwrap();
    assert!(
        matches!(s.doc.as_ref().unwrap().source, Source::Synth { .. }),
        "then what waited"
    );
    assert_eq!(wireskein_io::markers::markers(&path).unwrap().len(), 3);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The file open changed on its disk is told at once (`file_changed_on_disk`, as a frontend polls it): reloaded
/// (the unsaved markers asked about first; its part and views kept) or kept as it is (not told again until it
/// changes again); our own writes are not a change.
#[cfg(feature = "native")]
#[test]
fn a_file_changed_on_the_disk_told_reloaded_or_kept() {
    use wireskein_view::session::{Answer, Reason, Then};
    let dir = std::env::temp_dir().join(format!("wireskein-view-reload-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.wireskein");
    wireskein_io::write::write(&path, &clock_and_glitch(), &[]).unwrap();
    let mut s = Session::new();
    // not a file: never changed
    assert!(!s.file_changed_on_disk());
    s.apply(Command::OpenPath {
        path: path.to_string_lossy().into(),
        part: 0,
    })
    .unwrap();
    s.apply(Command::Resize { width: 1000.0 }).unwrap();
    assert!(!s.file_changed_on_disk());
    // our own markers and note: not a change
    s.apply(Command::AddMarker {
        t: Some(5000),
        name: Some("mine".into()),
    })
    .unwrap();
    s.apply(Command::SaveMarkers).unwrap();
    s.apply(Command::AddNote { text: "mine".into() }).unwrap();
    assert!(!s.file_changed_on_disk());
    // another tool: told; kept as it is, not told again until it changes again
    let other = |text: &str| {
        wireskein_io::attach::note(&path, &wireskein_io::j::J::from(text), &[]).unwrap();
    };
    other("theirs");
    assert!(s.file_changed_on_disk());
    s.apply(Command::KeepOpenVersion).unwrap();
    assert!(!s.file_changed_on_disk());
    // a save still asks before writing over it
    s.apply(Command::AddMarker {
        t: Some(6000),
        name: None,
    })
    .unwrap();
    s.apply(Command::SaveMarkers).unwrap();
    assert_eq!(s.confirm().unwrap().reason, Reason::Changed);
    s.apply(Command::Unsaved(Answer::Cancel)).unwrap();
    // it changes again (a different stamp: a later time or another size): told again
    std::thread::sleep(std::time::Duration::from_millis(20));
    other("theirs again");
    assert!(s.file_changed_on_disk());
    // reloaded with a marker unsaved: asked first, cancel keeps it all
    s.apply(Command::ShowRange { t0: 2000.0, t1: 3000.0 }).unwrap();
    s.apply(Command::Reload).unwrap();
    let c = s.confirm().unwrap().clone();
    assert_eq!(
        (c.reason, &c.then),
        (Reason::Unsaved, &Then::Command(Box::new(Command::Reload)))
    );
    s.apply(Command::Unsaved(Answer::Cancel)).unwrap();
    assert_eq!(s.doc.as_ref().unwrap().markers.iter().count(), 2);
    assert!(s.file_changed_on_disk());
    // discarded: read again, the file's markers and notes (theirs too), the view where it was, nothing to tell
    s.apply(Command::Reload).unwrap();
    s.apply(Command::Unsaved(Answer::Discard)).unwrap();
    let d = s.doc.as_ref().unwrap();
    assert_eq!(d.markers.iter().count(), 1, "the unsaved marker let go");
    assert_eq!(wireskein_io::attach::notes(&path).unwrap().len(), 3);
    assert!(!s.file_changed_on_disk() && s.unsaved().is_none());
    let vp = s.view().vp;
    assert!((vp.t0 - 2000.0).abs() < 1.0 && (vp.t1() - 3000.0).abs() < 1.0, "{vp:?}");
    // the file gone: told; a reload says why it could not and keeps the recording open
    std::fs::rename(&path, dir.join("b.wireskein")).unwrap();
    assert!(s.file_changed_on_disk());
    s.apply(Command::KeepOpenVersion).unwrap();
    assert!(s.file_changed_on_disk(), "a file gone is still told");
    assert!(s.apply(Command::Reload).is_err());
    assert!(s.doc.is_some());
    // a recording not on a disk cannot be reloaded
    let mut m = open(clock_and_glitch());
    assert!(!m.file_changed_on_disk());
    assert!(m.apply(Command::Reload).is_err());
    assert_eq!(m.command_for("file.reload"), Some(Command::Reload));
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Read again by itself (`auto_reload`): a change read at once with nothing unsaved; with a marker unsaved asked
/// first, a cancel not asked again for that change (the bar stays), the next change asked again; off: only told.
#[cfg(feature = "native")]
#[test]
fn a_file_changed_on_the_disk_read_again_by_itself() {
    use wireskein_view::session::Answer;
    let dir = std::env::temp_dir().join(format!("wireskein-view-auto-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.wireskein");
    wireskein_io::write::write(&path, &clock_and_glitch(), &[]).unwrap();
    let mut s = Session::new();
    s.apply(Command::OpenPath {
        path: path.to_string_lossy().into(),
        part: 0,
    })
    .unwrap();
    let other = |text: &str| {
        std::thread::sleep(std::time::Duration::from_millis(20));
        wireskein_io::attach::note(&path, &wireskein_io::j::J::from(text), &[]).unwrap();
    };
    // off: told, not read
    other("one");
    assert_eq!(s.watch_disk(), (true, None));
    assert_eq!(s.doc.as_ref().unwrap().notes.len(), 0);
    // on (the palette's toggle): read at once
    assert_eq!(s.command_for("file.auto_reload"), Some(Command::SetAutoReload(true)));
    s.apply(Command::SetAutoReload(true)).unwrap();
    assert_eq!(s.watch_disk(), (false, None));
    assert_eq!(s.doc.as_ref().unwrap().notes.len(), 1);
    assert_eq!(s.watch_disk(), (false, None));
    // a marker unsaved: asked; cancelled, the bar stays and it is not asked again for this change
    s.apply(Command::AddMarker {
        t: Some(100),
        name: None,
    })
    .unwrap();
    other("two");
    assert!(s.watch_disk().0);
    assert!(s.confirm().is_some());
    s.apply(Command::Unsaved(Answer::Cancel)).unwrap();
    assert_eq!(s.watch_disk(), (true, None));
    assert!(s.confirm().is_none());
    // the next change: asked again; discarded, read
    other("three");
    assert!(s.watch_disk().0);
    s.apply(Command::Unsaved(Answer::Discard)).unwrap();
    assert_eq!(s.doc.as_ref().unwrap().notes.len(), 3);
    assert_eq!(s.watch_disk(), (false, None));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_wall_clock_from_the_probe_clock_reading() {
    // tick 0 at the probe's 5 s; the host's wall clock read when the probe was at 4 s: 2026-12-01 09:30:00 UTC
    // (the part's meta holds the capture's, as wireskein-io reads a file)
    let mut cap = clock_and_glitch();
    let unix_ns = 1_796_117_400_000_000_000i64;
    cap.parts[0]
        .meta
        .insert("start_ns".into(), serde_json::json!(5_000_000_000i64));
    cap.parts[0].meta.insert(
        "probe".into(),
        serde_json::json!({"clock": {
            "before": {"host_ns": 100, "uptime_ns": 4_000_000_000i64, "unix_ns": unix_ns, "boot_id": 7},
            "after": {"host_ns": 900, "uptime_ns": 3_000_000_000i64, "boot_id": 7}}}),
    );
    let mut s = open(cap.clone());
    assert_eq!(s.doc.as_ref().unwrap().wall_ns(), Some(unix_ns + 1_000_000_000));
    s.apply(Command::SetTimeBase(TimeBase::Wall)).unwrap();
    // 1 MHz ticks: tick 250000 is 0.25 s after 09:30:01
    assert_eq!(s.axis().label(250_000.0), "09:30:01.250000000");
    assert_eq!(s.axis().date_label(0.0).unwrap(), "2026-12-01 09:30:01.000000000 UTC");
    s.apply(Command::ShowRange { t0: 0.0, t1: 10_000.0 }).unwrap();
    let sc = s.scene(V, 7.0).unwrap();
    assert!(
        sc.ruler.iter().any(|t| t.major && t.label.starts_with("09:30:01")),
        "{:?}",
        sc.ruler
    );
    // the probe's clock 1000 ppm fast: the probe's 1 s after its reading is 0.999 s of the host's
    if let Some(serde_json::Value::Object(p)) = cap.parts[0].meta.get_mut("probe") {
        p["clock"]["rate_ppm"] = serde_json::json!(1000.0);
    }
    let s = open(cap.clone());
    assert_eq!(s.doc.as_ref().unwrap().wall_ns(), Some(unix_ns + 999_000_999));
    // without unix_ns: no wall clock, the probe's clock as before
    let mut s = open(clock_and_glitch());
    assert!(s.apply(Command::SetTimeBase(TimeBase::Wall)).is_err());
    assert_eq!(s.time_base, TimeBase::Start);
    assert!(s.command_for("time.wall").is_some());
}

#[test]
fn a_bus_added_by_hand_from_the_protocols_form() {
    let mut s = open(wireskein_view::synth::i2c_capture(40, 7));
    run_jobs(&mut s);
    let i2c = wireskein_view::protocols::protocol("i2c").unwrap();
    let roles: Vec<&str> = i2c.role_sets[0].iter().map(|r| r.name.as_str()).collect();
    assert_eq!(roles, ["scl", "sda"]);
    let bus = |pins: &[(&str, &str)], params: serde_json::Value| wireskein_view::protocols::ManualBus {
        protocol: "i2c".into(),
        pins: pins.iter().map(|(r, l)| (r.to_string(), l.to_string())).collect(),
        params: params.as_object().cloned().unwrap_or_default(),
    };
    // a role without its line, a line the recording has not: refused, nothing queued
    assert!(
        s.apply(Command::AddManualBus(bus(&[("scl", "scl")], serde_json::json!({}))))
            .is_err()
    );
    assert!(
        s.apply(Command::AddManualBus(bus(
            &[("scl", "scl"), ("sda", "nope")],
            serde_json::json!({})
        )))
        .is_err()
    );
    assert!(s.manual.is_empty());
    s.apply(Command::AddManualBus(bus(
        &[("scl", "scl"), ("sda", "sda")],
        serde_json::json!({"freq_hz": 100000.0}),
    )))
    .unwrap();
    run_jobs(&mut s);
    let a = s.analysis().unwrap();
    assert_eq!(a.origin, wireskein_view::analysis::Origin::Decode);
    assert_eq!(a.claims.len(), 1);
    assert!(a.claims[0].layers.iter().any(|l| l.len() == 40));
    // dropped: the automatic analysis again
    s.apply(Command::RemoveManualBus(0)).unwrap();
    run_jobs(&mut s);
    assert_eq!(s.analysis().unwrap().origin, wireskein_view::analysis::Origin::Analyze);
}

#[test]
fn views_resized_each_by_its_id() {
    let mut s = open(clock_and_glitch());
    s.apply(Command::AddView).unwrap();
    let second = s.focus;
    s.apply(Command::ResizeView { view: V, width: 500.0 }).unwrap();
    assert_eq!(s.focus, second);
    assert_eq!(s.view_by(V).unwrap().vp.width, 500.0);
    assert!(
        s.apply(Command::ResizeView {
            view: ViewId(99),
            width: 1.0
        })
        .is_err()
    );
}

#[cfg(feature = "native")]
#[test]
fn a_recordings_own_verdicts_shown_as_the_runs_sections() {
    // verify --mark's verify/verdicts.json (wireskein-format §5.8): OK / NG on the time axis from the file alone
    let p = std::env::temp_dir().join(format!("wireskein-view-verdicts-{}.wireskein", std::process::id()));
    wireskein_io::write::write(&p, &clock_and_glitch(), &[]).unwrap();
    let v = r#"{"format": "wireskein-verdicts/1", "by": "verify", "verdicts": [
        {"t": 6000, "end": 8000, "part": 0, "path": "t/b", "status": "ng",
         "checks": [{"check": "square", "status": "ng", "reason": "duty 0.3, want 0.5"}]},
        {"t": 1000, "end": 2000, "part": 0, "path": "t/a", "status": "ok", "checks": [{"check": "square", "status": "ok"}]},
        {"t": 0, "end": 10, "part": 3, "path": "elsewhere", "status": "ng", "checks": []}]}"#;
    wireskein_io::markers::put(&p, wireskein_io::markers::VERDICTS, v.as_bytes()).unwrap();
    let mut s = Session::new();
    s.apply(Command::OpenPath {
        path: p.to_string_lossy().into(),
        part: 0,
    })
    .unwrap();
    s.apply(Command::Resize { width: 1000.0 }).unwrap();
    assert!(s.sections_recorded());
    // this part's, in time order, their index the file's
    let on: Vec<(usize, String)> = s.run_sections().into_iter().map(|(i, x)| (i, x.path.clone())).collect();
    assert_eq!(on, [(1, "t/a".to_string()), (0, "t/b".to_string())]);
    s.apply(Command::Fit).unwrap();
    let sc = s.scene(V, 7.0).unwrap();
    assert_eq!(sc.sections.len(), 2);
    let tip = sc.sections.iter().find(|x| x.path == "t/b").unwrap().tip(s.lang);
    assert!(
        tip.contains("NG") && tip.contains("square: ng - duty 0.3, want 0.5"),
        "{tip}"
    );
    let marks = s.overview(800).unwrap().marks;
    assert_eq!(
        marks
            .iter()
            .filter(|m| m.kind == wireskein_view::overview::MarkKind::Ng)
            .count(),
        1
    );
    // the next NG: the view on it
    s.apply(Command::NextNg).unwrap();
    let vp = s.view().vp;
    assert!(vp.t0 <= 6000.0 && vp.t1() >= 8000.0 && vp.t1() < 9000.0, "{vp:?}");
    assert!(s.apply(Command::NextNg).is_err());
    // a run open on it: its results beside the recording's, by section and check
    use wireskein_view::run::{RunResult, RunStatus, RunView};
    let file = s.file_name().unwrap();
    let res = |path: &str, status: RunStatus, capture: Option<&str>| RunResult {
        path: path.into(),
        capture: capture.map(String::from),
        check: "square".into(),
        status,
        reason: String::new(),
    };
    s.run = Some(RunView {
        dir: "run".into(),
        captures: vec![file.clone()],
        results: vec![
            res("t/a", RunStatus::Ng, Some(&file)),
            res("t/b", RunStatus::Ng, Some(&file)),
            res("t/c", RunStatus::Ok, None),
            res("t/d", RunStatus::Ng, Some("another.wireskein")),
        ],
        sections: vec![],
        summary: String::new(),
        verified: true,
        error: None,
    });
    type Row = (String, String, Option<RunStatus>, Option<RunStatus>, bool);
    let cmp: Vec<Row> = s
        .run_vs_recorded()
        .into_iter()
        .map(|r| (r.path.clone(), r.check.clone(), r.run, r.recorded, r.differs()))
        .collect();
    let row = |p: &str, c: &str, a, b, d| (p.to_string(), c.to_string(), a, b, d);
    assert_eq!(
        cmp,
        [
            row("t/a", "square", Some(RunStatus::Ng), Some(RunStatus::Ok), true),
            row("t/b", "square", Some(RunStatus::Ng), Some(RunStatus::Ng), false),
            row("t/c", "square", Some(RunStatus::Ok), None, true),
            row("elsewhere", "", None, Some(RunStatus::Ng), true),
        ]
    );
    // a row clicked: the run has no section of it on this recording, so the recording's verdict is shown
    s.apply(Command::ShowCompared { path: "t/a".into() }).unwrap();
    let vp = s.view().vp;
    assert!(vp.t0 <= 1000.0 && vp.t1() >= 2000.0 && vp.t1() < 3000.0, "{vp:?}");
    // the run's own section on this recording when it has one
    s.run.as_mut().unwrap().sections = vec![wireskein_view::run::RunSection {
        path: "t/a".into(),
        file: Some(file.clone()),
        part: 0,
        window: Some((5000, 5500)),
        status: RunStatus::Ng,
        why: String::new(),
        checks: vec![],
    }];
    s.apply(Command::ShowCompared { path: "t/a".into() }).unwrap();
    let vp = s.view().vp;
    assert!(vp.t0 <= 5000.0 && vp.t1() >= 5500.0 && vp.t0 > 4000.0, "{vp:?}");
    // a verdict of a part the file has not, a path of none
    assert!(
        s.apply(Command::ShowCompared {
            path: "elsewhere".into()
        })
        .is_err()
    );
    assert!(s.apply(Command::ShowCompared { path: "nowhere".into() }).is_err());
    std::fs::remove_file(&p).ok();
}

#[cfg(feature = "native")]
#[test]
fn a_recordings_own_verdicts_listed_by_check() {
    // the table of verify/verdicts.json when no run is open: a check a row, NG only, a click on another part's
    let mut cap = clock_and_glitch();
    let mut p1 = cap.parts[0].clone();
    p1.part = 1;
    p1.tick0 = Some(20_000);
    cap.parts.push(p1);
    cap.n_parts = 2;
    let p = std::env::temp_dir().join(format!("wireskein-view-verdict-rows-{}.wireskein", std::process::id()));
    wireskein_io::write::write(&p, &cap, &[]).unwrap();
    let v = r#"{"format": "wireskein-verdicts/1", "by": "verify", "verdicts": [
        {"t": 6000, "end": 8000, "part": 0, "path": "t/b", "status": "ng",
         "checks": [{"check": "square", "status": "ng", "reason": "duty 0.3, want 0.5"},
                    {"check": "freq", "status": "ok"}]},
        {"t": 1000, "end": 2000, "part": 0, "path": "t/a", "status": "ok", "checks": [{"check": "square", "status": "ok"}]},
        {"t": 3000, "end": 4000, "part": 1, "path": "t/c", "status": "ng", "checks": []}]}"#;
    wireskein_io::markers::put(&p, wireskein_io::markers::VERDICTS, v.as_bytes()).unwrap();
    let mut s = Session::new();
    s.apply(Command::OpenPath {
        path: p.to_string_lossy().into(),
        part: 0,
    })
    .unwrap();
    s.apply(Command::Resize { width: 1000.0 }).unwrap();
    use wireskein_view::run::RunStatus;
    let rows = s.verdict_rows();
    let got: Vec<(usize, usize, bool, &str, &str, RunStatus)> = rows
        .iter()
        .map(|r| (r.section, r.part, r.here, r.path.as_str(), r.check.as_str(), r.status))
        .collect();
    assert_eq!(
        got,
        [
            (0, 0, true, "t/b", "square", RunStatus::Ng),
            (0, 0, true, "t/b", "freq", RunStatus::Ok),
            (1, 0, true, "t/a", "square", RunStatus::Ok),
            (2, 1, false, "t/c", "", RunStatus::Ng),
        ]
    );
    assert_eq!(rows[0].reason, "duty 0.3, want 0.5");
    assert_eq!(
        (rows[0].at.as_str(), rows[0].length.as_str()),
        ("6.0000 ms", "2.0000 ms")
    );
    // sorted by a column: time (by part, then tick), worst first, the longest first; ties in the file's order
    use wireskein_view::run::RunColumn;
    let by = |s: &mut Session, c: Option<RunColumn>, desc: bool| -> Vec<(usize, String)> {
        s.apply(Command::RunSort { column: c, desc }).unwrap();
        s.verdict_rows().into_iter().map(|r| (r.section, r.check)).collect()
    };
    let o = |v: &[(usize, &str)]| v.iter().map(|&(i, c)| (i, c.to_string())).collect::<Vec<_>>();
    assert_eq!(
        by(&mut s, Some(RunColumn::Time), false),
        o(&[(1, "square"), (0, "square"), (0, "freq"), (2, "")])
    );
    assert_eq!(
        by(&mut s, Some(RunColumn::Status), true),
        o(&[(0, "square"), (2, ""), (0, "freq"), (1, "square")])
    );
    assert_eq!(
        by(&mut s, Some(RunColumn::Length), true),
        o(&[(0, "square"), (0, "freq"), (1, "square"), (2, "")])
    );
    assert_eq!(
        by(&mut s, Some(RunColumn::Check), false),
        o(&[(2, ""), (0, "freq"), (0, "square"), (1, "square")])
    );
    assert_eq!(
        by(&mut s, None, false),
        o(&[(0, "square"), (0, "freq"), (1, "square"), (2, "")])
    );
    // its JSON as the web app sends it
    let c: Command = serde_json::from_str(r#"{"RunSort": {"column": "Time", "desc": true}}"#).unwrap();
    s.apply(c).unwrap();
    assert_eq!(s.run_sort, Some((RunColumn::Time, true)));
    // NG only (sorted still)
    s.apply(Command::RunNgOnly(true)).unwrap();
    let ng: Vec<(usize, String)> = s.verdict_rows().into_iter().map(|r| (r.section, r.check)).collect();
    assert_eq!(ng, [(2, String::new()), (0, "square".to_string())]);
    s.apply(Command::RunSort {
        column: None,
        desc: false,
    })
    .unwrap();
    let ng: Vec<(usize, String)> = s.verdict_rows().into_iter().map(|r| (r.section, r.check)).collect();
    assert_eq!(ng, [(0, "square".to_string()), (2, String::new())]);
    // a click on this part's: the view on it
    s.apply(Command::ShowSection(0)).unwrap();
    let vp = s.view().vp;
    assert!(vp.t0 <= 6000.0 && vp.t1() >= 8000.0 && vp.t1() < 9000.0, "{vp:?}");
    // on the other part's: that part opened, the view on it
    s.apply(Command::ShowSection(2)).unwrap();
    assert_eq!(s.doc.as_ref().unwrap().part_number(), 1);
    let vp = s.view().vp;
    assert!(vp.t0 <= 3000.0 && vp.t1() >= 4000.0 && vp.t1() < 5000.0, "{vp:?}");
    assert_eq!(s.run_sections().len(), 1);
    assert!(s.verdict_rows().iter().all(|r| r.here == (r.part == 1)));
    assert!(s.apply(Command::ShowSection(9)).is_err());
    std::fs::remove_file(&p).ok();
}

#[cfg(feature = "native")] // a run is read from its directory on disk
#[test]
fn a_test_run_opened_with_its_results_and_sections() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/data/i2c_bench/x035_100k");
    let mut s = Session::new();
    s.apply(Command::OpenRun {
        path: format!("{dir}/run.json"),
        capture: None,
    })
    .unwrap();
    s.apply(Command::Resize { width: 1000.0 }).unwrap();
    // read and its capture open at once; verified by a job
    let run = s.run.as_ref().unwrap();
    assert_eq!(run.captures, ["c0001.wireskein"]);
    assert!(!run.verified && run.results.is_empty() && run.summary.is_empty());
    assert!(s.doc.is_some());
    let verify = |s: &Session| {
        s.jobs()
            .into_iter()
            .find(|j| j.kind == wireskein_view::job::JobKind::Verify)
    };
    assert_eq!(verify(&s).unwrap().state, wireskein_view::job::JobState::Pending);
    assert_eq!(s.run_progress(), Some(0.0));
    assert_eq!(s.run_sections_judged(), None);
    // opening the run's capture again (another of its captures) leaves the verification going
    s.apply(Command::OpenRunCapture(0)).unwrap();
    assert_eq!(verify(&s).unwrap().state, wireskein_view::job::JobState::Pending);
    // a frontend with threads: taken, run, given back
    while let Some(mut j) = s.take_job() {
        j.run();
        s.finish_job(j);
    }
    assert_eq!(verify(&s).unwrap().state, wireskein_view::job::JobState::Done);
    let run = s.run.as_ref().unwrap();
    assert!(run.verified && run.error.is_none());
    assert_eq!(run.captures, ["c0001.wireskein"]);
    assert!(!run.results.is_empty());
    assert!(run.summary.contains("ok"), "{}", run.summary);
    let on: Vec<(usize, wireskein_view::run::RunSection)> =
        s.run_sections().into_iter().map(|(i, x)| (i, x.clone())).collect();
    assert!(!on.is_empty());
    // each section on this recording has its band in the scene, its status the worst of its results
    s.apply(Command::Fit).unwrap();
    let sc = s.scene(V, 7.0).unwrap();
    assert_eq!(sc.sections.len(), on.len());
    let ng = on
        .iter()
        .filter(|(_, x)| x.status == wireskein_view::run::RunStatus::Ng)
        .count();
    let marks = s.overview(800).unwrap().marks;
    let ng_marks = marks
        .iter()
        .filter(|m| m.kind == wireskein_view::overview::MarkKind::Ng)
        .count();
    assert_eq!(ng_marks, ng);
    // a section shown: the view on its window
    let (i, sec) = on.iter().find(|(_, x)| x.window.is_some()).unwrap();
    s.apply(Command::ShowSection(*i)).unwrap();
    let (a, b) = sec.window.unwrap();
    let vp = s.view().vp;
    assert!(vp.t0 <= a as f64 + 1.0 && vp.t1() >= b as f64 - 1.0, "{vp:?} {a} {b}");
    // a file opened from elsewhere leaves the run
    let other = std::env::temp_dir().join(format!("wireskein-view-run-{}.wireskein", std::process::id()));
    wireskein_io::write::write(&other, &clock_and_glitch(), &[]).unwrap();
    s.apply(Command::OpenPath {
        path: other.to_string_lossy().into(),
        part: 0,
    })
    .unwrap();
    assert!(s.run.is_none());
    assert!(s.run_sections().is_empty());

    // a verification still running when the run is let go is cancelled, and its result goes nowhere
    s.apply(Command::OpenRun {
        path: dir.into(),
        capture: Some(0),
    })
    .unwrap();
    assert!(!s.run.as_ref().unwrap().verified);
    s.apply(Command::CloseRun).unwrap();
    assert_eq!(verify(&s).unwrap().state, wireskein_view::job::JobState::Cancelled);
    assert!(s.run.is_none());
    // stepped in the frame as the other jobs (a frontend without threads), the same run
    s.apply(Command::OpenRun {
        path: dir.into(),
        capture: None,
    })
    .unwrap();
    run_jobs(&mut s);
    let r = s.run.as_ref().unwrap();
    assert!(r.verified);
    assert_eq!(
        r.sections.len(),
        wireskein_view::run::RunView::open(std::path::Path::new(dir))
            .unwrap()
            .sections
            .len()
    );
    // a run whose verification fails keeps its captures and says why
    let bad = std::env::temp_dir().join(format!("wireskein-view-badrun-{}", std::process::id()));
    std::fs::create_dir_all(&bad).unwrap();
    std::fs::copy(format!("{dir}/c0001.wireskein"), bad.join("c0001.wireskein")).unwrap();
    std::fs::write(
        bad.join("run.json"),
        r#"{"format": "wireskein-run/0", "captures": [{"file": "c0001.wireskein"}]}"#,
    )
    .unwrap();
    s.apply(Command::OpenRun {
        path: bad.to_string_lossy().into(),
        capture: None,
    })
    .unwrap();
    run_jobs(&mut s);
    let r = s.run.as_ref().unwrap();
    assert!(!r.verified && r.error.is_some(), "{r:?}");
    assert!(matches!(
        verify(&s).unwrap().state,
        wireskein_view::job::JobState::Failed(_)
    ));
    let _ = std::fs::remove_dir_all(&bad);
}

/// A run's verification moves a section at a time: run on a thread, its progress read meanwhile never goes back,
/// its count of sections judged ends at all of run.json's expected sections, and its run is `RunView::open`'s.
#[cfg(feature = "native")]
#[test]
fn a_runs_verification_reports_each_section() {
    use wireskein_view::job::{JobOutput, VerifyWork};
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/data/i2c_bench/v205_contract");
    let doc: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(format!("{dir}/run.json")).unwrap()).unwrap();
    let expected = doc["expect"].as_object().unwrap().len();
    assert!(expected > 2);
    let mut job = VerifyWork::job(std::path::Path::new(dir));
    let ctl = job.ctl.clone();
    assert_eq!((ctl.progress(), ctl.count()), (0.0, None));
    let t = std::thread::spawn(move || {
        job.run();
        job
    });
    let mut seen = vec![];
    while !t.is_finished() {
        seen.push((ctl.progress(), ctl.count()));
        std::thread::yield_now();
    }
    let job = t.join().unwrap();
    seen.push((ctl.progress(), ctl.count()));
    assert!(seen.windows(2).all(|w| w[0].0 <= w[1].0), "the progress went back");
    for (p, c) in &seen {
        if let Some((d, n)) = c {
            assert!(*d <= *n && *n == expected, "{d} of {n}");
            // judging is the first part of the progress
            assert!(
                *p <= wireskein_view::job::JUDGED + 1e-9 || *d == *n,
                "{p} at {d} of {n}"
            );
        }
    }
    assert_eq!(seen.last().unwrap(), &(1.0, Some((expected, expected))));
    let Some(JobOutput::Run { run, .. }) = job.output() else {
        panic!("no run")
    };
    let run = run.unwrap();
    let whole = wireskein_view::run::RunView::open(std::path::Path::new(dir)).unwrap();
    assert_eq!(run.results, whole.results);
    assert_eq!(run.sections, whole.sections);
    assert_eq!(run.summary, whole.summary);
    // cancelled while it judges: it stops at the next section and gives nothing
    let mut job = VerifyWork::job(std::path::Path::new(dir));
    let ctl = job.ctl.clone();
    let t = std::thread::spawn(move || {
        job.run();
        job
    });
    while ctl.count().is_none_or(|(d, _)| d < 1) && !t.is_finished() {
        std::thread::yield_now();
    }
    ctl.cancel();
    let job = t.join().unwrap();
    assert!(job.output().is_none());
}

#[test]
fn the_made_up_analysis_made_in_steps_as_at_once() {
    use wireskein_view::synth::{FakeAnalysis, fake_analysis, fake_track};
    let (n, ticks) = (10_000, 7_000_000);
    let whole = fake_analysis(n, ticks, Some("D1"));
    let mut b = FakeAnalysis::new(n, ticks, Some("D1"));
    let mut steps = 0;
    while b.step(777) {
        steps += 1;
        assert!(b.fraction() < 1.0);
    }
    assert_eq!(steps, n / 777);
    let stepped = b.finish();
    let (a, b) = (&whole.claims[0].layers[0], &stepped.claims[0].layers[0]);
    let track = fake_track("t", n, ticks);
    assert_eq!(a.len(), n);
    assert_eq!(b.len(), n);
    let key = |t: &wireskein_view::ann::Track| t.items().iter().map(|i| (i.s, i.e, i.status, i.id)).collect::<Vec<_>>();
    assert!(key(&a.track) == key(&track));
    assert!(key(&b.track) == key(&track));
    for i in (0..n).step_by(97) {
        assert_eq!(a.value(i), b.value(i));
        assert_eq!(b.track.text(i), track.text(i));
        assert_eq!(b.track.short(i), track.short(i));
        // the row says what the text says
        let v = b.value(i);
        let it = track.items()[i];
        assert_eq!((v["s"].as_i64(), v["e"].as_i64()), (Some(it.s), Some(it.e - 1)));
        let addr = format!("0x{:02x}", v["addr"].as_u64().unwrap());
        let text = track.text(i);
        assert!(text.contains(&addr), "{text} {v}");
        assert_eq!(text.starts_with('W'), v["rw"] == "write");
        assert_eq!(text.ends_with("NACK"), v["addr_ack"] == false);
        let hex: String = text.split(' ').skip(2).filter(|x| x.len() == 2).collect();
        assert_eq!(v["bytes"], hex.as_str());
    }
    assert_eq!(whole.claims[0].anchor.as_deref(), Some("D1"));
}

#[cfg(feature = "native")]
#[test]
fn the_channel_layout_kept_in_the_file_with_the_markers() {
    use wireskein_view::layout::{Radix, Rgba, RowKey};
    let dir = std::env::temp_dir().join(format!("wireskein-view-layout-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.wireskein");
    wireskein_io::write::write(&path, &clock_and_glitch(), &[]).unwrap();
    let open_path = |s: &mut Session| {
        s.apply(Command::OpenPath {
            path: path.to_string_lossy().into(),
            part: 0,
        })
        .unwrap();
    };
    let mut s = Session::new();
    open_path(&mut s);
    assert!(!s.layout_from_file());
    s.apply(Command::RenameChannel {
        key: "g".into(),
        name: Some("glitchy".into()),
    })
    .unwrap();
    s.apply(Command::SetChannelColor {
        key: "clk".into(),
        color: Rgba::rgb(1, 2, 3),
    })
    .unwrap();
    s.apply(Command::MoveRow {
        row: RowKey::Channel("g".into()),
        to: 0,
    })
    .unwrap();
    s.apply(Command::AddBus {
        name: "both".into(),
        lines: vec!["g".into(), "clk".into()],
        radix: Radix::Bin,
    })
    .unwrap();
    // written when the markers are (none placed: an empty list), the rest of the file as it was
    s.apply(Command::SaveMarkers).unwrap();
    let names = wireskein_io::markers::entries(&path, "").unwrap();
    let entry = names
        .iter()
        .find(|(n, _)| n == wireskein_io::markers::VIEW_LAYOUT)
        .expect("view/layout.json");
    let doc: serde_json::Value = serde_json::from_slice(&entry.1).unwrap();
    assert_eq!(doc["format"], "wireskein-view-layout/1");
    assert!(names.iter().any(|(n, _)| n == wireskein_io::markers::MARKERS));
    assert_eq!(wireskein_io::read(&path).unwrap().parts[0].lines.len(), 2);
    let want = s.layout.clone();
    // opened again, elsewhere: the file's layout first
    let mut r = Session::new();
    open_path(&mut r);
    assert!(r.layout_from_file());
    assert_eq!(r.layout, want);
    assert_eq!(r.layout.shown_name("g"), "glitchy");
    assert_eq!(r.layout.style("clk").unwrap().color, Rgba::rgb(1, 2, 3));
    // the file open opened again keeps the layout as the user left it, not the file's
    r.apply(Command::RenameChannel {
        key: "g".into(),
        name: None,
    })
    .unwrap();
    open_path(&mut r);
    assert_eq!(r.layout.shown_name("g"), "g");
    // a file without one: a fresh layout (a frontend puts the user's settings over it)
    let other = dir.join("b.wireskein");
    wireskein_io::write::write(&other, &clock_and_glitch(), &[]).unwrap();
    r.apply(Command::OpenPath {
        path: other.to_string_lossy().into(),
        part: 0,
    })
    .unwrap();
    assert!(!r.layout_from_file());
    // an entry of a format this version does not know is left alone
    wireskein_io::markers::put(
        &other,
        "view/layout.json",
        br#"{"format": "wireskein-view-layout/9", "layout": 1}"#,
    )
    .unwrap();
    r.apply(Command::OpenPath {
        path: other.to_string_lossy().into(),
        part: 0,
    })
    .unwrap();
    assert!(!r.layout_from_file());
    assert_eq!(r.layout.shown_name("g"), "g");

    // the web: a file opened from its bytes gives its bytes back with the layout in them
    let mut w = Session::new();
    w.apply(Command::OpenBytes {
        name: "b.wireskein".into(),
        bytes: std::fs::read(&other).unwrap(),
        part: 0,
    })
    .unwrap();
    w.apply(Command::SetChannelHeight {
        key: "clk".into(),
        height: 77.0,
    })
    .unwrap();
    let Outcome::File { bytes, .. } = w.apply(Command::SaveMarkers).unwrap() else {
        panic!("a file to keep")
    };
    let mut x = Session::new();
    x.apply(Command::OpenBytes {
        name: "b.wireskein".into(),
        bytes: bytes.to_vec(),
        part: 0,
    })
    .unwrap();
    assert!(x.layout_from_file());
    assert_eq!(x.layout.style("clk").unwrap().height, 77.0);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A copy saved when the file holds another recording now (a capture written over it): the recording as it was
/// read, from memory, with the session's markers, never the markers put into the other recording.
#[cfg(feature = "native")]
#[test]
fn a_copy_over_another_recording_is_the_one_read() {
    use wireskein_view::session::{Answer, Reason};
    let dir = std::env::temp_dir().join(format!("wireskein-view-replaced-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.wireskein");
    let mut first = clock_and_glitch();
    first.id = Some("a".repeat(32));
    wireskein_io::write::write(&path, &first, &[]).unwrap();
    let mut s = Session::new();
    s.apply(Command::OpenPath {
        path: path.to_string_lossy().into(),
        part: 0,
    })
    .unwrap();
    s.apply(Command::AddMarker {
        t: Some(5000),
        name: Some("mine".into()),
    })
    .unwrap();
    // another recording written over the file (a new capture: another id, other edges)
    let mut other = clock_and_glitch();
    other.id = Some("b".repeat(32));
    for l in &mut other.parts[0].lines {
        l.edges.retain(|&e| e % 3 != 0);
    }
    wireskein_io::write::write(&path, &other, &[]).unwrap();
    let theirs = std::fs::read(&path).unwrap();
    s.apply(Command::SaveMarkers).unwrap();
    assert_eq!(s.confirm().unwrap().reason, Reason::Changed);
    let copy = dir.join("a-copy.wireskein");
    s.apply(Command::Unsaved(Answer::SaveCopy {
        path: Some(copy.to_string_lossy().into()),
    }))
    .unwrap();
    assert_eq!(
        std::fs::read(&path).unwrap(),
        theirs,
        "the other recording left as it is"
    );
    let got = wireskein_io::read(&copy).unwrap();
    for (g, w) in got.parts[0].lines.iter().zip(&first.parts[0].lines) {
        assert_eq!(
            (g.name.as_str(), &g.edges),
            (w.name.as_str(), &w.edges),
            "the recording read, not the other"
        );
    }
    let m = wireskein_io::markers::markers(&copy).unwrap();
    assert_eq!(m.len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_recording_cut_down_to_the_selection() {
    let mut s = open(clock_and_glitch());
    s.apply(Command::AddMarker {
        t: Some(5001),
        name: Some("in".into()),
    })
    .unwrap();
    s.apply(Command::AddMarker {
        t: Some(9000),
        name: Some("out".into()),
    })
    .unwrap();
    assert!(s.apply(Command::CropToRange).is_err(), "no range selected");
    assert!(s.confirm().is_none(), "refused without asking");
    s.apply(Command::SelectRange { t0: 6000, t1: 4000 }).unwrap();
    assert!(matches!(s.command_for("range.crop"), Some(Command::CropToRange)));
    // the capture open is held in memory and stays in the edits' journal: cut without a question
    s.apply(Command::CropToRange).unwrap();
    assert!(s.confirm().is_none());
    let d = s.doc.as_ref().unwrap();
    assert_eq!(d.n_ticks, 2000);
    assert!(d.title.ends_with("[cut]"), "{}", d.title);
    let g = d.io_lines.iter().find(|l| l.name == "g").unwrap();
    assert_eq!((g.initial, g.edges.clone()), (0, vec![1000, 1002]));
    let marks: Vec<(String, Tick)> = d.markers.iter().map(|m| (m.name.clone(), m.t)).collect();
    assert_eq!(marks, vec![("in".to_string(), 1001)]);
    // a recording of its own in memory: to be saved as a capture's
    assert!(s.unsaved().unwrap().capture);
}

#[test]
fn a_cut_carries_what_the_recording_holds() {
    use wireskein_io::markers::{ANNOTATIONS, MARKERS, VIEW_HINTS};
    // a WireSkein file held as bytes with markers, annotation rows, a note and hints
    let extras: Vec<(String, Vec<u8>)> = vec![
        (
            MARKERS.into(),
            br#"{"format":"wireskein-markers/1","markers":[{"t":2000,"label":"early"},{"t":5000,"label":"mid","note":"n"},{"t":4500,"end":6000,"label":"span"}]}"#.to_vec(),
        ),
        (
            ANNOTATIONS.into(),
            br#"{"format":"wireskein-annotations/1","rows":[{"name":"r","items":[{"s":1000,"e":1100,"text":"a"},{"s":4900,"e":5100,"text":"b"},{"s":3900,"e":4100,"text":"across"}],"part":0}]}"#.to_vec(),
        ),
        ("notes/0001.json".into(), br#"{"time":"2026-12-08T00:00:00Z","content":"kept"}"#.to_vec()),
        (
            VIEW_HINTS.into(),
            br#"{"format":"wireskein-view-hints/1","hints":{"reject":[{"protocol":"uart","lines":["g"]}]}}"#.to_vec(),
        ),
    ];
    let mut out = std::io::Cursor::new(Vec::new());
    wireskein_io::write::write_wireskein_to(&mut out, &clock_and_glitch(), &extras).unwrap();
    let doc = Document::from_bytes("rec.wireskein", Arc::new(out.into_inner()), 0).unwrap();
    let mut s = Session::new();
    s.open(doc);
    assert!(!s.hints.is_empty());
    // nothing to delete before the start, or with no cursor or range
    assert!(s.cut_at(true).is_none());
    assert!(s.apply(Command::DeleteBefore).is_err());
    s.apply(Command::SetCursor {
        which: Cursor::A,
        t: 4000,
    })
    .unwrap();
    assert!(matches!(
        s.command_for("range.delete_before"),
        Some(Command::DeleteBefore)
    ));
    s.apply(Command::DeleteBefore).unwrap();
    let d = s.doc.as_ref().unwrap();
    assert_eq!(d.n_ticks, 6000);
    let marks: Vec<(String, Tick, Option<Tick>)> = d.markers.iter().map(|m| (m.name.clone(), m.t, m.end)).collect();
    assert_eq!(
        marks,
        vec![("span".into(), 500, Some(2000)), ("mid".into(), 1000, None)]
    );
    assert_eq!(d.markers.iter().find(|m| m.name == "mid").unwrap().note, "n");
    assert_eq!(d.notes.len(), 1);
    assert_eq!(d.notes[0].text, "kept");
    let ann = d
        .carried
        .iter()
        .find(|(n, _)| n == ANNOTATIONS)
        .expect("the annotations carried");
    let ann = String::from_utf8_lossy(&ann.1);
    assert!(
        ann.contains(r#"{"s":900,"e":1100,"text":"b"}"#) && !ann.contains("across"),
        "{ann}"
    );
    assert!(d.carried.iter().any(|(n, _)| n == "notes/0001.json"));
    assert!(!d.carried.iter().any(|(n, _)| n == MARKERS || n == VIEW_HINTS));
    assert!(!s.hints.is_empty(), "the hints kept");
    assert!(s.unsaved().unwrap().capture);

    // after: from the selection's end; the recording cut before carries on what it was given
    s.apply(Command::SelectRange { t0: 1500, t1: 500 }).unwrap();
    s.apply(Command::DeleteAfter).unwrap();
    let d = s.doc.as_ref().unwrap();
    assert_eq!(d.n_ticks, 1500);
    let marks: Vec<(String, Tick, Option<Tick>)> = d.markers.iter().map(|m| (m.name.clone(), m.t, m.end)).collect();
    assert_eq!(
        marks,
        vec![("span".into(), 500, Some(1500)), ("mid".into(), 1000, None)]
    );
    let ann = d.carried.iter().find(|(n, _)| n == ANNOTATIONS).unwrap();
    assert!(String::from_utf8_lossy(&ann.1).contains(r#""s":900,"e":1100"#));
    // its range written out carries them too
    s.apply(Command::SelectRange { t0: 0, t1: 1500 }).unwrap();
    let (_, bytes) = s.range_bytes(None).unwrap();
    let names = wireskein_io::wsk::names(&bytes).unwrap();
    for n in [MARKERS, ANNOTATIONS, VIEW_HINTS, "notes/0001.json"] {
        assert!(names.iter().any(|x| x == n), "{n} in {names:?}");
    }
    // saved as a capture is: with what it carries
    let dir = std::env::temp_dir().join(format!("wireskein-view-cut-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("cut.wireskein");
    s.apply(Command::Capture(wireskein_view::capture::CaptureCmd::Save {
        path: path.to_string_lossy().into(),
    }))
    .unwrap();
    let names: Vec<String> = wireskein_io::markers::extras(&path)
        .unwrap()
        .into_iter()
        .map(|(n, _)| n)
        .collect();
    for n in [MARKERS, ANNOTATIONS, VIEW_HINTS, "notes/0001.json"] {
        assert!(names.iter().any(|x| x == n), "{n} in {names:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
    // at the very end there is nothing after
    s.apply(Command::ClearRange).unwrap();
    s.apply(Command::SetCursor {
        which: Cursor::A,
        t: 1500,
    })
    .unwrap();
    assert!(s.cut_at(false).is_none());
    // what the view shows: none to cut when it shows the whole; a part of it kept
    s.apply(Command::Resize { width: 1000.0 }).unwrap();
    s.apply(Command::Fit).unwrap();
    assert!(s.view_range().is_none());
    s.apply(Command::SelectRange { t0: 200, t1: 700 }).unwrap();
    s.apply(Command::ZoomToRange).unwrap();
    let (a, b) = s.view_range().unwrap();
    assert!(a <= 200 && b >= 700 && b - a < 1500, "{a} {b}");
    s.apply(Command::CropToView).unwrap();
    assert_eq!(s.doc.as_ref().unwrap().n_ticks, b - a);
}

#[test]
fn the_lines_as_csv_a_row_a_change() {
    // clk changes every 10 ticks, g at 3000 (1 MHz)
    let mut s = open(clock_and_glitch());
    run_jobs(&mut s);
    s.apply(Command::SelectRange { t0: 2995, t1: 3021 }).unwrap();
    let Outcome::Text { name, mime, text } = s.apply(Command::ExportCsv).unwrap() else {
        panic!("text")
    };
    assert!(name.ends_with("-2995-3021.csv") && mime == "text/csv", "{name}");
    assert_eq!(
        text,
        "time_s,tick,clk,g\n0.002995000000,2995,1,0\n0.003000000000,3000,0,1\n0.003010000000,3010,1,1\n\
         0.003020000000,3020,0,1\n"
    );
    // the names shown, hidden lines left out; the palette's id
    s.apply(Command::RenameChannel {
        key: "g".into(),
        name: Some("gate".into()),
    })
    .unwrap();
    s.apply(Command::HideChannel {
        key: "clk".into(),
        hidden: true,
    })
    .unwrap();
    let Outcome::Text { text, .. } = s.apply(Command::ExportCsv).unwrap() else {
        panic!("text")
    };
    assert!(
        text.starts_with("time_s,tick,gate\n0.002995000000,2995,0\n0.003000000000,3000,1\n"),
        "{text}"
    );
    assert_eq!(s.command_for("export.csv"), Some(Command::ExportCsv));
    // a row every 10 µs: each line's level there
    s.apply(Command::SetCsvEvery { every: "10us".into() }).unwrap();
    assert_eq!(s.csv_every, Some(1e-5));
    let Outcome::Text { text, .. } = s.apply(Command::ExportCsv).unwrap() else {
        panic!("text")
    };
    assert_eq!(
        text,
        "time_s,tick,gate\n0.002995000000,2995,0\n0.003005000000,3005,1\n0.003015000000,3015,1\n"
    );
    // shorter than a tick: refused when written; nonsense refused when typed; empty: where it changes again
    s.apply(Command::SetCsvEvery { every: "1ns".into() }).unwrap();
    assert!(s.apply(Command::ExportCsv).is_err());
    assert!(s.apply(Command::SetCsvEvery { every: "soon".into() }).is_err());
    s.apply(Command::SetCsvEvery { every: String::new() }).unwrap();
    assert_eq!(s.csv_every, None);
}

#[test]
fn an_analog_scale_dragged_wheeled_fitted_and_its_grid() {
    use wireskein_view::analog::{AnalogLine, grid, per_div};
    let cap = clock_and_glitch();
    let mut d = Document::from_capture(cap.clone(), "test", Source::Memory(Arc::new(cap)), 0, &[], &[]).unwrap();
    // 0 to 3 V over the first half, then 1 V
    let vals: Vec<f32> = (0..1000)
        .map(|k| if k < 500 { k as f32 * 0.006 } else { 1.0 })
        .collect();
    d.analog.push(AnalogLine::new("A0", "V", 0.0, 10.0, vals));
    let mut s = Session::new();
    s.open(d);
    s.apply(Command::Resize { width: 1000.0 }).unwrap();
    s.apply(Command::Fit).unwrap();
    let range = |s: &Session| s.layout.style("A0").unwrap().range;
    // the wheel about the foot: twice as fine, from its data's 0 .. 2.994
    s.apply(Command::ScaleAnalog {
        key: "A0".into(),
        zoom: 2.0,
        at: 0.0,
        pan: 0.0,
    })
    .unwrap();
    assert_eq!(range(&s), Some([0.0, 1.497]));
    // a drag up by half the lane: the waveform up, the scale down by half its span
    s.apply(Command::ScaleAnalog {
        key: "A0".into(),
        zoom: 1.0,
        at: 0.5,
        pan: 0.5,
    })
    .unwrap();
    assert_eq!(range(&s), Some([-0.7485, 0.7485]));
    // fitted to the data in view: the second half only, 1 V with a tenth spare
    s.apply(Command::SelectRange { t0: 6000, t1: 9000 }).unwrap();
    s.apply(Command::ZoomToRange).unwrap();
    s.apply(Command::FitAnalog { key: "A0".into() }).unwrap();
    assert_eq!(range(&s), Some([0.9, 1.1]));
    // where an analog lane is, and the place in its scale
    let top: f32 = {
        let lanes = s.lanes();
        lanes
            .iter()
            .take_while(|l| !matches!(l.kind, LaneKind::Analog(_)))
            .map(|l| l.height)
            .sum()
    };
    let h = s
        .lanes()
        .iter()
        .find(|l| matches!(l.kind, LaneKind::Analog(_)))
        .unwrap()
        .height;
    let (key, at, px) = s.analog_at(top + h - 4.0).unwrap();
    assert_eq!((key.as_str(), at, px), ("A0", 0.0, h - 8.0));
    assert!(s.analog_at(0.0).is_none());
    // the grid: 1, 2 or 5 a division, two at least
    let (step, lines) = grid(0.0, 3.3, 80.0);
    assert_eq!(step, 1.0);
    assert_eq!(lines, [0.0, 1.0, 2.0, 3.0]);
    assert_eq!(grid(0.9, 1.1, 100.0).0, 0.05);
    assert_eq!(per_div(0.05, "V"), "50 mV/div");
    assert_eq!(per_div(2.0, "V"), "2 V/div");
    // a small range in its own prefix
    use wireskein_view::analog::scale_said;
    assert_eq!(scale_said((0.1, 3.29), 1.0, "V"), "1 V/div  0.10\u{2026}3.29 V");
    assert_eq!(
        scale_said((-0.001, 0.0123), 0.005, "A"),
        "5 mA/div  -1.00\u{2026}12.30 mA"
    );
    assert_eq!(scale_said((0.0, 0.0), 0.0, "A"), "0.00\u{2026}0.00 A");
    // a meter's: a resistance in its prefix, a temperature without one
    assert_eq!(
        scale_said((0.0, 2.2e6), 5e5, "Ohm"),
        "500 kOhm/div  0.00\u{2026}2.20 MOhm"
    );
    assert_eq!(scale_said((21.0, 21.5), 0.1, "°C"), "0.1 °C/div  21.00\u{2026}21.50 °C");
}

#[test]
fn the_analog_lines_as_csv_too() {
    // an analog line sampled every 4 ticks from tick 1 (0.5 V a sample): a row at each sample, the digital lines'
    // levels and its value held; its value at the range's start from the sample before
    let cap = clock_and_glitch();
    let mut d = Document::from_capture(cap.clone(), "test", Source::Memory(Arc::new(cap)), 0, &[], &[]).unwrap();
    let vals: Vec<f32> = (0..2500).map(|k| k as f32 * 0.5).collect();
    d.analog
        .push(wireskein_view::analog::AnalogLine::new("A0", "V", 1.0, 4.0, vals));
    let mut s = Session::new();
    s.open(d);
    s.apply(Command::Resize { width: 1000.0 }).unwrap();
    s.apply(Command::HideChannel {
        key: "clk".into(),
        hidden: true,
    })
    .unwrap();
    s.apply(Command::SelectRange { t0: 2995, t1: 3006 }).unwrap();
    let Outcome::Text { text, .. } = s.apply(Command::ExportCsv).unwrap() else {
        panic!("text")
    };
    assert_eq!(
        text,
        "time_s,tick,g,A0 (V)\n0.002995000000,2995,0,374.0\n0.002997000000,2997,0,374.5\n\
         0.003000000000,3000,1,374.5\n0.003001000000,3001,1,375.0\n0.003005000000,3005,1,375.5\n"
    );
}

#[test]
fn an_analog_lines_probe_and_offset() {
    // 0.5 V a sample, every 4 ticks from tick 1; a ×10 probe and 1 V on top: shown, measured and written so
    let cap = clock_and_glitch();
    let mut d = Document::from_capture(cap.clone(), "test", Source::Memory(Arc::new(cap)), 0, &[], &[]).unwrap();
    let vals: Vec<f32> = (0..2500).map(|k| k as f32 * 0.5).collect();
    d.analog
        .push(wireskein_view::analog::AnalogLine::new("A0", "V", 1.0, 4.0, vals));
    let mut s = Session::new();
    s.open(d);
    s.apply(Command::Resize { width: 1000.0 }).unwrap();
    s.apply(Command::SetAnalogRange {
        key: "A0".into(),
        range: "0..100".into(),
    })
    .unwrap();
    s.apply(Command::SetAnalogProbe {
        key: "A0".into(),
        probe: "x10".into(),
    })
    .unwrap();
    s.apply(Command::SetAnalogOffset {
        key: "A0".into(),
        offset: "+1".into(),
    })
    .unwrap();
    let st = s.layout.style("A0").unwrap();
    assert_eq!((st.probe, st.offset), (Some(10.0), Some(1.0)));
    // the scale set moved with them: the same part of the waveform in view
    assert_eq!(st.range, Some([1.0, 1001.0]));
    // kept in view/layout.json
    let j = serde_json::to_value(&s.layout).unwrap();
    let c = j["channels"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["key"] == "A0")
        .unwrap();
    assert_eq!((c["probe"].as_f64(), c["offset"].as_f64()), (Some(10.0), Some(1.0)));
    // shown
    s.apply(Command::SetAnalogRange {
        key: "A0".into(),
        range: String::new(),
    })
    .unwrap();
    s.apply(Command::Fit).unwrap();
    let sc = s.scene(V, 7.0).unwrap();
    let (min, max) = sc
        .lanes
        .iter()
        .find_map(|l| match &l.content {
            wireskein_view::scene::LaneContent::Analog { min, max, .. } => Some((*min, *max)),
            _ => None,
        })
        .unwrap();
    assert_eq!((min, max), (1.0, 12496.0));
    // written
    s.apply(Command::HideChannel {
        key: "clk".into(),
        hidden: true,
    })
    .unwrap();
    s.apply(Command::SelectRange { t0: 2995, t1: 3002 }).unwrap();
    let Outcome::Text { text, .. } = s.apply(Command::ExportCsv).unwrap() else {
        panic!("text")
    };
    assert_eq!(
        text,
        "time_s,tick,g,A0 (V)\n0.002995000000,2995,0,3741.0\n0.002997000000,2997,0,3746.0\n\
         0.003000000000,3000,1,3746.0\n0.003001000000,3001,1,3751.0\n"
    );
    // measured
    s.apply(Command::ClearRange).unwrap();
    s.apply(Command::Measure(wireskein_view::stats::MeasureCmd::On(true)))
        .unwrap();
    s.apply(Command::Measure(wireskein_view::stats::MeasureCmd::Scope(
        wireskein_view::stats::Scope::Whole,
    )))
    .unwrap();
    let max = |s: &Session| {
        let v = s.measure_view();
        let a = v.lines.iter().find(|l| l.name == "A0").unwrap().clone();
        a.values.iter().find(|x| x.0 == "Max").map(|x| x.1.clone())
    };
    assert_eq!(max(&s).as_deref(), Some("12496.0000 V"));
    // a unit of its own (a current probe's): measured, written and kept in it
    s.apply(Command::SetAnalogUnit {
        key: "A0".into(),
        unit: " A ".into(),
    })
    .unwrap();
    assert_eq!(max(&s).as_deref(), Some("12496.0000 A"));
    assert_eq!(s.layout.style("A0").unwrap().unit.as_deref(), Some("A"));
    let j = serde_json::to_value(&s.layout).unwrap();
    assert!(
        j["channels"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["key"] == "A0" && c["unit"] == "A")
    );
    s.apply(Command::SelectRange { t0: 2995, t1: 2996 }).unwrap();
    let Outcome::Text { text, .. } = s.apply(Command::ExportCsv).unwrap() else {
        panic!("text")
    };
    assert!(text.starts_with("time_s,tick,g,A0 (A)\n"), "{text}");
    s.apply(Command::ClearRange).unwrap();
    // refused: a space, a bracket, too long, a line not analog; its own unit typed or none: its own again
    for (key, u) in [("A0", "m A"), ("A0", "A)"), ("A0", "abcdefghijklmnopq"), ("g", "A")] {
        assert!(
            s.apply(Command::SetAnalogUnit {
                key: key.into(),
                unit: u.into()
            })
            .is_err(),
            "{u}"
        );
    }
    s.apply(Command::SetAnalogUnit {
        key: "A0".into(),
        unit: "V".into(),
    })
    .unwrap();
    assert_eq!(s.layout.style("A0").unwrap().unit, None);
    assert_eq!(max(&s).as_deref(), Some("12496.0000 V"));
    s.apply(Command::SetAnalogUnit {
        key: "A0".into(),
        unit: "mA".into(),
    })
    .unwrap();
    s.apply(Command::SetAnalogUnit {
        key: "A0".into(),
        unit: String::new(),
    })
    .unwrap();
    assert_eq!(max(&s).as_deref(), Some("12496.0000 V"));
    // refused: 0, words; empty: as the samples are
    assert!(
        s.apply(Command::SetAnalogProbe {
            key: "A0".into(),
            probe: "0".into()
        })
        .is_err()
    );
    assert!(
        s.apply(Command::SetAnalogOffset {
            key: "A0".into(),
            offset: "a lot".into()
        })
        .is_err()
    );
    assert!(
        s.apply(Command::SetAnalogProbe {
            key: "g".into(),
            probe: "10".into()
        })
        .is_err()
    );
    for c in [
        Command::SetAnalogProbe {
            key: "A0".into(),
            probe: String::new(),
        },
        Command::SetAnalogOffset {
            key: "A0".into(),
            offset: String::new(),
        },
    ] {
        s.apply(c).unwrap();
    }
    assert_eq!(max(&s).as_deref(), Some("1249.5000 V"));
}

#[test]
fn a_glitch_filter_hides_short_pulses_on_the_waveform_only() {
    // g: a pulse 3000-3100, a 2-tick glitch at 5000, a pulse 7000-7400 (1 MHz: a tick a microsecond)
    let mut s = open(clock_and_glitch());
    run_jobs(&mut s);
    let edges_of_g = |s: &mut Session| -> usize {
        let sc = s.scene(V, 7.0).unwrap();
        match &sc.lanes[1].content {
            LaneContent::Digital(v) => v.iter().filter(|g| matches!(g, Seg::Edge { .. })).count(),
            x => panic!("{x:?}"),
        }
    };
    s.apply(Command::ShowRange { t0: 2900.0, t1: 7500.0 }).unwrap();
    assert_eq!(edges_of_g(&mut s), 6);
    let set = |s: &mut Session, w: &str| {
        s.apply(Command::SetGlitchFilter {
            key: "g".into(),
            width: w.into(),
        })
    };
    assert!(set(&mut s, "fast").is_err());
    set(&mut s, "5us").unwrap();
    let d = s.doc.as_ref().unwrap();
    assert_eq!(s.glitch_ticks(d, 1), 5);
    assert_eq!(s.layout.style("g").unwrap().glitch_s, Some(5e-6));
    assert_eq!(edges_of_g(&mut s), 4, "the glitch at 5000 not drawn");
    // where it was hidden marked on g's lane (lane 1): one stretch at 5000, none before the filter
    let sc = s.scene(V, 7.0).unwrap();
    assert_eq!(sc.hidden.len(), 1, "{:?}", sc.hidden);
    let (li, x0, x1) = sc.hidden[0];
    let vp = sc.viewport;
    assert_eq!(li, 1);
    assert!((x0 - vp.x_of(5000.0)).abs() < 0.5 && x1 >= x0 + 1.0, "{:?}", sc.hidden);
    // the data as it is
    let g = &s.doc.as_ref().unwrap().io_lines[1];
    assert_eq!(g.edges.len(), 6);
    // wider than the pulse at 3000 (100 ticks): that one goes too; empty: off
    set(&mut s, "150us").unwrap();
    assert_eq!(edges_of_g(&mut s), 2);
    let sc = s.scene(V, 7.0).unwrap();
    assert_eq!(sc.hidden.len(), 2, "the pulse at 3000 and the glitch: {:?}", sc.hidden);
    set(&mut s, "").unwrap();
    assert_eq!(edges_of_g(&mut s), 6);
    assert!(s.scene(V, 7.0).unwrap().hidden.is_empty());
    // kept with the layout (view/layout.json) only when set
    let v = serde_json::to_value(&s.layout).unwrap();
    assert!(v["channels"][1].get("glitch_s").is_none());
}

#[test]
fn a_button_zooms_about_the_left_edge_and_a_key_about_the_pointer() {
    let mut s = open(clock_and_glitch());
    s.apply(Command::ShowRange { t0: 4000.0, t1: 6000.0 }).unwrap();
    let left = s.view().vp.t0;
    let tpp = s.view().vp.tpp;
    // the pointer was over the waveform last (nothing took it away): a button's zoom keeps the left edge all the same
    s.apply(Command::Hover {
        t: 5500.0,
        line: Some(0),
    })
    .unwrap();
    s.apply(Command::ZoomIn).unwrap();
    assert!((s.view().vp.t0 - left).abs() < 1e-6, "{} {left}", s.view().vp.t0);
    assert!((s.view().vp.tpp - tpp / 2.0).abs() < 1e-9);
    s.apply(Command::ZoomOut).unwrap();
    assert!((s.view().vp.t0 - left).abs() < 1e-6 && (s.view().vp.tpp - tpp).abs() < 1e-9);
    // by its id (the ribbon, the menus, the palette): the same command
    assert_eq!(s.command_for("view.zoom_in"), Some(Command::ZoomIn));
    // by its key with the pointer over the waveform: about the pointer, as the wheel's
    let key = wireskein_view::KeyChord::parse("=").unwrap();
    let x = s.view().vp.x_of(5500.0);
    assert_eq!(s.command_for_key(&key), Some(Command::ZoomAt { x, factor: 2.0 }));
    s.apply(s.command_for_key(&key).unwrap()).unwrap();
    assert!((s.view().vp.x_of(5500.0) - x).abs() < 0.01);
    // the pointer gone from the waveform: the key's zoom is the button's
    s.apply(Command::HoverEnd).unwrap();
    assert_eq!(s.command_for_key(&key), Some(Command::ZoomIn));
    let key = wireskein_view::KeyChord::parse("-").unwrap();
    assert_eq!(s.command_for_key(&key), Some(Command::ZoomOut));
}

#[test]
fn a_list_is_copied_as_it_is_shown_and_its_chosen_row_is_seen_at_any_zoom() {
    let mut s = Session::new();
    let cap = wireskein_view::synth::i2c_capture(20, 3);
    let doc = Document::from_capture(cap.clone(), "i2c", Source::Memory(Arc::new(cap)), 0, &[], &[]).unwrap();
    s.open(doc);
    s.apply(Command::Resize { width: 1000.0 }).unwrap();
    while s.step_jobs(1 << 14) {}
    let a = s.analysis().expect("read");
    let claim = a.claims.iter().position(|c| c.protocol == "i2c").expect("an I2C bus");
    let layer = |n: &str| a.claims[claim].layers.iter().position(|l| l.name == n).unwrap();
    let (tx, words) = (layer("transactions"), layer("words"));
    s.apply(Command::ListShow {
        list: L,
        claim,
        layer: tx,
    })
    .unwrap();
    let cols = s.list_columns(L);
    let bytes = cols.iter().position(|c| c == "bytes").expect("bytes");
    // bytes follow the radix, and the table says that it matters
    assert!(s.list_in_radix(L));
    let hex = s.list_rows(L, 0, 1)[0].cells[bytes].clone();
    s.apply(Command::ListRadix {
        list: L,
        radix: Some(Radix::Dec),
    })
    .unwrap();
    let dec = s.list_rows(L, 0, 1)[0].cells[bytes].clone();
    let want: Vec<String> = hex
        .split(' ')
        .map(|h| u8::from_str_radix(h, 16).unwrap().to_string())
        .collect();
    assert_eq!(dec, want.join(" "));
    // copied: the headings, then the rows as shown
    let Outcome::Copy { text, said } = s.apply(Command::CopyTable { list: L }).unwrap() else {
        panic!()
    };
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), s.list_len(L) + 1);
    assert!(said.contains(&s.list_len(L).to_string()));
    let head: Vec<String> = cols
        .iter()
        .map(|c| wireskein_view::list::column_title(c, s.lang))
        .collect();
    assert_eq!(lines[0], head.join("\t"));
    assert_eq!(lines[1].split('\t').nth(bytes), Some(dec.as_str()));

    // the transaction chosen: seen with its words drawn (a frame on the bus's row), and as its own box
    let item = ItemRef {
        claim,
        layer: tx,
        row: 0,
    };
    let it = *s.analysis().unwrap().layer(claim, tx).unwrap().track.item(0);
    s.apply(Command::SelectItem { item, from: None }).unwrap();
    let mut look = |span: f64| {
        s.apply(Command::ShowRange {
            t0: it.s as f64 - span * 0.05,
            t1: it.s as f64 + span,
        })
        .unwrap();
        let sc = s.scene(V, 7.0).unwrap();
        let ch = sc.chosen.clone().expect("in view");
        let own = sc.lanes.iter().any(|l| match &l.content {
            LaneContent::Ann(b) => b.iter().any(|b| b.selected),
            _ => false,
        });
        assert!(ch.x1 >= ch.x0 + 2.0);
        for &i in &ch.lanes {
            assert!(matches!(sc.lanes[i].lane.kind, LaneKind::Ann { claim: c, .. } if c == claim));
        }
        (own, ch.lanes.len())
    };
    let len = (it.e - it.s) as f64;
    assert_eq!(look(len * 1.1), (false, 1), "its words are drawn: its row is framed");
    let (own, framed) = look(len * 25.0);
    assert!(own != (framed == 1), "its box, or a frame: {own} {framed}");
    // a word chosen has its own box there
    s.apply(Command::SelectItem {
        item: ItemRef {
            claim,
            layer: words,
            row: 0,
        },
        from: None,
    })
    .unwrap();
    // out of view: nothing
    s.apply(Command::ShowRange {
        t0: it.e as f64 + len * 5.0,
        t1: it.e as f64 + len * 6.0,
    })
    .unwrap();
    assert!(s.scene(V, 7.0).unwrap().chosen.is_none());
}

/// A file that is no recording is said so in the language of the screen, with its name, and the recording open stays.
#[test]
fn a_file_that_does_not_open_says_why() {
    let mut s = Session::new();
    s.apply(Command::OpenSynth { changes: 100, lines: 2 }).unwrap();
    s.apply(Command::SetLang(wireskein_view::text::Lang::Ja)).unwrap();
    let mut said = |name: &str, bytes: &[u8]| {
        let e = s
            .apply(Command::OpenBytes {
                name: name.into(),
                bytes: bytes.to_vec(),
                part: 0,
            })
            .unwrap_err();
        assert!(s.doc.is_some());
        e
    };
    assert_eq!(said("a.sr", b""), "a.sr を開けませんでした。ファイルが空です");
    assert!(said("a.sr", b"PK\x03\x04 cut").contains("途中で切れています"));
    assert!(said("photo.png", b"\x89PNG\r\n").contains("ではありません"));
    // one it knows, with something wrong in it: what, as its reader says it
    let vcd = b"$timescale 1 us $end $var wire 1 ! A $end $enddefinitions $end\n#5\n1!\n#3\n0!\n";
    assert_eq!(
        said("a.vcd", vcd),
        "a.vcd を開けませんでした。its time goes from 5 to 3"
    );
    #[cfg(feature = "native")]
    {
        let e = s
            .apply(Command::OpenPath {
                path: "/nowhere/gone.sr".into(),
                part: 0,
            })
            .unwrap_err();
        assert_eq!(e, "gone.sr を開けませんでした。ファイルがありません");
    }
}

/// A recording opened from another format's file (.sr, .vcd, .csv), which holds no marker and no note: a save makes
/// a WireSkein file of it, with them, and the recording comes from it from then on; the file it was opened from
/// stays as it is. Let go before that, it is asked about.
#[cfg(feature = "native")]
#[test]
fn another_format_s_file_is_saved_as_a_wireskein_file() {
    use wireskein_view::capture::CaptureCmd;
    use wireskein_view::command::UiAction;
    use wireskein_view::session::Answer;
    let dir = std::env::temp_dir().join(format!("wireskein-view-other-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mark = |s: &mut Session, t: Tick, name: &str| {
        s.apply(Command::AddMarker {
            t: Some(t),
            name: Some(name.into()),
        })
        .unwrap()
    };
    for ext in ["sr", "vcd", "csv"] {
        let from = dir.join(format!("計測.{ext}"));
        wireskein_io::write::write(&from, &clock_and_glitch(), &[]).unwrap();
        let was = std::fs::read(&from).unwrap();
        let mut s = Session::new();
        let open = |s: &mut Session, p: &std::path::Path| {
            s.apply(Command::OpenPath {
                path: p.to_string_lossy().into(),
                part: 0,
            })
            .unwrap();
        };
        open(&mut s, &from);
        assert!(s.unsaved().is_none(), "{ext}: nothing added");
        let lines = s.doc.as_ref().unwrap().lines.len();
        mark(&mut s, 5000, "glitch");
        s.apply(Command::AddNote {
            text: "looked at".into(),
        })
        .unwrap();
        s.apply(Command::AddNote { text: "a slip".into() }).unwrap();
        s.apply(Command::Undo).unwrap();
        s.apply(Command::SetChannelHeight {
            key: "clk".into(),
            height: 77.0,
        })
        .unwrap();
        let u = s.unsaved().unwrap();
        assert!(
            u.markers && u.notes && u.new_file && u.other_format && !u.capture,
            "{ext}"
        );

        // a save asks where; closed, it is asked about, and the answer needs a path that can hold them
        let ask = Outcome::Ui(UiAction::SaveRecording);
        assert_eq!(s.apply(Command::SaveMarkers).unwrap(), ask);
        assert_eq!(s.command_for("app.save"), Some(Command::Ui(UiAction::SaveRecording)));
        s.apply(Command::Close).unwrap();
        let save = |p: &std::path::Path| {
            Command::Unsaved(Answer::Save {
                path: Some(p.to_string_lossy().into()),
            })
        };
        assert!(s.apply(Command::Unsaved(Answer::Save { path: None })).is_err());
        assert!(
            s.apply(save(&dir.join("other.vcd"))).is_err(),
            "it would hold no marker"
        );
        assert!(s.confirm().is_some() && !dir.join("other.vcd").exists());
        s.apply(Command::Unsaved(Answer::Cancel)).unwrap();

        // saved: the recording is the WireSkein file's from then on
        let to = dir.join(format!("計測-{ext}.wireskein"));
        let to_same = Command::Capture(CaptureCmd::Save {
            path: from.to_string_lossy().into(),
        });
        assert!(s.apply(to_same).is_err(), "{ext}: not over the file it was opened from");
        s.apply(Command::Capture(CaptureCmd::Save {
            path: to.to_string_lossy().into(),
        }))
        .unwrap();
        assert!(s.unsaved().is_none(), "{ext}");
        let d = s.doc.as_ref().unwrap();
        assert!(d.in_wireskein() && !d.disk_changed(), "{ext}");
        assert_eq!(d.title, format!("計測-{ext}.wireskein"));
        assert_eq!(std::fs::read(&from).unwrap(), was, "{ext}: as it was");
        // the next ones go straight into it
        mark(&mut s, 6000, "two");
        assert_eq!(s.apply(Command::SaveMarkers).unwrap(), Outcome::None);
        s.apply(Command::AddNote { text: "after".into() }).unwrap();
        assert!(s.unsaved().is_none(), "{ext}");

        let mut r = Session::new();
        open(&mut r, &to);
        let d = r.doc.as_ref().unwrap();
        assert_eq!(d.lines.len(), lines, "{ext}");
        let names: Vec<_> = d.markers.iter().map(|m| (m.name.clone(), m.t)).collect();
        assert_eq!(
            names,
            [("glitch".to_string(), 5000), ("two".to_string(), 6000)],
            "{ext}"
        );
        let gone = wireskein_view::markers::withdrawn(&d.notes);
        let notes: Vec<_> = (d.notes.iter().zip(gone))
            .filter(|(n, gone)| !gone && n.withdraws().is_none())
            .map(|(n, _)| n.text.as_str())
            .collect();
        assert_eq!(notes, ["looked at", "after"], "{ext}");
        assert_eq!(r.layout.style("clk").unwrap().height, 77.0, "{ext}");

        // opened from its bytes (the web): the file made is given to the user, of no place yet, and is the
        // recording's from then on
        let mut w = Session::new();
        w.apply(Command::OpenBytes {
            name: format!("x.{ext}"),
            bytes: was.clone(),
            part: 0,
        })
        .unwrap();
        w.doc.as_mut().unwrap().origin = Some(format!("/files/x.{ext}"));
        mark(&mut w, 5000, "glitch");
        w.apply(Command::AddNoteAt {
            text: "looked at".into(),
            time: "2026-12-26T07:00:00+09:00".into(),
        })
        .unwrap();
        let u = w.unsaved().unwrap();
        assert!(u.markers && u.notes && u.other_format && !u.new_file, "{ext}");
        for n in 1..3 {
            let Outcome::File {
                name, bytes, origin, ..
            } = w.apply(Command::SaveMarkers).unwrap()
            else {
                panic!("a file to keep")
            };
            assert_eq!((name.as_str(), origin), ("x.wireskein", None), "{ext}");
            assert!(w.unsaved().is_none(), "{ext}");
            let d = Document::from_bytes(&name, bytes, 0).unwrap();
            assert_eq!(
                (d.lines.len(), d.markers.iter().count(), d.notes.len()),
                (lines, n, 1),
                "{ext}"
            );
            assert_eq!(d.capture_id, w.doc.as_ref().unwrap().capture_id, "{ext}");
            assert_eq!(d.capture_id.as_ref().unwrap().len(), 32);
            mark(&mut w, 7000, "more");
        }
    }

    // a capture in memory keeps notes too, and has them in its file; saved as another format, what that cannot hold
    // is still to save
    let mut s = open(clock_and_glitch());
    s.apply(Command::AddNote {
        text: "before the first save".into(),
    })
    .unwrap();
    mark(&mut s, 5000, "glitch");
    let saved = |s: &mut Session, name: &str| {
        let p = dir.join(name);
        s.apply(Command::Capture(CaptureCmd::Save {
            path: p.to_string_lossy().into(),
        }))
        .unwrap();
        p
    };
    saved(&mut s, "capture.sr");
    let u = s.unsaved().unwrap();
    assert!(!u.capture && u.markers && u.notes);
    let p = saved(&mut s, "capture.wireskein");
    assert!(s.unsaved().is_none());
    assert_eq!(wireskein_io::attach::notes(&p).unwrap().len(), 1);
    assert_eq!(wireskein_io::markers::markers(&p).unwrap().len(), 1);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A run's check of a protocol of one's own reads by the tables in use in the app, as they are when it is opened.
#[cfg(feature = "native")]
#[test]
fn a_runs_own_protocol_is_checked_by_the_tables_in_use() {
    // frames 0xA5, length, command, payload on a UART line (10 kBd, a tick of 1 us)
    let mut bits: Vec<u8> = vec![1; 1003];
    for k in 1..=12u8 {
        for b in [0xA5, 3, k, 0x10 + k, 0x55 ^ k, 0x3C] {
            let frame = 0x200 | (b as u16) << 1;
            bits.extend((0..10).flat_map(|i| [(frame >> i & 1) as u8; 100]));
        }
        bits.extend([1; 1507]);
    }
    let edges = (1..bits.len()).filter(|&i| bits[i] != bits[i - 1]);
    let rows: String = edges.map(|i| format!("{:.6},{}\n", i as f64 * 1e-6, bits[i])).collect();
    let end = format!("{:.6},1\n", bits.len() as f64 * 1e-6);
    let dir = std::env::temp_dir().join(format!("wireskein-view-ownrun-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("c1.csv"), format!("Time [s],TX\n0,1\n{rows}{end}")).unwrap();
    let mark = |ns: i64, text: &str| serde_json::json!({"host_ns": ns, "src": "marker", "text": text});
    let messages: Vec<serde_json::Value> = (1..=12).map(|k| serde_json::json!({"cmd": k})).collect();
    let run = serde_json::json!({
        "format": "wireskein-run/1", "meta": {},
        "log": [mark(1000, "# link"), mark(5000, "#")],
        "captures": [{"file": "c1.csv", "host_ns": 2000, "channels": ["TX"], "path": "link"}],
        "expect": {"link": {"checks": [{"kind": "protocol", "name": "my.link", "bus": "uart", "roles": {"data": "TX"},
                   "messages": messages, "checks_failed_max": 0, "baud": 10000}]}},
    });
    std::fs::write(dir.join("run.json"), run.to_string()).unwrap();
    let table = r#"format = "wireskein-protocol/1"
name = "my.link"
over = ["uart"]

[frame]
fields = [
    { name = "sof", equals = 0xA5 },
    { name = "len", max = 32 },
    { name = "cmd" },
    { name = "payload", size = "len", as = "hex" },
]
show = ["cmd", "payload"]
text = "cmd {cmd:#x} {payload|-}"
"#;
    let mut s = Session::new();
    let mut verified = |drafts: Vec<wireskein_view::hints::DefinitionFile>| {
        s.apply(Command::SetDrafts(drafts)).unwrap();
        s.apply(Command::OpenRun {
            path: dir.to_string_lossy().into(),
            capture: None,
        })
        .unwrap();
        run_jobs(&mut s);
        let r = s.run.as_ref().unwrap();
        assert!(r.verified, "{r:?}");
        r.results[0].clone()
    };
    let r = verified(vec![]);
    assert!(r.reason.contains("no protocol named"), "{r:?}");
    let r = verified(vec![wireskein_view::hints::DefinitionFile {
        path: "protocols/link.toml".into(),
        text: table.into(),
    }]);
    assert_eq!(r.status, wireskein_view::run::RunStatus::Ok, "{r:?}");
    let _ = std::fs::remove_dir_all(&dir);
}
