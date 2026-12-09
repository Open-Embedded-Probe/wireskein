//! The mask kept with the recording (`view/mask.json`, wireskein-format §5.11): a polygon's corners moved and taken
//! away one at a time, the polygons and the band kept unsaved as markers are, written with them, read again when the
//! file is opened (the persistence's line with them), carried into a range written out.

#![cfg(feature = "native")]

use wireskein_view::command::Command;
use wireskein_view::mask::{MaskCmd, MaskFile, Polygon};
use wireskein_view::persist::PersistCmd;
use wireskein_view::stats::Scope;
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
