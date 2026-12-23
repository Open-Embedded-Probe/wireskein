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
    capture_of(10_000, vec![line("clk", clk), line("g", vec![3000, 3100, 5000, 5002])])
}

fn capture_of(ticks: Tick, lines: Vec<wireskein_io::Line>) -> wireskein_io::Capture {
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
        range: None,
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
        range: None,
    })
    .unwrap();
    // a line not there refused
    assert!(
        s.apply(Command::AddCallout {
            t: Some(1),
            line: Some("nope".into()),
            text: "x".into(),
            range: None,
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
fn a_callout_over_a_range_coloured_pointed_and_cut() {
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
    s.apply(Command::Resize { width: 1000.0 }).unwrap();
    s.apply(Command::Fit).unwrap();
    // over the selection (the palette's callout.add_range); none without one
    assert!(s.command_for("callout.add_range").is_none());
    s.apply(Command::SelectRange { t0: 3000, t1: 3100 }).unwrap();
    let mut add = s.command_for("callout.add_range").unwrap();
    if let Command::AddCallout { line, .. } = &mut add {
        *line = Some("g".into());
    }
    s.apply(add).unwrap();
    let c = s.doc.as_ref().unwrap().callouts.iter().next().unwrap().clone();
    assert_eq!((c.t, c.end, c.tip_t()), (3000, Some(3100), 3050.0));
    // drawn: the tip at the middle, the band from its start to its end on g's lane
    let scene = s.scene(V, 7.0).unwrap();
    let shape = scene.callouts.iter().find(|x| x.id == c.id).unwrap().clone();
    let vp = scene.viewport;
    assert_eq!(shape.tip.0, vp.x_of(3050.0));
    assert_eq!(shape.span, Some((vp.x_of(3000.0), vp.x_of(3100.0))));
    let g = s.doc.as_ref().unwrap().line_index("g").unwrap();
    let lane = scene
        .lanes
        .iter()
        .find(|l| l.lane.kind == wireskein_view::layout::LaneKind::Digital(g))
        .unwrap();
    assert_eq!(shape.lane, Some((lane.y, lane.lane.height)));
    // pointed elsewhere: its middle there, its length kept
    s.apply(Command::PointCallout {
        id: c.id,
        t: 6000,
        line: None,
    })
    .unwrap();
    let d = s.doc.as_ref().unwrap().callouts.get(c.id).unwrap().clone();
    assert_eq!((d.t, d.end, d.line), (5950, Some(6050), None));
    // a colour; one tick again (the middle); a range again; an empty one refused
    s.apply(Command::SetCalloutColor {
        id: c.id,
        color: Some(wireskein_view::layout::Rgba([0, 128, 255, 255])),
    })
    .unwrap();
    s.apply(Command::SetCalloutRange { id: c.id, range: None }).unwrap();
    let d = s.doc.as_ref().unwrap().callouts.get(c.id).unwrap().clone();
    assert_eq!(
        (d.t, d.end, d.color.map(|c| c.hex())),
        (6000, None, Some("#0080ff".into()))
    );
    s.apply(Command::SetCalloutRange {
        id: c.id,
        range: Some((7000, 9000)),
    })
    .unwrap();
    assert!(
        s.apply(Command::SetCalloutRange {
            id: c.id,
            range: Some((5, 5))
        })
        .is_err()
    );
    // written as the file has it, and cut as a marker's span (its end at the cut's end)
    let j = s.doc.as_ref().unwrap().callouts.to_file(None);
    assert_eq!(
        (j[0].get("t"), j[0].get("end"), j[0].get("color").s()),
        (
            &wireskein_io::j::J::Int(7000),
            &wireskein_io::j::J::Int(9000),
            Some("#0080ff")
        )
    );
    s.apply(Command::SelectRange { t0: 5000, t1: 8000 }).unwrap();
    s.apply(Command::CropToRange).unwrap();
    let d = s.doc.as_ref().unwrap().callouts.iter().next().unwrap().clone();
    assert_eq!((d.t, d.end), (2000, Some(3000)));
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
            range: None,
        })
        .unwrap();
    }
    s.apply(Command::SelectRange { t0: 5000, t1: 9000 }).unwrap();
    // (the capture open is not saved: asked first)
    s.apply(Command::CropToRange).unwrap();
    let d = s.doc.as_ref().unwrap();
    let kept: Vec<_> = d
        .callouts
        .iter()
        .map(|c| (c.t, c.line.clone(), c.text.clone()))
        .collect();
    assert_eq!(kept, [(1000, Some("clk".to_string()), "b".to_string())]);
}

#[test]
fn a_callouts_box_resized_and_its_arrows_to_the_picked_lines() {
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
    s.apply(Command::Resize { width: 1000.0 }).unwrap();
    s.apply(Command::Fit).unwrap();
    s.apply(Command::AddCallout {
        t: Some(3000),
        line: Some("g".into()),
        text: "glitch".into(),
        range: None,
    })
    .unwrap();
    let id = s.doc.as_ref().unwrap().callouts.iter().next().unwrap().id;
    // no line picked: no arrow to add
    assert!(s.apply(Command::AddCalloutArrows(id)).is_err());
    // its box's corner dragged: larger, its upper left corner where it was; narrower than its text: wrapped
    let scene = s.scene(V, 7.0).unwrap();
    let now = scene.callouts[0].clone();
    let corner = callout_at(&scene.callouts, now.bx[2], now.bx[3]);
    assert_eq!(corner, Some((id, CalloutPart::Corner)));
    for c in wireskein_view::scene::resize_callout(&now, (now.bx[0] + 200.0, now.bx[1] + 80.0)) {
        s.apply(c).unwrap();
    }
    let b = s.scene(V, 7.0).unwrap().callouts[0].bx;
    assert!(
        (b[0] - now.bx[0]).abs() < 1.0 && (b[1] - now.bx[1]).abs() < 1.0,
        "{b:?} {:?}",
        now.bx
    );
    assert!(
        (b[2] - b[0] - 200.0).abs() < 1.0 && (b[3] - b[1] - 80.0).abs() < 1.0,
        "{b:?}"
    );
    for c in wireskein_view::scene::resize_callout(&now, (now.bx[0] + 1.0, now.bx[1] + 1.0)) {
        s.apply(c).unwrap();
    }
    let sh = s.scene(V, 7.0).unwrap().callouts[0].clone();
    let b = sh.bx;
    assert_eq!(b[2] - b[0], wireskein_view::callouts::MIN_W, "{b:?}");
    assert!(
        (b[0] - now.bx[0]).abs() < 1.0 && (b[1] - now.bx[1]).abs() < 1.0,
        "{b:?}"
    );
    // 24 px at 7 a column: 2 columns ("gl", "it", "ch"), the box as tall as the three lines
    assert_eq!(sh.lines, ["gl", "it", "ch"]);
    assert_eq!(b[3] - b[1], 3.0 * wireskein_view::callouts::LINE_PX + 6.0);
    // a width of its own: wrapped at a space
    s.apply(Command::SetCalloutText {
        id,
        text: "a glitch here".into(),
    })
    .unwrap();
    s.apply(Command::ResizeCallout {
        id,
        size: Some((70.0, 16.0)),
    })
    .unwrap();
    assert_eq!(s.scene(V, 7.0).unwrap().callouts[0].lines, ["a glitch", "here"]);
    s.apply(Command::SetCalloutText {
        id,
        text: "glitch".into(),
    })
    .unwrap();
    // back to its text's size
    s.apply(Command::ResizeCallout { id, size: None }).unwrap();
    assert_eq!(s.doc.as_ref().unwrap().callouts.get(id).unwrap().size, None);
    // the lines picked: an arrow to each it does not point at yet, at its time (g is its own: none again)
    s.apply(Command::PickChannels {
        keys: vec!["clk".into(), "g".into()],
    })
    .unwrap();
    s.apply(Command::AddCalloutArrows(id)).unwrap();
    let c = s.doc.as_ref().unwrap().callouts.get(id).unwrap().clone();
    assert_eq!(c.more.len(), 1);
    assert_eq!((c.more[0].t, c.more[0].line.as_deref()), (3000, Some("clk")));
    assert!(s.apply(Command::AddCalloutArrows(id)).is_err());
    // its own colour: drawn so (the first arrow and the box the callout's); back to the callout's; no such arrow
    let red = wireskein_view::layout::Rgba([255, 0, 0, 255]);
    s.apply(Command::SetCalloutArrowColor {
        id,
        k: 0,
        color: Some(red),
    })
    .unwrap();
    let sh = s.scene(V, 7.0).unwrap().callouts[0].clone();
    assert_eq!((sh.more[0].color, sh.color), (Some(red), None));
    let j = s.doc.as_ref().unwrap().callouts.to_file(None);
    assert_eq!(j[0].get("more").list()[0].get("color").s(), Some("#ff0000"));
    s.apply(Command::SetCalloutArrowColor { id, k: 0, color: None })
        .unwrap();
    assert_eq!(s.scene(V, 7.0).unwrap().callouts[0].more[0].color, None);
    assert!(
        s.apply(Command::SetCalloutArrowColor {
            id,
            k: 1,
            color: Some(red)
        })
        .is_err()
    );
    // drawn: its tip on clk's lane, taken by the pointer and dragged elsewhere
    let scene = s.scene(V, 7.0).unwrap();
    let sh = scene.callouts[0].clone();
    assert_eq!(sh.more.len(), 1);
    let m = sh.more[0].tip;
    assert!(sh.more[0].on_line && m.1 != sh.tip.1);
    assert_eq!(callout_at(&scene.callouts, m.0, m.1), Some((id, CalloutPart::More(0))));
    let cmds = s
        .point_callout_arrow(V, &sh, 0, (scene.viewport.x_of(4000.0), sh.tip.1))
        .unwrap();
    for c in cmds {
        s.apply(c).unwrap();
    }
    let c = s.doc.as_ref().unwrap().callouts.get(id).unwrap().clone();
    assert_eq!((c.more[0].t, c.more[0].line.as_deref()), (4000, Some("g")));
    assert_eq!((c.t, c.line.as_deref()), (3000, Some("g")));
    // written with its size and arrows, read back the same
    s.apply(Command::ResizeCallout {
        id,
        size: Some((150.0, 40.0)),
    })
    .unwrap();
    let j = s.doc.as_ref().unwrap().callouts.to_file(None);
    assert_eq!(
        (j[0].get("w"), j[0].get("h")),
        (&wireskein_io::j::J::Int(150), &wireskein_io::j::J::Int(40))
    );
    let back = wireskein_view::callouts::CalloutSet::from_file(&j, 0);
    let r = back.iter().next().unwrap();
    assert_eq!((r.size, r.more.len(), r.more[0].t), (Some((150.0, 40.0)), 1, 4000));
    // cut with a range: the arrows inside kept and moved, those outside left out
    s.apply(Command::PickChannels {
        keys: vec!["clk".into()],
    })
    .unwrap();
    s.apply(Command::AddCalloutArrows(id)).unwrap();
    s.apply(Command::PointCalloutArrow {
        id,
        k: 1,
        t: 9500,
        line: Some("clk".into()),
    })
    .unwrap();
    s.apply(Command::SelectRange { t0: 2000, t1: 6000 }).unwrap();
    s.apply(Command::CropToRange).unwrap();
    let c = s.doc.as_ref().unwrap().callouts.iter().next().unwrap().clone();
    assert_eq!(c.t, 1000);
    assert_eq!(c.more.len(), 1);
    assert_eq!((c.more[0].t, c.more[0].line.as_deref()), (2000, Some("g")));
    // an arrow taken away; one that is not refused
    s.apply(Command::RemoveCalloutArrow { id: c.id, k: 0 }).unwrap();
    assert!(s.apply(Command::RemoveCalloutArrow { id: c.id, k: 0 }).is_err());
}

/// The waveform's menu carries its place: "Cursor A here", a marker and a callout chosen from it go where it was
/// opened (and on the line under it), wherever the pointer is by then (on the menu: the session has been told it
/// left the waveform, or it is over another place).
#[cfg(feature = "native")]
#[test]
fn the_waveform_s_menu_puts_things_where_it_was_opened() {
    use wireskein_view::command::Cursor;
    let dir = std::env::temp_dir().join(format!("wireskein-view-wavemenu-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.wireskein");
    wireskein_io::write::write(&path, &capture(), &[]).unwrap();
    let mut s = open_path(&path);
    let g = s.doc.as_ref().unwrap().line_index("g").unwrap();
    let vp = s.view_by(V).unwrap().vp;
    // a point a fifth along the plot, on g's lane
    let x = vp.width * 0.2;
    let y = (0..2000)
        .map(|k| k as f32)
        .find(|y| s.lane_at(*y).is_some_and(|(_, l)| l == Some(g)))
        .expect("g's lane");
    let want = vp.t_of(x).round() as Tick;
    let middle = vp.t_of(vp.width / 2.0).round() as Tick;
    assert!((want - middle).abs() > 1000, "{want} {middle}");

    for hover in [None, Some(9000.0)] {
        // the pointer has left the waveform, or rests somewhere else
        match hover {
            None => s.apply(Command::HoverEnd).unwrap(),
            Some(t) => s.apply(Command::Hover { t, line: Some(0) }).unwrap(),
        };
        let at = s.place_at(V, x, y).expect("over the plot");
        assert_eq!((at.t.round() as Tick, at.line), (want, Some(g)));
        let menu = s.wave_menu(Some(at));
        assert_eq!(menu.at, Some(at));
        let cmd = |id: &str| {
            let it = menu.items.iter().find(|i| i.id == id).unwrap_or_else(|| panic!("{id}"));
            it.cmd.clone().unwrap_or_else(|| panic!("{id} has nothing to do"))
        };
        let (a, b, m, c) = (cmd("cursor.a"), cmd("cursor.b"), cmd("marker.add"), cmd("callout.add"));
        s.apply(Command::ClearCursors).unwrap();
        s.apply(a).unwrap();
        assert_eq!(s.cursors[Cursor::A as usize], Some(want), "cursor A, hover {hover:?}");
        s.apply(b).unwrap();
        assert_eq!(s.cursors[Cursor::B as usize], Some(want));
        let n = s.doc.as_ref().unwrap().markers.iter().count();
        s.apply(m).unwrap();
        let d = s.doc.as_ref().unwrap();
        assert_eq!(d.markers.iter().count(), n + 1);
        assert_eq!(d.markers.iter().last().unwrap().t, want, "the marker, hover {hover:?}");
        s.apply(c).unwrap();
        let d = s.doc.as_ref().unwrap();
        let co = d.callouts.iter().last().unwrap();
        assert_eq!(
            (co.t, co.line.as_deref()),
            (want, Some("g")),
            "the callout, hover {hover:?}"
        );
    }

    // every entry has a label; one that is not about a place is the catalogue's command
    let menu = s.wave_menu(s.place_at(V, x, y));
    assert!(menu.items.iter().all(|i| !i.label.is_empty()));
    let fit = menu.items.iter().find(|i| i.id == "view.fit").unwrap();
    assert_eq!(fit.cmd, s.command_for("view.fit"));
    // a range selected: the entries about it
    assert!(
        !menu
            .items
            .iter()
            .any(|i| i.id == "callout.add_range" || i.id == "ui.span_marker")
    );
    s.apply(Command::SelectRange { t0: 2000, t1: 4000 }).unwrap();
    let menu = s.wave_menu(s.place_at(V, x, y));
    assert!(menu.items.iter().any(|i| i.id == "callout.add_range"));
    let span = menu.items.iter().find(|i| i.id == "ui.span_marker").unwrap();
    assert_eq!(
        span.cmd,
        Some(Command::AddSpanMarker {
            t0: 2000,
            t1: 4000,
            name: None
        })
    );
    // opened outside the plot (a label): no place; "here" is what the keys mean (the pointer, else the middle)
    assert_eq!(s.place_at(V, -20.0, y), None);
    s.apply(Command::HoverEnd).unwrap();
    assert_eq!(
        s.wave_menu(None).items.iter().find(|i| i.id == "cursor.a").unwrap().cmd,
        Some(Command::CursorHere(Cursor::A))
    );
    std::fs::remove_dir_all(&dir).ok();
}

/// The overview's activity is where the lines change: a line held high adds nothing, two bursts are two hills with
/// nothing between, a clock that never stops is a floor under them (not a wall over them), a single change of a
/// quiet line is one low pixel (not a plateau), and a recording where nothing changes is an empty strip.
#[cfg(feature = "native")]
#[test]
fn the_overview_s_activity_is_where_the_lines_change() {
    let dir = std::env::temp_dir().join(format!("wireskein-view-overview-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    const N: Tick = 1_000_000;
    const W: usize = 1000; // 1000 ticks a pixel
    let open = |name: &str, lines: Vec<wireskein_io::Line>| {
        let path = dir.join(name);
        wireskein_io::write::write(&path, &capture_of(N, lines), &[]).unwrap();
        let mut s = open_path(&path);
        // (the summaries built, as the app's jobs build them)
        while s.step_jobs(1 << 12) {}
        s
    };
    let high = || wireskein_io::Line {
        initial: 1,
        ..line("high", vec![])
    };
    // two bursts of a data line: ticks 100_000..150_000 and 600_000..650_000, a change every 100 ticks
    let bursts: Vec<Tick> = (0..500)
        .map(|k| 100_000 + k * 100)
        .chain((0..500).map(|k| 600_000 + k * 100))
        .collect();
    let hills = |d: &[f32]| {
        // the runs of pixels above nothing
        let mut runs = vec![];
        let mut from = None;
        for (x, &v) in d.iter().enumerate() {
            match (v > 0.0, from) {
                (true, None) => from = Some(x),
                (false, Some(a)) => {
                    runs.push((a, x));
                    from = None;
                }
                _ => {}
            }
        }
        if let Some(a) = from {
            runs.push((a, d.len()));
        }
        runs
    };

    // nothing changes: an empty strip
    let s = open("still.wireskein", vec![high(), line("low", vec![])]);
    let o = s.overview(W).unwrap();
    assert_eq!(o.density.len(), W);
    assert!(o.density.iter().all(|&v| v == 0.0), "a strip of nothing");

    // two bursts: two hills where they are, nothing elsewhere
    let s = open("bursts.wireskein", vec![line("d", bursts.clone())]);
    let alone = s.overview(W).unwrap().density;
    assert_eq!(hills(&alone), [(100, 150), (600, 650)]);
    assert!(alone[100..150].iter().all(|&v| v > 0.9), "{:?}", &alone[100..104]);

    // a line held high beside it: the same strip, pixel for pixel
    let s = open(
        "with-high.wireskein",
        vec![high(), line("d", bursts.clone()), line("low", vec![])],
    );
    assert_eq!(s.overview(W).unwrap().density, alone);

    // a clock that never stops (a change every 2 ticks: 500 a pixel, 100 times the data's) beside it: a floor
    // everywhere, the two hills clear above it
    let clock: Vec<Tick> = (1..N / 2).map(|k| k * 2).collect();
    let s = open(
        "with-clock.wireskein",
        vec![line("clk", clock), line("d", bursts.clone())],
    );
    let d = s.overview(W).unwrap().density;
    let floor = d[300];
    assert!(d.iter().all(|&v| v >= floor - 1e-3), "the clock is everywhere");
    assert!((0.3..0.7).contains(&floor), "{floor}");
    for x in (0..W).filter(|x| !(100..150).contains(x) && !(600..650).contains(x)) {
        assert!((d[x] - floor).abs() < 0.02, "{x}: {}", d[x]);
    }
    assert!(
        d[100..150].iter().chain(&d[600..650]).all(|&v| v > floor + 0.3),
        "{:?}",
        &d[100..104]
    );

    // a quiet line's single change beside the bursts: one pixel, as low as a pixel is drawn, not a plateau
    let s = open(
        "with-one.wireskein",
        vec![line("d", bursts), line("once", vec![400_500])],
    );
    let d = s.overview(W).unwrap().density;
    assert_eq!(hills(&d), [(100, 150), (400, 401), (600, 650)]);
    // (one change against ten a pixel: seen, and clearly lower)
    assert!(
        d[400] >= wireskein_view::overview::LEAST && d[400] < 0.5 * d[100],
        "{} {}",
        d[400],
        d[100]
    );
    std::fs::remove_dir_all(&dir).ok();
}
