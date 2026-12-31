//! The mask kept with the recording (`view/mask.json`, wireskein-format §5.11): a polygon's corners moved and taken
//! away one at a time, the polygons and the band kept unsaved as markers are, written with them, read again when the
//! file is opened (the persistence's line with them), carried into a range written out.

#![cfg(feature = "native")]

use wireskein_view::command::Command;
use wireskein_view::mask::{MaskCmd, MaskFile, Polygon};
use wireskein_view::persist::PersistCmd;
use wireskein_view::stats::Scope;
use wireskein_view::undo::Tool;
use wireskein_view::{Session, Tick};

const TICKS: Tick = 40_960;
/// the glitch's sample (0.5 between a fall and a rise; 0.375 across the sweep about the rise at 7500)
const GLITCH: usize = 725;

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

/// A square wave of 100 samples a period with a glitch (`Q`), and a flat line (`K`) before it.
fn capture() -> wireskein_io::Capture {
    let n = (TICKS / 10) as usize;
    let sq: Vec<f64> = (0..n)
        .map(|k| {
            if k == GLITCH {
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
        ticks: TICKS,
        tick0: Some(0),
        meta: Default::default(),
        lines: vec![],
        events: vec![],
        analog: vec![analog("K", vec![0.25; n]), analog("Q", sq)],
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

fn open_path(path: &std::path::Path) -> Session {
    let mut s = Session::new();
    s.apply(Command::OpenPath {
        path: path.to_string_lossy().into(),
        part: 0,
    })
    .unwrap();
    s.apply(Command::Resize { width: 1000.0 }).unwrap();
    s.apply(Command::Fit).unwrap();
    s
}

fn mask(c: MaskCmd) -> Command {
    Command::Persist(PersistCmd::Mask(c))
}

fn failed(s: &Session) -> usize {
    s.persist_view().unwrap().mask.as_ref().unwrap().failed
}

#[test]
fn corners_moved_and_taken_away() {
    let mut s = Session::new();
    let dir = std::env::temp_dir().join(format!("wireskein-view-mask-corners-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.wireskein");
    wireskein_io::write::write(&path, &capture(), &[]).unwrap();
    s.apply(Command::OpenPath {
        path: path.to_string_lossy().into(),
        part: 0,
    })
    .unwrap();
    s.apply(Command::Persist(PersistCmd::Line(Some("Q".into())))).unwrap();
    s.apply(Command::Persist(PersistCmd::Scope(Scope::Whole))).unwrap();
    s.apply(mask(MaskCmd::On(true))).unwrap();
    s.apply(mask(MaskCmd::Band(false))).unwrap();
    // a box away from the glitch: none fails; its corners moved across it (the box about the glitch): that sweep
    s.apply(mask(MaskCmd::AddPolygon(Polygon(vec![
        [0.10, 0.3],
        [0.15, 0.3],
        [0.15, 0.7],
        [0.10, 0.7],
    ]))))
    .unwrap();
    assert_eq!(failed(&s), 0);
    for (corner, to) in [(0, [0.35, 0.3]), (1, [0.40, 0.3]), (2, [0.40, 0.7]), (3, [0.35, 0.7])] {
        s.apply(mask(MaskCmd::MoveCorner { polygon: 0, corner, to })).unwrap();
    }
    assert_eq!(failed(&s), 1);
    // a corner moved off the sweep is put on its end; refused: not a number, no such polygon or corner
    s.apply(mask(MaskCmd::MoveCorner {
        polygon: 0,
        corner: 1,
        to: [1.5, 0.3],
    }))
    .unwrap();
    assert_eq!(s.persist.mask.polygons[0].0[1], [1.0, 0.3]);
    assert!(
        s.apply(mask(MaskCmd::MoveCorner {
            polygon: 0,
            corner: 1,
            to: [f64::NAN, 0.3]
        }))
        .is_err()
    );
    assert!(
        s.apply(mask(MaskCmd::MoveCorner {
            polygon: 1,
            corner: 0,
            to: [0.5, 0.5]
        }))
        .is_err()
    );
    assert!(
        s.apply(mask(MaskCmd::MoveCorner {
            polygon: 0,
            corner: 4,
            to: [0.5, 0.5]
        }))
        .is_err()
    );
    // a corner taken away: a triangle left (the glitch still in it); one of its 3: the polygon gone
    s.apply(mask(MaskCmd::MoveCorner {
        polygon: 0,
        corner: 1,
        to: [0.40, 0.3],
    }))
    .unwrap();
    s.apply(mask(MaskCmd::RemoveCorner { polygon: 0, corner: 3 })).unwrap();
    assert_eq!(s.persist.mask.polygons[0].0, [[0.35, 0.3], [0.40, 0.3], [0.40, 0.7]]);
    assert_eq!(failed(&s), 1);
    assert!(s.apply(mask(MaskCmd::RemoveCorner { polygon: 0, corner: 3 })).is_err());
    s.apply(mask(MaskCmd::RemoveCorner { polygon: 0, corner: 0 })).unwrap();
    assert!(s.persist.mask.polygons.is_empty());
    assert_eq!(failed(&s), 0);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn polygons_moved_copied_and_given_corners() {
    let mut s = Session::new();
    let dir = std::env::temp_dir().join(format!("wireskein-view-mask-polygons-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.wireskein");
    wireskein_io::write::write(&path, &capture(), &[]).unwrap();
    s.apply(Command::OpenPath {
        path: path.to_string_lossy().into(),
        part: 0,
    })
    .unwrap();
    s.apply(Command::Persist(PersistCmd::Line(Some("Q".into())))).unwrap();
    s.apply(Command::Persist(PersistCmd::Scope(Scope::Whole))).unwrap();
    s.apply(mask(MaskCmd::On(true))).unwrap();
    s.apply(mask(MaskCmd::Band(false))).unwrap();
    let boxed = Polygon(vec![[0.10, 0.3], [0.15, 0.3], [0.15, 0.7], [0.10, 0.7]]);
    s.apply(mask(MaskCmd::AddPolygon(boxed.clone()))).unwrap();
    assert_eq!(failed(&s), 0);
    // moved whole onto the glitch: its sweep fails; up and down too
    s.apply(mask(MaskCmd::MovePolygon {
        polygon: 0,
        by: [0.25, 0.1],
    }))
    .unwrap();
    let p = &s.persist.mask.polygons[0].0;
    assert!((p[0][0] - 0.35).abs() < 1e-12 && (p[0][1] - 0.4).abs() < 1e-12, "{p:?}");
    assert_eq!(failed(&s), 1);
    // past the end of the sweep: as far as it stays on it, its shape kept
    s.apply(mask(MaskCmd::MovePolygon {
        polygon: 0,
        by: [5.0, -0.1],
    }))
    .unwrap();
    let p = &s.persist.mask.polygons[0].0;
    assert!((p[1][0] - 1.0).abs() < 1e-12 && (p[0][0] - 0.95).abs() < 1e-12, "{p:?}");
    assert_eq!(failed(&s), 0);
    // a copy put back on the glitch: two polygons, the first where it was
    s.apply(mask(MaskCmd::CopyPolygon {
        polygon: 0,
        by: [-0.6, 0.0],
    }))
    .unwrap();
    assert_eq!(s.persist.mask.polygons.len(), 2);
    assert!((s.persist.mask.polygons[0].0[0][0] - 0.95).abs() < 1e-12);
    assert!((s.persist.mask.polygons[1].0[0][0] - 0.35).abs() < 1e-12);
    assert_eq!(failed(&s), 1);
    // a corner added on the copy's first edge (its bottom): five corners, the new one second
    s.apply(mask(MaskCmd::InsertCorner {
        polygon: 1,
        after: 0,
        at: [0.375, 0.2],
    }))
    .unwrap();
    let p = &s.persist.mask.polygons[1].0;
    assert_eq!(p.len(), 5);
    assert_eq!(p[1], [0.375, 0.2]);
    assert_eq!(failed(&s), 1);
    // refused: not a number, no such polygon or corner
    for c in [
        MaskCmd::MovePolygon {
            polygon: 0,
            by: [f64::NAN, 0.0],
        },
        MaskCmd::MovePolygon {
            polygon: 2,
            by: [0.0, 0.0],
        },
        MaskCmd::CopyPolygon {
            polygon: 2,
            by: [0.0, 0.0],
        },
        MaskCmd::InsertCorner {
            polygon: 1,
            after: 5,
            at: [0.5, 0.5],
        },
        MaskCmd::InsertCorner {
            polygon: 1,
            after: 0,
            at: [0.5, f64::INFINITY],
        },
    ] {
        assert!(s.apply(mask(c.clone())).is_err(), "{c:?}");
    }
    // the edge nearest a point: the box's right edge, a twentieth of the width from it
    let (e, d) = boxed.nearest_edge([0.2, 0.5], [100.0, 10.0]).unwrap();
    assert_eq!(e, 1);
    assert!((d - 5.0).abs() < 1e-9, "{d}");
    let (e, _) = boxed.nearest_edge([0.12, 0.29], [100.0, 10.0]).unwrap();
    assert_eq!(e, 0);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn the_mask_kept_with_the_recording() {
    let dir = std::env::temp_dir().join(format!("wireskein-view-mask-file-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.wireskein");
    wireskein_io::write::write(&path, &capture(), &[]).unwrap();
    let mut s = open_path(&path);
    assert!(s.doc.as_ref().unwrap().view_mask.is_none());
    // the test turned on, the line chosen: nothing to keep, nothing unsaved
    s.apply(Command::Persist(PersistCmd::Line(Some("Q".into())))).unwrap();
    s.apply(Command::Persist(PersistCmd::Scope(Scope::Whole))).unwrap();
    s.apply(mask(MaskCmd::On(true))).unwrap();
    assert!(s.unsaved().is_none());
    assert!(s.doc.as_ref().unwrap().view_mask.is_none());
    // a polygon about the glitch and the band kept: unsaved as markers are
    s.apply(mask(MaskCmd::AddPolygon(Polygon(vec![
        [0.35, 0.3],
        [0.40, 0.3],
        [0.40, 0.7],
        [0.35, 0.7],
    ]))))
    .unwrap();
    assert!(s.unsaved().unwrap().markers);
    s.apply(mask(MaskCmd::Keep)).unwrap();
    s.apply(mask(MaskCmd::YTol(Some(0.1)))).unwrap();
    let kept = s.persist.mask.clone();
    assert!(kept.kept.is_some());
    s.apply(Command::SaveMarkers).unwrap();
    assert!(s.unsaved().is_none());

    // the entry as written: its format, the line, the polygon, the band kept
    let data = wireskein_io::markers::entries(&path, "view/")
        .unwrap()
        .into_iter()
        .find(|(n, _)| n == wireskein_io::markers::VIEW_MASK)
        .unwrap()
        .1;
    let j = wireskein_io::markers::view_mask_of(&data).unwrap();
    let f = MaskFile::from_value(&serde_json::from_str(&j.dumps()).unwrap()).unwrap();
    assert_eq!(f.line.as_deref(), Some("Q"));
    assert_eq!(f.polygons, kept.polygons);
    assert_eq!(f.kept, kept.kept);
    assert_eq!(f.y_tol, Some(0.1));

    // opened again in a session of its own: the mask as it was (not tested until turned on), on the line Q (not the
    // first, K); tested, the glitch's sweep fails in the polygon
    let mut r = open_path(&path);
    assert_eq!(r.persist.mask.polygons, kept.polygons);
    assert_eq!(r.persist.mask.kept, kept.kept);
    assert_eq!(r.persist.mask.y_tol, Some(0.1));
    assert!(!r.persist.mask.on);
    assert_eq!(r.persist_line().unwrap().name, "Q");
    r.apply(Command::Persist(PersistCmd::Scope(Scope::Whole))).unwrap();
    r.apply(mask(MaskCmd::On(true))).unwrap();
    r.apply(mask(MaskCmd::Band(false))).unwrap();
    assert_eq!(failed(&r), 1);

    // a range written out carries it as it is (a sweep's, not the range's)
    r.apply(Command::SelectRange { t0: 0, t1: 20_000 }).unwrap();
    let out = dir.join("cut.wireskein");
    r.apply(Command::ExportRange {
        path: out.to_string_lossy().into(),
    })
    .unwrap();
    let c = open_path(&out);
    assert_eq!(c.persist.mask.polygons, kept.polygons);
    assert!(!c.persist.mask.band);

    // all taken away: the entry written back with none (not left as it was)
    r.apply(mask(MaskCmd::ClearPolygons)).unwrap();
    r.apply(mask(MaskCmd::Free)).unwrap();
    r.apply(Command::SaveMarkers).unwrap();
    let r2 = open_path(&path);
    assert!(r2.persist.mask.polygons.is_empty());
    assert!(r2.persist.mask.kept.is_none());
    assert!(r2.doc.as_ref().unwrap().view_mask.is_some());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn what_does_not_read_is_left_out() {
    let v: serde_json::Value = serde_json::from_str(
        r#"{"line": "Q", "band": false, "y_tol": -1, "x_tol": "2 us",
            "kept": {"line": "Q", "span": 200, "lo": [0, 1], "hi": [1]},
            "polygons": [[[0.1, 0], [0.2, 0], [0.2, 1]], [[0.1, 0], [0.2, 0]], [[0.1, 0], [1.5, 0], [0.2, 1]], "x",
                         [[0.5, 0], [0.6, 0], [0.6, 1], [0.5, 1]]]}"#,
    )
    .unwrap();
    let f = MaskFile::from_value(&v).unwrap();
    assert_eq!(f.line.as_deref(), Some("Q"));
    assert!(!f.band);
    assert_eq!((f.y_tol, f.x_tol), (None, None));
    assert!(f.kept.is_none());
    assert_eq!(f.polygons.len(), 2);
    assert_eq!(f.polygons[1].0.len(), 4);
    assert!(MaskFile::from_value(&serde_json::json!([1, 2])).is_none());
    // the defaults: nothing to keep
    let d = MaskFile::from_value(&serde_json::json!({})).unwrap();
    assert!(d.is_empty() && d.band);
}

#[test]
fn the_mask_edits_undone_and_done_again() {
    let dir = std::env::temp_dir().join(format!("wireskein-view-mask-undo-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.wireskein");
    wireskein_io::write::write(&path, &capture(), &[]).unwrap();
    let mut s = open_path(&path);
    s.apply(Command::Persist(PersistCmd::Line(Some("Q".into())))).unwrap();
    s.apply(Command::Persist(PersistCmd::Scope(Scope::Whole))).unwrap();
    // turning the test on and off is not an edit of the mask: nothing to undo
    s.apply(mask(MaskCmd::On(true))).unwrap();
    s.apply(mask(MaskCmd::Band(false))).unwrap();
    assert_eq!(s.edits.count(Tool::Mask).0, 1);
    assert!(s.apply(mask(MaskCmd::Redo)).is_err());
    let square = Polygon(vec![[0.35, 0.3], [0.40, 0.3], [0.40, 0.7], [0.35, 0.7]]);
    s.apply(mask(MaskCmd::AddPolygon(square.clone()))).unwrap();
    assert_eq!(failed(&s), 1);
    s.apply(mask(MaskCmd::MoveCorner {
        polygon: 0,
        corner: 0,
        to: [0.30, 0.3],
    }))
    .unwrap();
    assert_eq!(s.edits.count(Tool::Mask).0, 3);
    // a refused edit is not one
    assert!(s.apply(mask(MaskCmd::RemoveCorner { polygon: 3, corner: 0 })).is_err());
    assert_eq!(s.edits.count(Tool::Mask).0, 3);

    // undone one at a time: the corner back, then the polygon gone (no sweep fails), then the band tested again
    s.apply(mask(MaskCmd::Undo)).unwrap();
    assert_eq!(s.persist.mask.polygons, vec![square.clone()]);
    s.apply(mask(MaskCmd::Undo)).unwrap();
    assert!(s.persist.mask.polygons.is_empty());
    assert_eq!(failed(&s), 0);
    s.apply(mask(MaskCmd::Undo)).unwrap();
    assert!(s.persist.mask.band);
    assert!(s.apply(mask(MaskCmd::Undo)).is_err());
    assert!(s.persist.mask.on);
    // done again, in order; the recording's mask follows (unsaved as markers are)
    s.apply(mask(MaskCmd::Redo)).unwrap();
    s.apply(mask(MaskCmd::Redo)).unwrap();
    assert_eq!(s.persist.mask.polygons, vec![square.clone()]);
    assert!(!s.persist.mask.band);
    assert_eq!(failed(&s), 1);
    assert!(s.unsaved().unwrap().markers);
    let kept = MaskFile::from_value(s.doc.as_ref().unwrap().view_mask.as_ref().unwrap()).unwrap();
    assert_eq!(kept.polygons, vec![square.clone()]);
    // a new edit lets what was undone go
    s.apply(mask(MaskCmd::ClearPolygons)).unwrap();
    assert!((s.edits.count(Tool::Mask).1 == 0));
    assert!(s.apply(mask(MaskCmd::Redo)).is_err());
    s.apply(mask(MaskCmd::Undo)).unwrap();
    assert_eq!(s.persist.mask.polygons, vec![square]);

    // at most UNDO_MAX kept
    for k in 0..wireskein_view::undo::MAX + 10 {
        s.apply(mask(MaskCmd::YTol(Some(0.01 * (k + 1) as f64)))).unwrap();
    }
    assert_eq!(s.edits.count(Tool::Mask).0, wireskein_view::undo::MAX);

    // another recording opened: its edits are not undone here
    let other = dir.join("b.wireskein");
    wireskein_io::write::write(&other, &capture(), &[]).unwrap();
    s.apply(Command::SaveMarkers).unwrap();
    s.apply(Command::OpenPath {
        path: other.to_string_lossy().into(),
        part: 0,
    })
    .unwrap();
    assert!((s.edits.count(Tool::Mask).0 == 0));
    assert!((s.edits.count(Tool::Mask).1 == 0));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn the_edits_of_every_tool_undone_in_order() {
    let dir = std::env::temp_dir().join(format!("wireskein-view-edits-undo-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.wireskein");
    wireskein_io::write::write(&path, &capture(), &[]).unwrap();
    let mut s = open_path(&path);
    s.apply(Command::Persist(PersistCmd::Line(Some("Q".into())))).unwrap();
    s.apply(Command::Persist(PersistCmd::Scope(Scope::Whole))).unwrap();
    s.apply(mask(MaskCmd::On(true))).unwrap();
    let markers = |s: &Session| -> Vec<Tick> { s.doc.as_ref().unwrap().markers.iter().map(|m| m.t).collect() };
    let callouts = |s: &Session| s.doc.as_ref().unwrap().callouts.iter().count();

    // a marker, the mask, the marker dragged (many moves: one edit), a callout
    s.apply(Command::AddMarker {
        t: Some(1000),
        name: None,
    })
    .unwrap();
    let id = s.doc.as_ref().unwrap().markers.iter().next().unwrap().id;
    s.apply(mask(MaskCmd::Band(false))).unwrap();
    for t in [1500, 2000, 3000] {
        s.apply(Command::MoveMarker { id, t }).unwrap();
    }
    s.apply(Command::AddCallout {
        t: Some(500),
        line: None,
        text: "a".into(),
        range: None,
    })
    .unwrap();
    assert_eq!(s.edits.undo.len(), 4);
    // a refused edit is not one
    assert!(
        s.apply(Command::RemoveMarker(wireskein_view::markers::MarkerId(99)))
            .is_err()
    );
    assert_eq!(s.edits.undo.len(), 4);

    // undone the last first, whichever tool made it
    s.apply(Command::Undo).unwrap();
    assert_eq!(callouts(&s), 0);
    s.apply(Command::Undo).unwrap();
    assert_eq!(markers(&s), vec![1000]);
    s.apply(Command::Undo).unwrap();
    assert!(s.persist.mask.band);
    s.apply(Command::Undo).unwrap();
    assert!(markers(&s).is_empty());
    assert!(s.apply(Command::Undo).is_err());
    // done again in order; unsaved as the markers are
    s.apply(Command::Redo).unwrap();
    s.apply(Command::Redo).unwrap();
    assert_eq!(markers(&s), vec![1000]);
    assert!(!s.persist.mask.band);
    assert!(s.unsaved().unwrap().markers);
    // the mask's own Undo is in the same order: the edits' Redo does it again
    s.apply(mask(MaskCmd::Undo)).unwrap();
    assert!(s.persist.mask.band);
    s.apply(Command::Redo).unwrap();
    assert!(!s.persist.mask.band);
    s.apply(Command::Redo).unwrap();
    assert_eq!(markers(&s), vec![3000]);
    // a new edit lets what was undone go
    s.apply(Command::RemoveMarker(id)).unwrap();
    assert!(s.edits.redo.is_empty());
    assert!(s.apply(Command::Redo).is_err());
    // by the command's name, as the keys and the palette run it (Ctrl+Z)
    assert_eq!(s.command_for("edit.undo"), Some(Command::Undo));
    s.apply(s.command_for("edit.undo").unwrap()).unwrap();
    assert_eq!(markers(&s), vec![3000]);

    // another recording opened: its edits are not undone here
    let other = dir.join("b.wireskein");
    wireskein_io::write::write(&other, &capture(), &[]).unwrap();
    s.apply(Command::SaveMarkers).unwrap();
    s.apply(Command::OpenPath {
        path: other.to_string_lossy().into(),
        part: 0,
    })
    .unwrap();
    assert!(s.edits.undo.is_empty());
    assert!(s.apply(Command::Undo).is_err());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn the_other_tools_edits_undone_and_a_drag_ended() {
    use wireskein_view::automation::{Action, AutoCmd, Event, Rule};
    use wireskein_view::limits::Quantity;
    use wireskein_view::pattern::PatternCmd;
    use wireskein_view::stats::MeasureCmd;
    let dir = std::env::temp_dir().join(format!("wireskein-view-tools-undo-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.wireskein");
    wireskein_io::write::write(&path, &capture(), &[]).unwrap();
    let mut s = open_path(&path);
    let label = |s: &Session| s.layout.style("K").and_then(|c| c.label.clone());

    // the layout: a line renamed, a math line and a threshold line; the app's own layout put in place is not an edit
    s.apply(Command::SetLayout(s.layout.clone())).unwrap();
    assert!(s.edits.undo.is_empty());
    s.apply(Command::RenameChannel {
        key: "K".into(),
        name: Some("flat".into()),
    })
    .unwrap();
    s.apply(Command::SetMath {
        name: Some("S".into()),
        expr: "K + Q".into(),
    })
    .unwrap();
    s.apply(Command::SetDerived {
        name: None,
        from: "Q".into(),
        threshold: "0.5".into(),
    })
    .unwrap();
    let digital = |s: &Session| s.doc.as_ref().unwrap().lines.len();
    assert_eq!(digital(&s), 1);
    assert_eq!(s.undo_name(), Some("Change a threshold line"));
    // the measurements: a limit, the lines measured
    s.apply(Command::Measure(MeasureCmd::LimitText {
        line: "Q".into(),
        quantity: Quantity::Frequency,
        min: "900".into(),
        max: "1.1k".into(),
    }))
    .unwrap();
    s.apply(Command::Measure(MeasureCmd::Lines(Some(vec!["Q".into()]))))
        .unwrap();
    // turning the table on: not an edit
    s.apply(Command::Measure(MeasureCmd::On(true))).unwrap();
    // the pattern: a stage added
    s.apply(Command::Pattern(PatternCmd::AddStage)).unwrap();
    // a rule
    s.apply(Command::Auto(AutoCmd::Add(Rule {
        name: "n".into(),
        on: Event::CaptureEnd,
        at_least: None,
        every: None,
        times: None,
        when: None,
        then: vec![Action::Notify("x".into())],
        enabled: true,
    })))
    .unwrap();
    // the rules the app kept put in place: not an edit
    s.apply(Command::Auto(AutoCmd::SetRules(s.auto.rules.clone()))).unwrap();
    assert_eq!(s.edits.undo.len(), 7);
    assert_eq!(s.undo_name(), Some("Change the rules"));

    // undone in turn
    s.apply(Command::Undo).unwrap();
    assert!(s.auto.rules.is_empty() && s.auto.states.is_empty());
    s.apply(Command::Undo).unwrap();
    assert!(s.pattern.stages.is_empty());
    s.apply(Command::Undo).unwrap();
    assert_eq!(s.measures.lines, None);
    s.apply(Command::Undo).unwrap();
    assert_eq!(s.measures.setup.limit("Q", Quantity::Frequency), None);
    s.apply(Command::Undo).unwrap();
    // (the one made as the recording was opened is back in its place)
    assert!(s.layout.derived.len() == 1 && s.layout.derived[0].auto);
    assert_eq!(digital(&s), 1);
    s.apply(Command::Undo).unwrap();
    assert!(s.layout.math.is_empty());
    assert!(!s.doc.as_ref().unwrap().analog.iter().any(|a| a.name == "S"));
    assert_eq!(s.redo_name(), Some("Change a math line"));
    s.apply(Command::Undo).unwrap();
    assert_eq!(label(&s), None);
    assert!(s.apply(Command::Undo).is_err());
    // done again: the math line made again, the rule back
    for _ in 0..7 {
        s.apply(Command::Redo).unwrap();
    }
    assert_eq!(label(&s).as_deref(), Some("flat"));
    assert!(s.doc.as_ref().unwrap().analog.iter().any(|a| a.name == "S"));
    assert_eq!(digital(&s), 1);
    assert!(s.measures.setup.limit("Q", Quantity::Frequency).is_some());
    assert_eq!(s.pattern.stages.len(), 1);
    assert_eq!(s.auto.rules.len(), 1);
    assert_eq!(s.auto.states.len(), 1);

    // a drag of an analog lane's scale: its moves one edit until the frontend says it ended
    let range = |s: &Session| s.layout.style("Q").and_then(|c| c.range);
    let at = s.edits.undo.len();
    for _ in 0..3 {
        s.apply(Command::ScaleAnalog {
            key: "Q".into(),
            zoom: 1.0,
            at: 0.5,
            pan: 0.1,
        })
        .unwrap();
    }
    s.apply(Command::EndDrag).unwrap();
    let after_one = range(&s);
    s.apply(Command::ScaleAnalog {
        key: "Q".into(),
        zoom: 1.0,
        at: 0.5,
        pan: 0.1,
    })
    .unwrap();
    assert_eq!(s.edits.undo.len(), at + 2);
    assert_eq!(s.undo_name(), Some("Change a line's look"));
    s.apply(Command::Undo).unwrap();
    assert_eq!(range(&s), after_one);
    s.apply(Command::Undo).unwrap();
    assert_eq!(range(&s), None);

    // two drags of one marker, the end said between: two edits
    s.apply(Command::AddMarker {
        t: Some(1000),
        name: None,
    })
    .unwrap();
    let id = s.doc.as_ref().unwrap().markers.iter().next().unwrap().id;
    let t = |s: &Session| s.doc.as_ref().unwrap().markers.get(id).map(|m| m.t);
    s.apply(Command::MoveMarker { id, t: 1500 }).unwrap();
    s.apply(Command::MoveMarker { id, t: 2000 }).unwrap();
    s.apply(Command::EndDrag).unwrap();
    s.apply(Command::MoveMarker { id, t: 3000 }).unwrap();
    assert_eq!(s.undo_name(), Some("Move a marker"));
    s.apply(Command::Undo).unwrap();
    assert_eq!(t(&s), Some(2000));
    s.apply(Command::Undo).unwrap();
    assert_eq!(t(&s), Some(1000));
    s.apply(Command::Undo).unwrap();
    assert_eq!(t(&s), None);
    // the journal keeps at most its MAX, the mask's among them
    for k in 0..wireskein_view::undo::MAX + 5 {
        s.apply(mask(MaskCmd::YTol(Some(0.01 * (k + 1) as f64)))).unwrap();
    }
    assert_eq!(s.edits.count(Tool::Mask).0, wireskein_view::undo::MAX);
    std::fs::remove_dir_all(&dir).ok();
}

/// A note added is undone by a note that withdraws it (notes are never rewritten nor removed, wireskein-format
/// §5), done again by withdrawing the withdrawal; a key bound undone and done again, on any recording.
#[test]
fn a_note_undone_by_a_withdrawal_and_a_key_bound_undone() {
    use wireskein_view::markers::withdrawn;
    let dir = std::env::temp_dir().join(format!("wireskein-view-notes-undo-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.wireskein");
    wireskein_io::write::write(&path, &capture(), &[]).unwrap();
    let mut s = open_path(&path);
    let notes = |s: &Session| s.doc.as_ref().unwrap().notes.clone();
    for text in ["first", "second"] {
        s.apply(Command::AddNote { text: text.into() }).unwrap();
    }
    assert_eq!(s.undo_name(), Some("Add a note"));
    // undone: a third note withdraws the second, written to the file
    s.apply(Command::Undo).unwrap();
    let n = notes(&s);
    assert_eq!(n.len(), 3);
    assert_eq!(n[2].withdraws(), Some(2));
    assert_eq!(withdrawn(&n), [false, true, false]);
    assert_eq!(wireskein_io::attach::notes(&path).unwrap().len(), 3);
    // done again: the withdrawal withdrawn, the second note stands again
    assert_eq!(s.redo_name(), Some("Add a note"));
    s.apply(Command::Redo).unwrap();
    let n = notes(&s);
    assert_eq!(n[3].withdraws(), Some(3));
    assert_eq!(withdrawn(&n), [false, false, true, false]);
    // undone twice: the second withdrawn again, then the first
    s.apply(Command::Undo).unwrap();
    s.apply(Command::Undo).unwrap();
    let n = notes(&s);
    assert_eq!(withdrawn(&n), [true, true, false, true, false, false]);
    assert_eq!(n[5].withdraws(), Some(1));
    assert!(s.apply(Command::Undo).is_err(), "nothing more");
    // read again from the file as written
    let again = open_path(&path);
    assert_eq!(withdrawn(&again.doc.as_ref().unwrap().notes), withdrawn(&n));

    // the file read again: its edits before cannot be put back, and are not offered
    s.ask_unsaved = false;
    s.apply(Command::AddMarker { t: Some(5), name: None }).unwrap();
    assert_eq!(s.undo_name(), Some("Add a marker"));
    s.apply(Command::Reload).unwrap();
    assert_eq!(s.undo_name(), None);

    // a key bound and unbound, undone and done again
    let k = wireskein_view::KeyChord::parse("Shift+N").unwrap();
    let before = s.keymap.clone();
    s.apply(Command::BindKey {
        chord: k.clone(),
        id: "view.fit".into(),
    })
    .unwrap();
    assert_eq!(s.undo_name(), Some("Change a key"));
    assert_eq!(s.command_for_key(&k), Some(Command::Fit));
    s.apply(Command::UnbindKey(k.clone())).unwrap();
    assert_eq!(s.command_for_key(&k), None);
    s.apply(Command::Undo).unwrap();
    assert_eq!(s.command_for_key(&k), Some(Command::Fit));
    // session-wide: undone on another recording too
    let mut other = open_path(&path);
    other.edits = s.edits.clone();
    other.keymap = s.keymap.clone();
    other.apply(Command::Undo).unwrap();
    assert_eq!(other.keymap, before);
    other.apply(Command::Redo).unwrap();
    assert_eq!(other.command_for_key(&k), Some(Command::Fit));
    std::fs::remove_dir_all(&dir).ok();
}
