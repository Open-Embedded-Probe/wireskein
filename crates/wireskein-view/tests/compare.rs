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
use wireskein_view::{Outcome, Session, Tick};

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
    assert_eq!(hd.lane.kind, LaneKind::RefHeader { of: 0 });
    assert!(hd.lane.label.contains("ref.wireskein"), "{}", hd.lane.label);
    assert_eq!(q.lane.kind, LaneKind::RefDigital { of: 0, line: 0 });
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
        .find(|l| l.lane.kind == LaneKind::RefDigital { of: 0, line: 0 })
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
    // moved by hand from there, and kept in its own file: aligned so when both are opened again
    s.apply(Command::ShiftReference { seconds: 0.001 }).unwrap();
    let at = s.reference.as_ref().unwrap().offset;
    assert!((at - 5000.0).abs() < 1e-6, "{at}");
    let Outcome::File { bytes, .. } = s.apply(Command::SaveReferenceAlignment).unwrap() else {
        panic!("one held in memory is given to keep");
    };
    s.apply(Command::OpenReferenceBytes {
        name: "c.wireskein".into(),
        bytes: bytes.to_vec(),
    })
    .unwrap();
    let r = s.reference.as_ref().unwrap();
    assert_eq!((r.by.clone(), r.offset), (AlignBy::File, at));
    // (one on a disk: into its file)
    let there = || Command::OpenReference {
        path: path.to_string_lossy().into(),
    };
    s.apply(there()).unwrap();
    s.apply(Command::ShiftReference { seconds: -0.0005 }).unwrap();
    let at = s.reference.as_ref().unwrap().offset;
    s.apply(Command::SaveReferenceAlignment).unwrap();
    s.apply(there()).unwrap();
    let r = s.reference.as_ref().unwrap();
    assert_eq!((r.by.clone(), r.offset), (AlignBy::File, at));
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

/// A cut of the main recording leaves the reference where it was on the signal, and so does the cut undone.
#[test]
fn the_reference_stays_on_the_signal_across_a_cut() {
    let mut s = session();
    open_ref(&mut s, &ref_cap(json!({})), "r.wireskein");
    s.apply(Command::AlignReference(AlignBy::Offset { seconds: 0.002 }))
        .unwrap();
    let at = |s: &Session| s.reference.as_ref().unwrap().offset;
    let whole = at(&s);
    s.apply(Command::SelectRange { t0: 1000, t1: 20_000 }).unwrap();
    s.apply(Command::CropToRange).unwrap();
    assert!((at(&s) - (whole - 1000.0)).abs() < 1e-6, "{} {whole}", at(&s));
    s.apply(Command::Undo).unwrap();
    assert!((at(&s) - whole).abs() < 1e-6, "{} {whole}", at(&s));
    s.apply(Command::Redo).unwrap();
    assert!((at(&s) - (whole - 1000.0)).abs() < 1e-6, "{} {whole}", at(&s));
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
    // (where its lines change: its clock's changes, a pixel in some; nothing where it does not change)
    let busy = ro.density[250..990].iter().filter(|&&v| v > 0.0).count();
    assert!(busy >= 20, "{busy}");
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
            pairs: vec![("clk".into(), "clk".into()), ("p".into(), "p".into())],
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

#[test]
fn lines_of_other_names_paired_for_the_differences() {
    use wireskein_view::compare::{DiffWork, Differences};
    let mut s = session();
    open_ref(&mut s, &diff_ref(), "ref.wireskein");
    let by_name = s.differences.clone().unwrap();
    assert_eq!(
        by_name.pairs,
        [("clk".to_string(), "clk".to_string()), ("p".into(), "p".into())]
    );
    assert!(by_name.items.iter().all(|x| x.name == x.ref_name));
    // by default each line is paired with the one of its name
    let pairs = s.diff_pairs();
    assert_eq!(pairs.len(), 2);
    assert!(
        pairs
            .iter()
            .all(|p| p.by_name && p.reference.as_deref() == Some(p.main.as_str()))
    );
    assert_eq!((pairs[1].line, pairs[1].ref_line), (1, Some(1)));

    // the main's p against the reference's r: found again with that pair
    s.apply(Command::SetDiffPair {
        main: "p".into(),
        reference: Some("r".into()),
    })
    .unwrap();
    assert!(s.differences.is_none());
    let p = &s.diff_pairs()[1];
    assert_eq!(
        (p.reference.as_deref(), p.ref_line, p.by_name),
        (Some("r"), Some(2), false)
    );
    run_jobs(&mut s);
    let d = s.differences.clone().unwrap();
    assert_eq!(
        d.pairs,
        [("clk".to_string(), "clk".to_string()), ("p".into(), "r".into())]
    );
    assert_eq!(d.lines, ["clk", "p"]);
    // as reading both lines every half tick finds them
    let (m, r) = (main_cap(), diff_ref());
    let to_ref = |t: f64| (t - 2000.0) * 2.0;
    let want = oracle(
        &m.parts[0].lines[1],
        &r.parts[0].lines[2],
        to_ref,
        (2000.0, 10000.0),
        3.0,
    );
    let have: Vec<(Tick, Tick)> = d
        .items
        .iter()
        .filter(|x| x.name == "p")
        .inspect(|x| assert_eq!((x.ref_name.as_str(), x.line, x.ref_line), ("r", 1, 2)))
        .map(|x| (x.t0, x.t1))
        .collect();
    assert_eq!(have, want);
    assert_eq!(have, [(2050, 5000), (5040, 10000)]);
    // the clk's as before
    let clk = |d: &Differences| -> Vec<(Tick, Tick)> {
        d.items
            .iter()
            .filter(|x| x.name == "clk")
            .map(|x| (x.t0, x.t1))
            .collect()
    };
    assert_eq!(clk(&d), clk(&by_name));
    // the job's the same as the work run at once
    let (main_doc, rf) = (s.doc.as_ref().unwrap(), s.reference.as_ref().unwrap());
    assert_eq!(DiffWork::paired(main_doc, rf, None, &[(0, 0), (1, 2)]).run(), d);
    assert_eq!(DiffWork::new(main_doc, rf, None).run(), by_name);

    // clk not compared: p's only
    s.apply(Command::SetDiffPair {
        main: "clk".into(),
        reference: None,
    })
    .unwrap();
    run_jobs(&mut s);
    let d2 = s.differences.clone().unwrap();
    assert_eq!(d2.pairs, [("p".to_string(), "r".to_string())]);
    assert!(clk(&d2).is_empty());
    assert_eq!(s.diff_pairs()[0].reference, None);
    // a line neither has refused
    assert!(
        s.apply(Command::SetDiffPair {
            main: "nope".into(),
            reference: None
        })
        .is_err()
    );
    assert!(
        s.apply(Command::SetDiffPair {
            main: "p".into(),
            reference: Some("nope".into())
        })
        .is_err()
    );
    // paired back by name: no pair kept for it
    s.apply(Command::SetDiffPair {
        main: "p".into(),
        reference: Some("p".into()),
    })
    .unwrap();
    assert!(s.diff_pairs()[1].by_name);
    // all by name again: as at first
    s.apply(Command::ResetDiffPairs).unwrap();
    run_jobs(&mut s);
    assert_eq!(s.differences.clone().unwrap(), by_name);
    assert!(s.diff_pairs.is_empty());
    // the pairs outlive the main recording opened again
    s.apply(Command::SetDiffPair {
        main: "p".into(),
        reference: Some("r".into()),
    })
    .unwrap();
    s.open(doc(main_cap(), "main.wireskein"));
    run_jobs(&mut s);
    assert_eq!(s.differences.clone().unwrap(), d);
    // no reference: no pairs, none to set
    s.apply(Command::CloseReference).unwrap();
    assert!(s.diff_pairs().is_empty());
    assert!(
        s.apply(Command::SetDiffPair {
            main: "p".into(),
            reference: None
        })
        .is_err()
    );
}

/// tests/data's I2C capture (an I2C bus the analysis finds).
fn i2c_bytes() -> Vec<u8> {
    std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/data/i2c_bench/x035_100k/c0001.wireskein"
    ))
    .unwrap()
}

#[test]
fn the_reference_markers_and_analysis_drawn_on_the_main_time() {
    use wireskein_view::job::{JobKind, JobState};
    let bytes = i2c_bytes();
    let mut s = Session::new();
    s.ask_unsaved = false;
    s.apply(Command::OpenBytes {
        name: "main.wireskein".into(),
        bytes: bytes.clone(),
        part: 0,
    })
    .unwrap();
    s.apply(Command::Resize { width: 1000.0 }).unwrap();
    run_jobs(&mut s);
    let titles = |a: &wireskein_view::analysis::Analysis| a.claims.iter().map(|c| c.title()).collect::<Vec<_>>();
    let main = titles(s.analysis().unwrap());
    assert!(!main.is_empty(), "the main recording's claims");
    let n_ticks = s.doc.as_ref().unwrap().n_ticks;

    // the same recording as the reference, a marker in its file
    let at = n_ticks / 3;
    let path = std::env::temp_dir().join(format!("wireskein-view-refann-{}.wireskein", std::process::id()));
    std::fs::write(&path, &bytes).unwrap();
    let m = wireskein_io::j::J::parse(&format!(r#"{{"t": {at}, "label": "theirs"}}"#)).unwrap();
    wireskein_io::markers::set_markers(&path, &[m]).unwrap();
    let ref_bytes = std::fs::read(&path).unwrap();
    let _ = std::fs::remove_file(&path);
    s.apply(Command::OpenReferenceBytes {
        name: "ref.wireskein".into(),
        bytes: ref_bytes.clone(),
    })
    .unwrap();
    // its analysis a job of its own, as the main one's
    assert!(s.reference_analysing());
    let job = |s: &Session, label: &str| {
        s.jobs()
            .into_iter()
            .rfind(|j| j.kind == JobKind::Analysis && j.label == label)
            .map(|j| j.state)
    };
    assert_eq!(job(&s, "ref.wireskein"), Some(JobState::Pending));
    assert!(s.reference_analysis().is_none());
    // the main one opened again meanwhile: the reference's analysis goes on
    s.apply(Command::OpenBytes {
        name: "main.wireskein".into(),
        bytes: bytes.clone(),
        part: 0,
    })
    .unwrap();
    run_jobs(&mut s);
    assert!(!s.reference_analysing());
    assert_eq!(job(&s, "ref.wireskein"), Some(JobState::Done));
    assert_eq!(titles(s.reference_analysis().unwrap()), main);
    // the main one's analysis its own
    assert_eq!(titles(s.analysis().unwrap()), main);

    // aligned by hand: its tick 0 at `off` ticks of the main one
    let hz = s.doc.as_ref().unwrap().tick_hz;
    let off = (n_ticks / 50) as f64;
    s.apply(Command::AlignReference(AlignBy::Offset { seconds: off / hz }))
        .unwrap();
    let it = s.analysis().unwrap().layer(0, 0).unwrap().track.item(0);
    s.apply(Command::ShowRange {
        t0: it.s as f64 - 10.0,
        t1: it.e as f64 + off + 10.0,
    })
    .unwrap();
    let sc = s.scene(V, 7.0).unwrap();
    let vp = sc.viewport;
    // the reference's annotation lanes under its lines, after the line its claim reads
    let kinds: Vec<&LaneKind> = sc.lanes.iter().map(|l| &l.lane.kind).collect();
    let first_ref_ann = kinds
        .iter()
        .position(|k| {
            matches!(
                k,
                LaneKind::RefAnn {
                    of: 0,
                    claim: 0,
                    layer: 0
                }
            )
        })
        .expect("its annotations");
    let anchor = s.reference_analysis().unwrap().claims[0].anchor.clone().unwrap();
    let anchor = s.reference.as_ref().unwrap().doc.line_index(&anchor).unwrap();
    let anchor_lane = kinds
        .iter()
        .position(|k| **k == LaneKind::RefDigital { of: 0, line: anchor })
        .unwrap();
    let header = kinds.iter().position(|k| **k == LaneKind::RefHeader { of: 0 }).unwrap();
    assert!(header < anchor_lane && anchor_lane < first_ref_ann);
    assert!(kinds[..header].iter().all(|k| !matches!(k, LaneKind::RefAnn { .. })));
    // the same item, `off` ticks later on the main time, read only
    let boxes = |k: &LaneKind| -> Vec<wireskein_view::scene::AnnBox> {
        match &sc.lanes.iter().find(|l| l.lane.kind == *k).unwrap().content {
            LaneContent::Ann(b) => b.clone(),
            c => panic!("{c:?}"),
        }
    };
    let mine = boxes(&LaneKind::Ann { claim: 0, layer: 0 });
    let ref_boxes = boxes(&LaneKind::RefAnn {
        of: 0,
        claim: 0,
        layer: 0,
    });
    let a = mine.iter().find(|b| b.row == Some(0)).unwrap();
    let b = ref_boxes.iter().find(|b| b.row == Some(0)).unwrap();
    let shift = (off / vp.tpp) as f32;
    assert!((b.x0 - (a.x0 + shift)).abs() < 1.5, "{} {} {shift}", a.x0, b.x0);
    assert!(ref_boxes.iter().all(|b| !b.hit && !b.selected));
    // its marker, on the main time, apart from the main one's (none)
    s.apply(Command::ShowRange {
        t0: at as f64,
        t1: at as f64 + 2.0 * off,
    })
    .unwrap();
    let sc = s.scene(V, 7.0).unwrap();
    assert!(sc.markers.is_empty());
    assert_eq!(sc.ref_markers.len(), 1);
    let rm = &sc.ref_markers[0];
    assert_eq!(rm.name, "theirs");
    assert!((rm.x0 - sc.viewport.x_of(at as f64 + off)).abs() < 1.0, "{}", rm.x0);
    assert_eq!(rm.x0, rm.x1);
    // the pointer over its annotations: the reference's (no line)
    let l = sc
        .lanes
        .iter()
        .find(|l| matches!(l.lane.kind, LaneKind::RefAnn { .. }))
        .unwrap();
    assert_eq!(
        s.hover_at(10.0, l.y + 1.0),
        Command::HoverReference { t: 10.0, line: None }
    );
    // a claim hidden on the waveform
    s.apply(Command::HideReferenceClaim { claim: 0, hidden: true }).unwrap();
    let sc = s.scene(V, 7.0).unwrap();
    assert!(
        !sc.lanes
            .iter()
            .any(|l| matches!(l.lane.kind, LaneKind::RefAnn { claim: 0, .. }))
    );
    assert!(
        sc.lanes
            .iter()
            .any(|l| matches!(l.lane.kind, LaneKind::Ann { claim: 0, .. }))
    );
    s.apply(Command::HideReferenceClaim {
        claim: 0,
        hidden: false,
    })
    .unwrap();
    assert!(
        s.lanes()
            .iter()
            .any(|l| matches!(l.kind, LaneKind::RefAnn { claim: 0, .. }))
    );
    // closed: its analysis goes with it
    s.apply(Command::CloseReference).unwrap();
    assert!(s.reference_analysis().is_none() && !s.reference_analysing());
    assert!(s.apply(Command::HideReferenceClaim { claim: 0, hidden: true }).is_err());
    // another reference opened while one is analysed: that one's analysis cancelled
    s.apply(Command::OpenReferenceBytes {
        name: "a.wireskein".into(),
        bytes: ref_bytes.clone(),
    })
    .unwrap();
    s.apply(Command::OpenReferenceBytes {
        name: "b.wireskein".into(),
        bytes: ref_bytes,
    })
    .unwrap();
    run_jobs(&mut s);
    assert_eq!(job(&s, "a.wireskein"), Some(JobState::Cancelled));
    assert_eq!(job(&s, "b.wireskein"), Some(JobState::Done));
    assert_eq!(titles(s.reference_analysis().unwrap()), main);
}

/// An analog line `name` of volts, one sample a tick from tick 0.
fn analog(name: &str, values: Vec<f64>) -> wireskein_io::Analog {
    wireskein_io::Analog {
        name: name.into(),
        encoding: "analog-f32".into(),
        rate_hz: (1_000_000, 1),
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

#[test]
fn a_references_analog_line_shown_as_the_main_ones_of_the_same_name() {
    let mut s = Session::new();
    s.ask_unsaved = false;
    let mut m = main_cap();
    m.parts[0].analog = vec![analog("vbus", vec![0.5; 100])];
    s.open(doc(m, "main.wireskein"));
    s.apply(Command::Resize { width: 1000.0 }).unwrap();
    run_jobs(&mut s);
    s.apply(Command::Fit).unwrap();
    let mut r = ref_cap(same_clock());
    r.parts[0].analog = vec![analog("vbus", vec![0.25; 100]), analog("other", vec![1.0; 100])];
    open_ref(&mut s, &r, "ref.wireskein");
    let shown = |s: &Session, name: &str| {
        let a = s
            .reference
            .as_ref()
            .unwrap()
            .doc
            .analog
            .iter()
            .find(|a| a.name == name)
            .unwrap();
        (a.gain, a.offset, a.unit.clone())
    };
    assert_eq!(shown(&s, "vbus"), (1.0, 0.0, "V".to_string()));
    // the main one's probe, offset and unit: the reference's line of that name too, not the others
    s.apply(Command::SetAnalogProbe {
        key: "vbus".into(),
        probe: "10".into(),
    })
    .unwrap();
    s.apply(Command::SetAnalogOffset {
        key: "vbus".into(),
        offset: "-1".into(),
    })
    .unwrap();
    s.apply(Command::SetAnalogUnit {
        key: "vbus".into(),
        unit: "A".into(),
    })
    .unwrap();
    assert_eq!(shown(&s, "vbus"), (10.0, -1.0, "A".to_string()));
    assert_eq!(shown(&s, "other"), (1.0, 0.0, "V".to_string()));
    // its lane: the unit and the scale of the values shown (0.25 × 10 − 1)
    let sc = s.scene(V, 7.0).unwrap();
    let lane = sc
        .lanes
        .iter()
        .find(|l| matches!(l.lane.kind, LaneKind::RefAnalog { .. }) && l.lane.label.contains("vbus"))
        .unwrap();
    match &lane.content {
        LaneContent::Analog { min, max, unit, .. } => {
            assert_eq!(unit, "A");
            assert!(*min <= 1.5 && *max >= 1.5, "{min} {max}");
        }
        _ => panic!("not analog"),
    }
    // a reference opened after: the same
    open_ref(&mut s, &r, "ref2.wireskein");
    assert_eq!(shown(&s, "vbus"), (10.0, -1.0, "A".to_string()));
}

#[test]
fn a_references_math_lines_the_main_ones_or_its_own() {
    // the main recording: vbus 0.5 V shown ×10, a math line D = vbus * 2 (10 V as shown)
    let mut s = Session::new();
    s.ask_unsaved = false;
    let mut m = main_cap();
    m.parts[0].analog = vec![analog("vbus", vec![0.5; 100])];
    s.open(doc(m, "main.wireskein"));
    s.apply(Command::Resize { width: 1000.0 }).unwrap();
    run_jobs(&mut s);
    s.apply(Command::SetAnalogProbe {
        key: "vbus".into(),
        probe: "10".into(),
    })
    .unwrap();
    s.apply(Command::SetMath {
        name: Some("D".into()),
        expr: "vbus * 2".into(),
    })
    .unwrap();
    run_jobs(&mut s);
    // the reference: vbus 0.25 V, its own file's layout making E = vbus + 1 (as its own app made it)
    let mut r = ref_cap(same_clock());
    r.parts[0].analog = vec![analog("vbus", vec![0.25; 100])];
    let mut own = Session::new();
    own.open(doc(r.clone(), "ref.wireskein"));
    own.apply(Command::SetMath {
        name: Some("E".into()),
        expr: "vbus + 1".into(),
    })
    .unwrap();
    let layout = serde_json::to_vec(&json!({"format": "wireskein-view-layout/1", "layout": own.layout})).unwrap();
    let mut out = std::io::Cursor::new(vec![]);
    wireskein_io::write::write_wireskein_to(&mut out, &r, &[("view/layout.json".into(), layout)]).unwrap();
    s.apply(Command::OpenReferenceBytes {
        name: "ref.wireskein".into(),
        bytes: out.into_inner(),
    })
    .unwrap();
    run_jobs(&mut s);
    let math = |s: &Session| -> Vec<(String, f32)> {
        let r = s.reference.as_ref().unwrap();
        r.doc.analog[r.doc.n_own_analog()..]
            .iter()
            .map(|a| (a.name.clone(), a.map(a.values[0])))
            .collect()
    };
    let lanes = |s: &mut Session| -> Vec<String> {
        let sc = s.scene(V, 7.0).unwrap();
        sc.lanes
            .iter()
            .filter(|l| matches!(l.lane.kind, LaneKind::RefAnalog { .. }))
            .map(|l| l.lane.label.clone())
            .collect()
    };
    // by default the main one's expression, on its lines as the main one shows them: 0.25 × 10 × 2
    assert_eq!(math(&s), [("D".to_string(), 5.0)]);
    assert!(lanes(&mut s).iter().any(|l| l.contains('D')), "{:?}", lanes(&mut s));
    // the main one's changed: the reference's made again
    s.apply(Command::SetMath {
        name: Some("D".into()),
        expr: "vbus * 3".into(),
    })
    .unwrap();
    assert_eq!(math(&s), [("D".to_string(), 7.5)]);
    // its own: E on its lines as shown (the main one's probe), D gone from its lanes
    s.apply(Command::SetReferenceMath { own: true }).unwrap();
    assert!(s.reference.as_ref().unwrap().math_own);
    assert_eq!(math(&s), [("E".to_string(), 3.5)]);
    let l = lanes(&mut s);
    assert!(
        l.iter().any(|x| x.contains('E')) && !l.iter().any(|x| x.contains('D')),
        "{l:?}"
    );
    // the main one's change leaves its own as they are; back to the main one's
    s.apply(Command::SetMath {
        name: Some("D".into()),
        expr: "vbus * 4".into(),
    })
    .unwrap();
    assert_eq!(math(&s), [("E".to_string(), 3.5)]);
    s.apply(Command::SetReferenceMath { own: false }).unwrap();
    assert_eq!(math(&s), [("D".to_string(), 10.0)]);
    // none open: refused
    s.apply(Command::CloseReference).unwrap();
    assert!(s.apply(Command::SetReferenceMath { own: true }).is_err());
}

#[test]
fn a_references_threshold_lines_the_main_ones_or_its_own() {
    // the main recording: vbus shown ×10, a threshold line vbus_d at 3 (V as shown)
    let mut s = Session::new();
    s.ask_unsaved = false;
    let mut m = main_cap();
    m.parts[0].analog = vec![analog("vbus", vec![0.5; 100])];
    s.open(doc(m, "main.wireskein"));
    s.apply(Command::Resize { width: 1000.0 }).unwrap();
    run_jobs(&mut s);
    s.apply(Command::SetAnalogProbe {
        key: "vbus".into(),
        probe: "10".into(),
    })
    .unwrap();
    s.apply(Command::SetDerived {
        name: Some("vbus_d".into()),
        from: "vbus".into(),
        threshold: "3".into(),
    })
    .unwrap();
    run_jobs(&mut s);
    // the reference: vbus 0.1 V then 0.4 V (1 V and 4 V as the main one shows them), its own file's layout making
    // E_d at 0.5 (high throughout)
    let mut r = ref_cap(same_clock());
    let mut v = vec![0.1; 50];
    v.extend([0.4; 50]);
    r.parts[0].analog = vec![analog("vbus", v)];
    let mut own = Session::new();
    own.open(doc(r.clone(), "ref.wireskein"));
    own.apply(Command::SetDerived {
        name: Some("E_d".into()),
        from: "vbus".into(),
        threshold: "0.5".into(),
    })
    .unwrap();
    let layout = serde_json::to_vec(&json!({"format": "wireskein-view-layout/1", "layout": own.layout})).unwrap();
    let mut out = std::io::Cursor::new(vec![]);
    wireskein_io::write::write_wireskein_to(&mut out, &r, &[("view/layout.json".into(), layout)]).unwrap();
    s.apply(Command::OpenReferenceBytes {
        name: "ref.wireskein".into(),
        bytes: out.into_inner(),
    })
    .unwrap();
    run_jobs(&mut s);
    assert_eq!(s.reference.as_ref().unwrap().own_derived.len(), 1);
    let made = |s: &Session| -> Vec<(String, u8, Vec<Tick>)> {
        let d = &s.reference.as_ref().unwrap().doc;
        d.io_lines[d.n_own_lines()..]
            .iter()
            .map(|l| (l.name.clone(), l.initial, l.edges.clone()))
            .collect()
    };
    let lanes = |s: &mut Session| -> Vec<String> {
        let sc = s.scene(V, 7.0).unwrap();
        sc.lanes
            .iter()
            .filter(|l| matches!(l.lane.kind, LaneKind::RefDigital { .. }))
            .map(|l| l.lane.label.clone())
            .collect()
    };
    // by default the main one's threshold on the values as shown: low, then high at the step
    let first = made(&s);
    assert_eq!(first.len(), 1, "{first:?}");
    assert_eq!((first[0].0.as_str(), first[0].1, first[0].2.len()), ("vbus_d", 0, 1));
    let step = first[0].2[0];
    assert!(step > 0, "{first:?}");
    assert!(lanes(&mut s).iter().any(|l| l == "└ digital"), "{:?}", lanes(&mut s));
    // (under its voltage; the lists of the comparison name it by itself, as the main one's)
    assert_eq!(s.compared_name("vbus_d", true), "vbus digital");
    assert_eq!(s.compared_name("vbus_d", false), "vbus digital");
    // the main one's threshold changed above both: made again, low throughout
    s.apply(Command::SetDerived {
        name: Some("vbus_d".into()),
        from: "vbus".into(),
        threshold: "4.5".into(),
    })
    .unwrap();
    run_jobs(&mut s);
    assert_eq!(made(&s), [("vbus_d".to_string(), 0, vec![])]);
    // the probe changed: the same threshold on the values shown now (×20: 2 V and 8 V), the step again
    s.apply(Command::SetAnalogProbe {
        key: "vbus".into(),
        probe: "20".into(),
    })
    .unwrap();
    run_jobs(&mut s);
    assert_eq!(made(&s), [("vbus_d".to_string(), 0, vec![step])]);
    // its own: E_d, high throughout; vbus_d gone from its lanes
    s.apply(Command::SetReferenceDerived { own: true }).unwrap();
    run_jobs(&mut s);
    assert!(s.reference.as_ref().unwrap().derived_own);
    assert_eq!(made(&s), [("E_d".to_string(), 1, vec![])]);
    let l = lanes(&mut s);
    assert!(
        l.iter().any(|x| x.contains("E_d")) && !l.iter().any(|x| x.contains("digital")),
        "{l:?}"
    );
    // a threshold of the main one's changed leaves its own as they are; back to the main one's
    s.apply(Command::SetDerived {
        name: Some("vbus_d".into()),
        from: "vbus".into(),
        threshold: "3".into(),
    })
    .unwrap();
    run_jobs(&mut s);
    assert_eq!(made(&s), [("E_d".to_string(), 1, vec![])]);
    s.apply(Command::SetReferenceDerived { own: false }).unwrap();
    run_jobs(&mut s);
    assert_eq!(made(&s), [("vbus_d".to_string(), 0, vec![step])]);
    // none open: refused
    s.apply(Command::CloseReference).unwrap();
    assert!(s.apply(Command::SetReferenceDerived { own: true }).is_err());
}
