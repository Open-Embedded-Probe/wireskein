//! A second recording beside the main one (`compare`), driven through `apply` only: opened as the reference, aligned
//! (the files' alignment, the probe's clock, the wall clock, markers, by hand), its lanes under the main one's, the
//! pointer and the cursors across both.

use serde_json::json;
use std::sync::Arc;
use wireskein_view::command::{Command, Cursor, ViewId};
use wireskein_view::compare::AlignBy;
use wireskein_view::document::{Document, Source};
use wireskein_view::layout::LaneKind;
use wireskein_view::scene::LaneContent;
use wireskein_view::shapes::Seg;
use wireskein_view::{Session, Tick};

const V: ViewId = ViewId(1);

fn line(name: &str, edges: Vec<Tick>) -> wireskein_io::Line {
    wireskein_io::Line {
        name: name.into(),
        initial: 0,
        edges,
        step: 1,
        phase: 0,
        reduction: None,
        acquisition: Default::default(),
    }
}

/// A capture of `ticks` at `hz`, its part's meta `meta`.
fn capture(hz: i64, ticks: Tick, lines: Vec<wireskein_io::Line>, meta: serde_json::Value) -> wireskein_io::Capture {
    let part = wireskein_io::Part {
        part: 0,
        parts: None,
        ticks,
        tick0: Some(0),
        meta: meta.as_object().cloned().unwrap_or_default(),
        lines,
        events: vec![],
        analog: vec![],
        skipped: vec![],
    };
    wireskein_io::Capture {
        kind: wireskein_io::Kind::WireSkein,
        tick_hz: (hz, 1),
        id: Some(format!("{hz:032x}")),
        complete: true,
        lost: vec![],
        layout: "timeline".into(),
        n_parts: 1,
        meta: Default::default(),
        parts: vec![part],
    }
}

fn doc(cap: wireskein_io::Capture, title: &str) -> Document {
    Document::from_capture(cap.clone(), title, Source::Memory(Arc::new(cap)), 0, &[], &[]).unwrap()
}

fn bytes_of(cap: &wireskein_io::Capture) -> Vec<u8> {
    let mut out = std::io::Cursor::new(vec![]);
    wireskein_io::write::write_wireskein_to(&mut out, cap, &[]).unwrap();
    out.into_inner()
}

fn run_jobs(s: &mut Session) {
    while s.step_jobs(1 << 12) {}
}

/// The main recording: 1 MHz, 10 000 ticks, a clock of period 100 and a pulse at 5000..5040; tick 0 at the probe's
/// 5 s of boot 7, the host's wall clock read beside it.
fn main_cap() -> wireskein_io::Capture {
    let clk: Vec<Tick> = (1..200).map(|k| k * 50).collect();
    capture(
        1_000_000,
        10_000,
        vec![line("clk", clk), line("p", vec![5000, 5040])],
        json!({"start_ns": 5_000_000_000i64, "boot_id": 7,
               "probe": {"clock": {"before": {"uptime_ns": 4_000_000_000i64, "unix_ns": 1_000_000_000_000_000_000i64, "boot_id": 7}}}}),
    )
}

/// The reference: 2 MHz (twice the ticks), its tick 0 2 ms after the main's on the same clock; its pulse at its
/// tick 2000..2080 (the main's 3000..3040).
fn ref_cap(meta: serde_json::Value) -> wireskein_io::Capture {
    capture(
        1_999_999 + 1,
        20_000,
        vec![line("q", vec![2000, 2080]), line("r", vec![])],
        meta,
    )
}

fn same_clock() -> serde_json::Value {
    json!({"start_ns": 5_002_000_000i64, "boot_id": 7})
}

fn session() -> Session {
    let mut s = Session::new();
    // recordings held in memory, never asked about (not what is tested here)
    s.ask_unsaved = false;
    s.open(doc(main_cap(), "main.wireskein"));
    s.apply(Command::Resize { width: 1000.0 }).unwrap();
    run_jobs(&mut s);
    s.apply(Command::Fit).unwrap();
    s
}

fn open_ref(s: &mut Session, cap: &wireskein_io::Capture, name: &str) {
    s.apply(Command::OpenReferenceBytes {
        name: name.into(),
        bytes: bytes_of(cap),
    })
    .unwrap();
    run_jobs(s);
}

#[test]
fn a_reference_aligned_by_the_probe_clock_drawn_under_the_main_one() {
    let mut s = session();
    let main_lanes = s.scene(V, 7.0).unwrap().lanes.len();
    open_ref(&mut s, &ref_cap(same_clock()), "ref.wireskein");
    let r = s.reference.as_ref().unwrap();
    assert_eq!(r.by, AlignBy::Clock);
    // main tick = 2000 + 0.5 × reference tick
    assert!(
        (r.offset - 2000.0).abs() < 1e-6 && (r.scale - 0.5).abs() < 1e-12,
        "{} {}",
        r.offset,
        r.scale
    );
    assert_eq!(r.to_main(2000.0), 3000.0);
    // its header and two lines under the main lanes, on the same pixels
    let sc = s.scene(V, 7.0).unwrap();
    assert_eq!(sc.lanes.len(), main_lanes + 3);
    let (hd, q) = (&sc.lanes[main_lanes], &sc.lanes[main_lanes + 1]);
    assert_eq!(hd.lane.kind, LaneKind::RefHeader);
    assert!(hd.lane.label.contains("ref.wireskein"), "{}", hd.lane.label);
    assert_eq!(q.lane.kind, LaneKind::RefDigital(0));
    assert!(q.y >= hd.y + hd.lane.height);
    assert!((sc.height - (q.y + 2.0 * q.lane.height)).abs() < 1e-3);
    // the reference's pulse where the main one's ticks 3000..3040 are: 100 ticks a pixel, so pixel 30
    let LaneContent::Digital(segs) = &q.content else {
        panic!()
    };
    let high: Vec<(f32, f32)> = segs
        .iter()
        .filter_map(|g| match *g {
            Seg::Run { x0, x1, high: true } => Some((x0, x1)),
            _ => None,
        })
        .collect();
    let vp = sc.viewport;
    let at = vp.x_of(3000.0);
    assert!(
        high.iter().any(|&(a, b)| a <= at + 1.0 && b >= at - 1.0)
            || segs
                .iter()
                .any(|g| matches!(g, Seg::Edge { x } if (x - at).abs() < 1.5)),
        "{segs:?} at {at}"
    );
    // nothing drawn before its start (main tick 2000) on its lines
    let first = segs.iter().map(|g| match *g {
        Seg::Run { x0, .. } | Seg::Busy { x0, .. } | Seg::Unknown { x0, .. } => x0,
        Seg::Edge { x } => x,
    });
    assert!(first.fold(f32::MAX, f32::min) >= vp.x_of(2000.0) - 1.0);
}

#[test]
fn the_pointer_and_the_cursors_across_both() {
    let mut s = session();
    open_ref(&mut s, &ref_cap(same_clock()), "ref.wireskein");
    s.apply(Command::ShowRange { t0: 2900.0, t1: 3100.0 }).unwrap();
    let sc = s.scene(V, 7.0).unwrap();
    let q = sc
        .lanes
        .iter()
        .find(|l| l.lane.kind == LaneKind::RefDigital(0))
        .unwrap();
    // the pointer over the reference's line: HoverReference, its pulse on the main one's time
    let cmd = s.hover_at(3010.0, q.y + 2.0);
    assert_eq!(
        cmd,
        Command::HoverReference {
            t: 3010.0,
            line: Some(0)
        }
    );
    s.apply(cmd).unwrap();
    let p = s.hover_pulse().unwrap();
    assert!(p.reference && p.level == 1);
    assert_eq!((p.prev, p.next), (Some(3000), Some(3040)));
    // over the main one's pulse line: Hover, as before
    let pl = sc.lanes.iter().find(|l| l.lane.label == "p").unwrap();
    assert!(matches!(
        s.hover_at(3010.0, pl.y + 2.0),
        Command::Hover { line: Some(1), .. }
    ));
    // cursors snapped to the reference's edges (over its line), measured across both: Δt main ticks
    s.apply(Command::SetSnap(true)).unwrap();
    s.apply(Command::HoverReference {
        t: 3001.0,
        line: Some(0),
    })
    .unwrap();
    s.apply(Command::SetCursor {
        which: Cursor::A,
        t: 3001,
    })
    .unwrap();
    // B on the main one's pulse start (main tick 5000): over its line
    s.apply(Command::ShowRange { t0: 4900.0, t1: 5100.0 }).unwrap();
    s.apply(Command::Hover {
        t: 5001.0,
        line: Some(1),
    })
    .unwrap();
    s.apply(Command::SetCursor {
        which: Cursor::B,
        t: 5001,
    })
    .unwrap();
    assert_eq!(s.cursors, [Some(3000), Some(5000)]);
    let m = s.cursor_measure().unwrap();
    assert_eq!(m.dt, 2000);
    // the reference's lines between the cursors, in its ticks: the pulse's rise and fall (its 2000..6000)
    let rm = s.reference_measure().unwrap();
    assert_eq!((rm.a, rm.b), (2000, 6000));
    let q = rm.lines.iter().find(|l| l.line == 0).unwrap();
    assert_eq!((q.rising, q.falling), (1, 1));
}

#[test]
fn aligned_by_the_wall_clock_markers_the_files_and_by_hand() {
    let mut s = session();
    // another probe (another boot), the host's wall clock 1 ms after the main's tick 0
    let wall = json!({"start_ns": 9_000_000_000i64, "boot_id": 99,
        "probe": {"clock": {"before": {"uptime_ns": 9_000_000_000i64, "unix_ns": 1_000_000_001_001_000_000i64, "boot_id": 99}}}});
    open_ref(&mut s, &ref_cap(wall), "b.wireskein");
    let r = s.reference.as_ref().unwrap();
    assert_eq!(r.by, AlignBy::Wall);
    // the main's wall clock at its tick 0: unix + (5 s - 4 s) = +1 s; the reference's: +1.001 s
    assert!((r.offset - 1000.0).abs() < 1e-6, "{}", r.offset);
    // the clock refused: not the same boot
    assert!(s.apply(Command::AlignReference(AlignBy::Clock)).is_err());
    assert_eq!(s.reference.as_ref().unwrap().by, AlignBy::Wall);
    // by hand: its tick 0 at 0.5 ms of the main
    s.apply(Command::AlignReference(AlignBy::Offset { seconds: 0.0005 }))
        .unwrap();
    let r = s.reference.as_ref().unwrap();
    assert!((r.offset - 500.0).abs() < 1e-9);
    assert!(
        s.scene(V, 7.0)
            .unwrap()
            .lanes
            .iter()
            .any(|l| l.lane.label.contains("by hand"))
    );
    // by markers: one in each on the pulse's rise
    s.apply(Command::AddMarker {
        t: Some(5000),
        name: Some("rise".into()),
    })
    .unwrap();
    let main_m = s.doc.as_ref().unwrap().markers.iter().next().unwrap().id;
    s.apply(Command::CloseReference).unwrap();
    assert!(s.reference.is_none());
    // a reference with no clock, a marker "rise" at its tick 2000 in its file: aligned by the label both have
    let mut nothing = ref_cap(json!({}));
    nothing.id = Some("ab".repeat(16));
    let path = std::env::temp_dir().join(format!("wireskein-view-cmp-{}.wireskein", std::process::id()));
    wireskein_io::write::write(&path, &nothing, &[]).unwrap();
    let rise = wireskein_io::j::J::parse(r#"{"t": 2000, "label": "rise"}"#).unwrap();
    wireskein_io::markers::set_markers(&path, &[rise]).unwrap();
    s.apply(Command::OpenReferenceBytes {
        name: "c.wireskein".into(),
        bytes: std::fs::read(&path).unwrap(),
    })
    .unwrap();
    let r = s.reference.as_ref().unwrap();
    let ref_m = r.doc.markers.iter().next().unwrap().id;
    assert_eq!(
        r.by,
        AlignBy::Markers {
            main: main_m,
            reference: ref_m
        }
    );
    // main 5000 = offset + 0.5 × 2000
    assert!((r.offset - 4000.0).abs() < 1e-9, "{}", r.offset);
    // the same pair asked by hand after an offset
    s.apply(Command::AlignReference(AlignBy::Offset { seconds: 0.0 }))
        .unwrap();
    s.apply(Command::AlignReference(AlignBy::Markers {
        main: main_m,
        reference: ref_m,
    }))
    .unwrap();
    assert!((s.reference.as_ref().unwrap().offset - 4000.0).abs() < 1e-9);
    // the files' alignment: the reference says its tick t is the main's 123 + 0.5 t
    let mut aligned = ref_cap(json!({}));
    aligned.id = Some("cd".repeat(16));
    wireskein_io::write::write(&path, &aligned, &[]).unwrap();
    let doc_a = json!({"format": "wireskein-alignment/1", "files": {"main.wireskein": {
        "capture_id": format!("{:032x}", 1_000_000), "offset_ticks": 123, "scale": 0.5}}});
    wireskein_io::markers::put(&path, "attach/alignment.json", doc_a.to_string().as_bytes()).unwrap();
    s.apply(Command::OpenReferenceBytes {
        name: "d.wireskein".into(),
        bytes: std::fs::read(&path).unwrap(),
    })
    .unwrap();
    let r = s.reference.as_ref().unwrap();
    assert_eq!(r.by, AlignBy::File);
    assert!((r.offset - 123.0).abs() < 1e-9 && (r.scale - 0.5).abs() < 1e-12);
    let _ = std::fs::remove_file(&path);
}

#[test]
fn the_reference_kept_and_aligned_again_when_the_main_one_changes() {
    let mut s = session();
    open_ref(&mut s, &ref_cap(same_clock()), "ref.wireskein");
    let g = s.reference.as_ref().unwrap().doc.generation;
    // its summaries are jobs of their own: another main recording opened does not cancel them
    s.apply(Command::OpenReferenceBytes {
        name: "ref.wireskein".into(),
        bytes: bytes_of(&ref_cap(same_clock())),
    })
    .unwrap();
    let g2 = s.reference.as_ref().unwrap().doc.generation;
    assert_ne!(g, g2);
    s.open(doc(main_cap(), "main2.wireskein"));
    run_jobs(&mut s);
    let r = s.reference.as_ref().unwrap();
    assert_eq!(r.by, AlignBy::Clock);
    assert!((r.doc.summary_progress() - 1.0).abs() < 1e-9);
    // a main without a clock: aligned as both allow (none: no offset)
    let mut bare = main_cap();
    bare.parts[0].meta.clear();
    s.open(doc(bare, "bare.wireskein"));
    assert_eq!(s.reference.as_ref().unwrap().by, AlignBy::Offset { seconds: 0.0 });
    // closing the main recording closes the reference
    s.apply(Command::Close).unwrap();
    assert!(s.reference.is_none());
    assert!(s.apply(Command::CloseReference).is_err());
    // no main: no reference
    assert!(
        s.apply(Command::OpenReferenceBytes {
            name: "x".into(),
            bytes: bytes_of(&ref_cap(json!({})))
        })
        .is_err()
    );
    // the catalogue's commands
    assert_eq!(s.command_for("reference.close"), Some(Command::CloseReference));
    assert!(s.command_for("reference.open").is_some());
}

/// The reference of the differences' tests: 2 MHz, its tick 0 at the main's 2000 (the probe's clock), so it covers
/// the main's 2000..10000. Its clk is the main's a main tick late (in the tolerance), a period left out at
/// 6000..6050 and a glitch of 2 main ticks at 7020; its p the main's pulse 5000..5040 ending at 5020; a line r
/// the main has not.
fn diff_ref() -> wireskein_io::Capture {
    let to_ref = |m: Tick| (m - 2000) * 2;
    let mut clk: Vec<Tick> = (40..200)
        .map(|k| k * 50)
        .filter(|&m| m != 6000 && m != 6050)
        .map(|m| to_ref(m) + 2)
        .collect();
    clk.extend([to_ref(7020), to_ref(7022)]);
    clk.sort();
    let mut c = line("clk", clk);
    // the main's clk is high just before 2000 (39 changes)
    c.initial = 1;
    capture(
        2_000_000,
        20_000,
        vec![c, line("p", vec![to_ref(5000), to_ref(5020)]), line("r", vec![100])],
        same_clock(),
    )
}

/// The differences as a reading of both lines at every half tick of the main recording would find them: the
/// stretches [a, b) where the levels differ, longer than `tol`, cut to `span`, widened to whole ticks.
fn oracle(
    main: &wireskein_io::Line,
    r: &wireskein_io::Line,
    to_ref: impl Fn(f64) -> f64,
    span: (f64, f64),
    tol: f64,
) -> Vec<(Tick, Tick)> {
    let level =
        |l: &wireskein_io::Line, t: f64| l.initial ^ (l.edges.iter().filter(|&&e| e as f64 <= t).count() & 1) as u8;
    let mut out = vec![];
    let mut since: Option<f64> = None;
    let mut g = span.0;
    while g < span.1 {
        let differ = level(main, g) != level(r, to_ref(g));
        match (differ, since) {
            (true, None) => since = Some(g),
            (false, Some(a)) => {
                if g - a > tol {
                    out.push((a.floor() as Tick, g.ceil() as Tick));
                }
                since = None;
            }
            _ => {}
        }
        g += 0.5;
    }
    if let Some(a) = since
        && span.1 - a > tol
    {
        out.push((a.floor() as Tick, span.1.ceil() as Tick));
    }
    out
}

#[test]
fn the_differences_of_the_two_found_stepped_through_and_on_the_overview() {
    use wireskein_view::compare::{DiffWork, Differences};
    use wireskein_view::overview::MarkKind;
    let mut s = session();
    assert!(s.differences.is_none());
    open_ref(&mut s, &diff_ref(), "ref.wireskein");
    // found by a job once the reference is open: the lines of one name in both, where both were taken
    let d = s.differences.clone().expect("differences found");
    assert_eq!(d.lines, ["clk", "p"]);
    assert_eq!(d.span, Some((2000, 10000)));
    // 3 samples of the coarser rate (1 MHz)
    assert!((d.tolerance - 3.0).abs() < 1e-9 && (d.tolerance_s - 3e-6).abs() < 1e-15);
    let got: Vec<(&str, Tick, Tick)> = d.items.iter().map(|x| (x.name.as_str(), x.t0, x.t1)).collect();
    assert_eq!(got, [("p", 5020, 5040), ("clk", 6000, 6050)]);
    assert_eq!((d.items[1].line, d.items[1].ref_line), (0, 0));
    assert!(!d.truncated);

    // the same as reading every half tick, at any tolerance, however finely the work is stepped
    let (m, r) = (main_cap(), diff_ref());
    let to_ref = |t: f64| (t - 2000.0) * 2.0;
    for tol_s in [0.0, 1e-6, 2e-6, 3e-6, 49e-6, 50e-6] {
        let main_doc = s.doc.as_ref().unwrap();
        let rf = s.reference.as_ref().unwrap();
        let whole = DiffWork::new(main_doc, rf, Some(tol_s)).run();
        let mut want = vec![];
        for (k, name) in ["clk", "p"].iter().enumerate() {
            let (ml, rl) = (&m.parts[0].lines[k], &r.parts[0].lines[k]);
            for (a, b) in oracle(ml, rl, to_ref, (2000.0, 10000.0), tol_s * 1e6) {
                want.push((a, k, b, name.to_string()));
            }
        }
        want.sort();
        let have: Vec<(Tick, usize, Tick, String)> = whole
            .items
            .iter()
            .map(|x| (x.t0, x.line, x.t1, x.name.clone()))
            .collect();
        assert_eq!(have, want, "tolerance {tol_s}");
        for budget in [1, 7, 100] {
            let mut w = DiffWork::new(main_doc, rf, Some(tol_s));
            let mut last = 0.0;
            while w.step(budget) {
                assert!(w.fraction() >= last - 1e-12);
                last = w.fraction();
            }
            assert_eq!(w.finish(), whole, "budget {budget}");
        }
    }

    // the overview: the reference's activity where it lies, and the differences marked
    let o = s.overview(1000).unwrap();
    let ro = o.reference.as_ref().unwrap();
    assert!(
        (ro.x0 - 200.0).abs() < 1.0 && (ro.x1 - 1000.0).abs() < 1.0,
        "{} {}",
        ro.x0,
        ro.x1
    );
    assert!(ro.density[..199].iter().all(|&v| v == 0.0));
    assert!(ro.density[250..990].iter().all(|&v| v > 0.0));
    let marks: Vec<(f32, f32)> = o
        .marks
        .iter()
        .filter(|m| m.kind == MarkKind::Difference)
        .map(|m| (m.x0, m.x1))
        .collect();
    assert_eq!(marks.len(), 2);
    assert!(
        (marks[0].0 - 502.0).abs() < 1.0 && (marks[1].0 - 600.0).abs() < 1.0,
        "{marks:?}"
    );

    // stepped through: from the view's centre, then one by one, and back
    s.apply(Command::Fit).unwrap();
    s.apply(Command::NextDifference).unwrap();
    // the centre (5000) is before p's (5020..5040)
    assert_eq!(s.difference, Some(0));
    let vp = s.view().vp;
    assert!(
        vp.t0 <= 5020.0 && vp.t1() >= 5040.0 && vp.t1() - vp.t0 < 1000.0,
        "{vp:?}"
    );
    s.apply(Command::NextDifference).unwrap();
    assert_eq!(s.difference, Some(1));
    let vp = s.view().vp;
    assert!(
        vp.t0 <= 6000.0 && vp.t1() >= 6050.0 && vp.t1() - vp.t0 < 1000.0,
        "{vp:?}"
    );
    // past the last: round to the first; before the first: round to the last
    s.apply(Command::NextDifference).unwrap();
    assert_eq!(s.difference, Some(0));
    s.apply(Command::NextDifference).unwrap();
    s.apply(Command::PrevDifference).unwrap();
    assert_eq!(s.difference, Some(0));
    s.apply(Command::PrevDifference).unwrap();
    assert_eq!(s.difference, Some(1));
    s.apply(Command::NextDifference).unwrap();
    assert_eq!(s.difference, Some(0));
    // from the view's centre again once the one shown is out of view
    s.apply(Command::ShowRange { t0: 8000.0, t1: 9000.0 }).unwrap();
    s.apply(Command::PrevDifference).unwrap();
    assert_eq!(s.difference, Some(1));
    s.apply(Command::ShowDifference(0)).unwrap();
    assert!(s.view().vp.t0 <= 5020.0 && s.view().vp.t1() >= 5040.0);
    assert!(s.apply(Command::ShowDifference(9)).is_err());
    assert_eq!(s.command_for("reference.next_diff"), Some(Command::NextDifference));
    assert_eq!(s.command_for("reference.prev_diff"), Some(Command::PrevDifference));

    // the tolerance set by the user: none let pass finds the late edges and the glitch; back to the default
    s.apply(Command::SetDiffTolerance { seconds: Some(0.0) }).unwrap();
    assert!(s.differences.is_none()); // looked for again
    run_jobs(&mut s);
    let zero = s.differences.clone().unwrap();
    assert!(zero.items.len() > 100);
    assert!(zero.items.iter().any(|x| (x.t0, x.t1) == (7020, 7022)));
    assert!(s.apply(Command::SetDiffTolerance { seconds: Some(-1.0) }).is_err());
    assert!(
        s.apply(Command::SetDiffTolerance {
            seconds: Some(f64::NAN)
        })
        .is_err()
    );
    s.apply(Command::SetDiffTolerance { seconds: None }).unwrap();
    run_jobs(&mut s);
    assert_eq!(s.differences.as_ref().unwrap().items, d.items);

    // aligned again by hand, its tick 0 on the main's: found again on the new time
    s.apply(Command::AlignReference(AlignBy::Offset { seconds: 0.0 }))
        .unwrap();
    assert!(s.differences.is_none());
    run_jobs(&mut s);
    let moved = s.differences.clone().unwrap();
    assert_eq!(moved.span, Some((0, 10000)));
    assert_ne!(moved.items, d.items);
    // a reference wholly after the main: nothing to compare
    s.apply(Command::AlignReference(AlignBy::Offset { seconds: 1.0 }))
        .unwrap();
    run_jobs(&mut s);
    assert_eq!(
        s.differences.clone().unwrap(),
        Differences {
            tolerance: 3.0,
            tolerance_s: 3e-6,
            lines: vec!["clk".into(), "p".into()],
            ..Default::default()
        }
    );
    // the main recording opened again: aligned and compared again
    s.apply(Command::AlignReference(AlignBy::Clock)).unwrap();
    run_jobs(&mut s);
    s.open(doc(main_cap(), "main.wireskein"));
    assert!(s.differences.is_none());
    run_jobs(&mut s);
    assert_eq!(s.differences.as_ref().unwrap().items, d.items);
    // closed: no differences, nothing to step through
    s.apply(Command::CloseReference).unwrap();
    assert!(s.differences.is_none() && s.difference.is_none());
    assert!(s.overview(1000).unwrap().reference.is_none());
    assert!(s.apply(Command::NextDifference).is_err());
}
