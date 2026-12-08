//! Callouts over the waves (`view/callouts.json`, wireskein-format §5.10): put, moved, pointed elsewhere, drawn in
//! the scene, unsaved as markers are, kept in the file and cut with a range.

use wireskein_view::callouts::{DX, DY};
use wireskein_view::command::{Command, ViewId};
use wireskein_view::scene::{CalloutPart, callout_at};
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

fn capture() -> wireskein_io::Capture {
    let clk: Vec<Tick> = (1..1000).map(|k| k * 10).collect();
    let part = wireskein_io::Part {
        part: 0,
        parts: None,
        ticks: 10_000,
        tick0: Some(0),
        meta: Default::default(),
        lines: vec![line("clk", clk), line("g", vec![3000, 3100, 5000, 5002])],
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

#[cfg(feature = "native")]
#[test]
fn callouts_put_moved_pointed_kept_and_cut() {
    let dir = std::env::temp_dir().join(format!("wireskein-view-callouts-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.wireskein");
    wireskein_io::write::write(&path, &capture(), &[]).unwrap();
    let mut s = open_path(&path);
    assert!(s.unsaved().is_none());

    // at the pointer, on the line under it; the default text
    let g = s.doc.as_ref().unwrap().line_index("g").unwrap();
    s.apply(Command::Hover {
        t: 5000.0,
        line: Some(g),
    })
    .unwrap();
    s.apply(Command::AddCallout {
        t: None,
        line: None,
        text: String::new(),
    })
    .unwrap();
    let c = s.doc.as_ref().unwrap().callouts.iter().next().unwrap().clone();
    assert_eq!(
        (c.t, c.line.as_deref(), c.text.as_str(), c.dx, c.dy),
        (5000, Some("g"), "Note", DX, DY)
    );
    assert!(s.unsaved().unwrap().markers);
    // one on the time axis
    s.apply(Command::AddCallout {
        t: Some(8000),
        line: None,
        text: "reset\nhere".into(),
    })
    .unwrap();
    // a line not there refused
    assert!(
        s.apply(Command::AddCallout {
            t: Some(1),
            line: Some("nope".into()),
            text: "x".into(),
        })
        .is_err()
    );

    // in the scene: the tip on g's lane's middle, the box up and to the right; taken by the pointer
    let scene = s.scene(V, 7.0).unwrap();
    let lane = scene
        .lanes
        .iter()
        .find(|l| l.lane.kind == wireskein_view::layout::LaneKind::Digital(g))
        .unwrap();
    let shape = scene.callouts.iter().find(|x| x.id == c.id).unwrap().clone();
    assert_eq!(
        shape.tip,
        (scene.viewport.x_of(5000.0), lane.y + lane.lane.height / 2.0)
    );
    assert!(shape.on_line);
    let mid = ((shape.bx[0] + shape.bx[2]) / 2.0, (shape.bx[1] + shape.bx[3]) / 2.0);
    assert_eq!(mid, (shape.tip.0 + DX, shape.tip.1 + DY));
    assert_eq!(
        callout_at(&scene.callouts, mid.0, mid.1),
        Some((c.id, CalloutPart::Box))
    );
    assert_eq!(
        callout_at(&scene.callouts, shape.tip.0 + 2.0, shape.tip.1),
        Some((c.id, CalloutPart::Tip))
    );
    let axis = scene.callouts.iter().find(|x| x.id != c.id).unwrap();
    assert_eq!((axis.tip.1, axis.on_line), (0.0, false));
    assert_eq!(axis.bx[3] - axis.bx[1], 2.0 * wireskein_view::callouts::LINE_PX + 6.0);

    // the box moved; the tip pointed at clk at 6000, the box left where it was
    s.apply(Command::MoveCallout {
        id: c.id,
        dx: 40.0,
        dy: -50.0,
    })
    .unwrap();
    let scene = s.scene(V, 7.0).unwrap();
    let now = scene.callouts.iter().find(|x| x.id == c.id).unwrap().clone();
    let clk_lane = scene
        .lanes
        .iter()
        .find(|l| l.lane.kind == wireskein_view::layout::LaneKind::Digital(0))
        .unwrap();
    let at = (scene.viewport.x_of(6000.0), clk_lane.y + 3.0);
    for cmd in s.point_callout(V, &now, at).unwrap() {
        s.apply(cmd).unwrap();
    }
    let scene = s.scene(V, 7.0).unwrap();
    let moved = scene.callouts.iter().find(|x| x.id == c.id).unwrap();
    let d = s.doc.as_ref().unwrap().callouts.get(c.id).unwrap().clone();
    assert_eq!((d.t, d.line.as_deref()), (6000, Some("clk")));
    assert!((moved.bx[0] - now.bx[0]).abs() < 1e-3 && (moved.bx[1] - now.bx[1]).abs() < 1e-3);
    s.apply(Command::SetCalloutText {
        id: c.id,
        text: "late ACK".into(),
    })
    .unwrap();

    // kept with the markers, read again
    s.apply(Command::SaveMarkers).unwrap();
    assert!(s.unsaved().is_none());
    let r = open_path(&path);
    let back: Vec<_> = r.doc.as_ref().unwrap().callouts.iter().cloned().collect();
    assert_eq!(back.len(), 2);
    assert_eq!(
        (back[0].t, back[0].line.as_deref(), back[0].text.as_str()),
        (6000, Some("clk"), "late ACK")
    );
    assert_eq!(
        (back[1].t, back[1].line.as_deref(), back[1].text.as_str()),
        (8000, None, "reset\nhere")
    );

    // a range written as a recording: those inside it, at its ticks
    s.apply(Command::SelectRange { t0: 5500, t1: 7000 }).unwrap();
    let out = dir.join("cut.wireskein");
    s.apply(Command::ExportRange {
        path: out.to_string_lossy().into(),
    })
    .unwrap();
    let r = open_path(&out);
    let cut: Vec<_> = r
        .doc
        .as_ref()
        .unwrap()
        .callouts
        .iter()
        .map(|c| (c.t, c.text.clone()))
        .collect();
    assert_eq!(cut, [(500, "late ACK".to_string())]);

    // all gone: the entry written back empty
    let ids: Vec<_> = s.doc.as_ref().unwrap().callouts.iter().map(|c| c.id).collect();
    for id in ids {
        s.apply(Command::RemoveCallout(id)).unwrap();
    }
    assert!(s.apply(Command::RemoveCallout(c.id)).is_err());
    s.apply(Command::SaveMarkers).unwrap();
    let entry = wireskein_io::markers::entries(&path, "view/").unwrap();
    let (_, data) = entry.iter().find(|(n, _)| n == "view/callouts.json").unwrap();
    assert_eq!(wireskein_io::markers::view_callouts_of(data).unwrap().len(), 0);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_cut_in_the_app_keeps_the_callouts_inside() {
    let cap = capture();
    let mut s = Session::new();
    let doc = wireskein_view::document::Document::from_capture(
        cap.clone(),
        "t",
        wireskein_view::document::Source::Memory(std::sync::Arc::new(cap)),
        0,
        &[],
        &[],
    )
    .unwrap();
    s.open(doc);
    for (t, text) in [(1000, "a"), (6000, "b")] {
        s.apply(Command::AddCallout {
            t: Some(t),
            line: Some("clk".into()),
            text: text.into(),
        })
        .unwrap();
    }
    s.apply(Command::SelectRange { t0: 5000, t1: 9000 }).unwrap();
    // (the capture open is not saved: asked first)
    s.apply(Command::CropToRange).unwrap();
    s.apply(Command::Unsaved(wireskein_view::session::Answer::Discard))
        .unwrap();
    let d = s.doc.as_ref().unwrap();
    let kept: Vec<_> = d
        .callouts
        .iter()
        .map(|c| (c.t, c.line.clone(), c.text.clone()))
        .collect();
    assert_eq!(kept, [(1000, Some("clk".to_string()), "b".to_string())]);
}
