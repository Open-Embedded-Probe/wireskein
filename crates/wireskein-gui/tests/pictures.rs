//! The persistence and XY panels as the desktop app draws them, without a window (`App::panel_image`: egui on a
//! surface of its own, filled on the CPU): on a made-up recording of a sine with one glitch and a cosine whose phase
//! drifts, the pixels of each thing the panels draw looked for in their colours (the sweeps, the mask's band and the
//! samples outside it, the trigger's level; the points coloured by time, the two cursors). With WIRESKEIN_PICTURES
//! set to a directory, the pictures are written there as PNG to look at. The mask's polygons edited by the pointer on
//! the grid as a user would.

use eframe::egui::{self, Color32};
use egui_kittest::Harness;
use wireskein_gui::App;
use wireskein_gui::app::Tab;
use wireskein_gui::args::Args;
use wireskein_view::command::Command;
use wireskein_view::mask::{MaskCmd, Polygon};
use wireskein_view::persist::{PersistCmd, YScale};
use wireskein_view::stats::Scope;
use wireskein_view::xy::{TIME_COLORS, XyCmd};

const TICKS: i64 = 40_960;

fn args() -> Args {
    Args {
        lines: 4,
        size: (1200.0, 800.0),
        no_config: true,
        ..Default::default()
    }
}

fn harness(mut app: App) -> Harness<'static, App> {
    // (folded at first: here what is on the band is pressed)
    app.s.screen.folded = false;
    Harness::builder()
        .with_size(egui::vec2(1200.0, 800.0))
        .with_max_steps(10_000)
        .with_accessibility_check(false)
        .build_ui_state(|ui, app: &mut App| app.frame(ui), app)
}

fn settle(h: &mut Harness<'static, App>) {
    for _ in 0..400 {
        h.step();
        if !h.state().s.busy() {
            break;
        }
    }
    h.run_steps(3);
}

/// "S": a sine of 1 V at 1 kHz with a little noise and one glitch up to 0.9 V in a low half, a sample every 10 ticks of
/// 1 MHz; "C": a cosine of 1 kHz whose phase drifts by a quarter turn over the recording.
fn recording(path: &std::path::Path) {
    let tau = std::f64::consts::TAU;
    let n = (TICKS / 10) as usize;
    let noise = |k: usize| ((k.wrapping_mul(2_654_435_761) >> 7) % 1000) as f64 / 1000.0 - 0.5;
    let s: Vec<f64> = (0..n)
        .map(|k| {
            let t = k as f64 * 1e-5;
            if (2075..2079).contains(&k) {
                0.9
            } else {
                (tau * 1e3 * t).sin() + 0.02 * noise(k)
            }
        })
        .collect();
    let c: Vec<f64> = (0..n)
        .map(|k| {
            let t = k as f64 * 1e-5;
            (tau * 1e3 * t + tau / 4.0 * k as f64 / n as f64).cos()
        })
        .collect();
    let analog = |name: &str, values: Vec<f64>| wireskein_io::Analog {
        name: name.into(),
        encoding: "analog-f32".into(),
        rate_hz: (100_000, 1),
        t0_ticks: (0, 1),
        width: 32,
        value_bits: None,
        zero: None,
        scale_nv: None,
        unit: "V".into(),
        values,
        acquisition: Default::default(),
    };
    let part = wireskein_io::Part {
        part: 0,
        parts: None,
        ticks: TICKS,
        tick0: Some(0),
        meta: Default::default(),
        lines: vec![],
        events: vec![],
        analog: vec![analog("S", s), analog("C", c)],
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
    wireskein_io::write::write(path, &cap, &[]).unwrap();
}

/// The pixels within `tol` of a colour in each channel.
fn count(px: &[u8], c: Color32, tol: i32) -> usize {
    px.chunks(4)
        .filter(|p| {
            [c.r(), c.g(), c.b()]
                .iter()
                .zip(p.iter())
                .all(|(a, b)| (*a as i32 - *b as i32).abs() <= tol)
        })
        .count()
}

/// A picture written to WIRESKEIN_PICTURES when it is set.
fn keep(name: &str, (px, w, h): &(Vec<u8>, u32, u32)) {
    if let Some(dir) = std::env::var_os("WIRESKEIN_PICTURES") {
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(name), wireskein_gui::png::encode(*w, *h, px)).unwrap();
    }
}

#[test]
fn the_persistence_and_xy_panels_drawn() {
    let dir = std::env::temp_dir().join(format!("wireskein-gui-pictures-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("sine.wireskein");
    recording(&path);
    let mut h = harness(App::headless(args()));
    settle(&mut h);
    h.state_mut().open_path(&path.to_string_lossy());
    settle(&mut h);
    let app = h.state_mut();
    let pal = app.u.pal;
    // the persistence of S over the whole part, on the lane's scale, the mask on: the glitch's sweeps fail
    for c in [
        PersistCmd::Scope(Scope::Whole),
        PersistCmd::Y(YScale::Lane),
        PersistCmd::Periods(2),
        PersistCmd::Mask(MaskCmd::On(true)),
    ] {
        app.s.apply(Command::Persist(c)).unwrap();
    }
    let m = app.s.persist_view().unwrap().mask.clone().unwrap();
    assert!(m.failed >= 1 && m.failed <= 3 && m.tested > 30, "{}", m.count_text());
    let pic = app.panel_image(&Tab::Persist, (720.0, 560.0), 1.0);
    keep("persist.png", &pic);
    let (px, w, ht) = &pic;
    assert_eq!(px.len(), (*w * *ht * 4) as usize);
    // the sweeps in the accent colour (the brightest of them as it is), the band in the passing colour, the glitch's
    // samples in the failing one
    assert!(count(px, pal.accent, 40) > 200, "sweeps: {}", count(px, pal.accent, 40));
    assert!(count(px, pal.pass, 60) > 100, "band: {}", count(px, pal.pass, 60));
    let outside = count(px, pal.fail, 60);
    assert!(outside > 0, "outside: {outside}");
    // the three failed: the two sweeps with the glitch in them and the one the glitch's own rising crossing started (a
    // runt's trigger, the whole sweep a quarter period off); a holdoff of 800 us after each crossing taken (the glitch
    // is 750 us after the rise before it) leaves the glitch's crossing out, the other two fail as before
    assert_eq!((m.failed, m.tested), (3, 40), "{}", m.count_text());
    app.s
        .apply(Command::Persist(PersistCmd::HoldoffText("800 us".into())))
        .unwrap();
    let v = app.s.persist_view().unwrap();
    let m = v.mask.clone().unwrap();
    assert_eq!((m.failed, m.tested, v.held), (2, 39, 1), "{}", m.count_text());
    let pic = app.panel_image(&Tab::Persist, (720.0, 560.0), 1.0);
    keep("persist-holdoff.png", &pic);
    let (px, _, _) = &pic;
    let held = count(px, pal.fail, 60);
    assert!(
        held > 0 && held < outside,
        "outside with the holdoff: {held} (without: {outside})"
    );
    app.s.apply(Command::Persist(PersistCmd::Holdoff(None))).unwrap();
    // a polygon drawn by hand over the whole height of a strip a twentieth of the sweep wide, the band not tested:
    // every sweep goes through it and fails; its outline and the samples in it in the failing colour, the band's
    // edges gone
    let (lo, hi) = (v.lo, v.hi);
    for c in [
        MaskCmd::Band(false),
        MaskCmd::AddPolygon(Polygon(vec![[0.55, lo], [0.60, lo], [0.60, hi], [0.55, hi]])),
    ] {
        app.s.apply(Command::Persist(PersistCmd::Mask(c))).unwrap();
    }
    let m = app.s.persist_view().unwrap().mask.clone().unwrap();
    assert_eq!(m.failed, m.tested, "{}", m.count_text());
    let pic = app.panel_image(&Tab::Persist, (720.0, 560.0), 1.0);
    keep("persist-polygon.png", &pic);
    let (px, _, _) = &pic;
    let in_polygon = count(px, pal.fail, 60);
    assert!(
        in_polygon > outside,
        "in the polygon: {in_polygon} (outside the band: {outside})"
    );
    for c in [MaskCmd::ClearPolygons, MaskCmd::Band(true)] {
        app.s.apply(Command::Persist(PersistCmd::Mask(c))).unwrap();
    }
    // S against C over the whole part, coloured by time, the cursors on two points
    for c in [
        XyCmd::X(Some("S".into())),
        XyCmd::Y(Some("C".into())),
        XyCmd::Scope(Scope::Whole),
        XyCmd::TimeColor(true),
        XyCmd::CursorAt {
            which: 0,
            u: 1.0,
            w: 0.5,
        },
        XyCmd::CursorAt {
            which: 1,
            u: 0.5,
            w: 1.0,
        },
    ] {
        app.s.apply(Command::Xy(c)).unwrap();
    }
    assert!(app.s.xy.cursors.iter().all(|c| c.is_some()));
    let pic = app.panel_image(&Tab::Xy, (560.0, 720.0), 1.0);
    keep("xy.png", &pic);
    let (px, _, _) = &pic;
    let rgb = |[r, g, b]: [u8; 3]| Color32::from_rgb(r, g, b);
    for (i, c) in TIME_COLORS.iter().enumerate() {
        assert!(
            count(px, rgb(*c), 30) > 20,
            "time colour {i}: {}",
            count(px, rgb(*c), 30)
        );
    }
    for (i, c) in pal.cursor.iter().enumerate() {
        assert!(count(px, *c, 40) > 20, "cursor {i}: {}", count(px, *c, 40));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A pointer pressed at `from`, moved to `to` in steps and let go there (with `mods` held: Ctrl for a copy).
fn drag(h: &mut Harness<'static, App>, from: egui::Pos2, to: egui::Pos2, mods: egui::Modifiers) {
    h.input_mut().events.push(egui::Event::ModifiersChanged(mods));
    let press = |h: &mut Harness<'static, App>, p: egui::Pos2, pressed: bool| {
        h.input_mut().events.push(egui::Event::PointerMoved(p));
        h.input_mut().events.push(egui::Event::PointerButton {
            pos: p,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: mods,
        });
        h.step();
    };
    press(h, from, true);
    for k in 1..=8 {
        let p = from + (to - from) * (k as f32 / 8.0);
        h.input_mut().events.push(egui::Event::PointerMoved(p));
        h.step();
    }
    press(h, to, false);
    h.input_mut()
        .events
        .push(egui::Event::ModifiersChanged(Default::default()));
    h.run_steps(3);
}

/// A click of `button` at `p`.
fn click_at(h: &mut Harness<'static, App>, p: egui::Pos2, button: egui::PointerButton) {
    for pressed in [true, false] {
        h.input_mut().events.push(egui::Event::PointerMoved(p));
        h.input_mut().events.push(egui::Event::PointerButton {
            pos: p,
            button,
            pressed,
            modifiers: Default::default(),
        });
        h.step();
    }
    h.run_steps(3);
}

/// The persistence panel's grid as the desktop app senses it, its mask's polygons edited by the pointer as a user
/// would (gui study §18.107's remaining test): a corner dragged moves it, a drag inside a polygon moves it whole,
/// with Ctrl (⌘) a copy, a click on an edge adds a corner there, a right click on a corner takes it away. Each
/// checked against where the pointer went on the grid (`ToolsUi::persist_grid`, the rect it was drawn in).
#[test]
fn the_mask_s_polygons_edited_by_the_pointer_on_the_grid() {
    let dir = std::env::temp_dir().join(format!("wireskein-gui-mask-drag-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("sine.wireskein");
    recording(&path);
    let mut a = args();
    a.size = (1400.0, 1400.0);
    let mut h = Harness::builder()
        .with_size(egui::vec2(1400.0, 1400.0))
        .with_max_steps(10_000)
        .with_accessibility_check(false)
        .build_ui_state(|ui, app: &mut App| app.frame(ui), App::headless(a));
    settle(&mut h);
    h.state_mut().open_path(&path.to_string_lossy());
    settle(&mut h);
    {
        let app = h.state_mut();
        app.show_tab(Tab::Persist);
        for c in [
            PersistCmd::Scope(Scope::Whole),
            PersistCmd::Y(YScale::Lane),
            PersistCmd::Periods(2),
            PersistCmd::Mask(MaskCmd::On(true)),
            PersistCmd::Mask(MaskCmd::Band(false)),
        ] {
            app.s.apply(Command::Persist(c)).unwrap();
        }
        let v = app.s.persist_view().unwrap();
        let (lo, hi) = (v.lo, v.hi);
        let at = |k: f64| lo + k * (hi - lo);
        // a box across 0.2 to 0.3 of the sweep, from 0.6 to 0.8 of the grid's height up
        let b = Polygon(vec![[0.2, at(0.6)], [0.3, at(0.6)], [0.3, at(0.8)], [0.2, at(0.8)]]);
        app.s
            .apply(Command::Persist(PersistCmd::Mask(MaskCmd::AddPolygon(b))))
            .unwrap();
    }
    // (the band folded: its room given to what is under the waveform; the area below as tall as its edge can be
    // dragged, the whole grid in sight: a tool has the lists' height as it opens)
    h.state_mut().s.screen.folded = true;
    h.state_mut().u.sizes.list = 0.7;
    settle(&mut h);
    let r = h.state().t.tools.persist_grid.expect("the grid drawn");
    assert!(r.width() > 200.0 && r.bottom() < 1400.0, "{r:?}");
    let v = h.state().s.persist_view().unwrap();
    let (lo, hi) = (v.lo, v.hi);
    // a point on the grid as the polygons hold theirs, and back
    let px = |[x, y]: [f64; 2]| egui::pos2(r.left() + x as f32 * r.width(), r.top() + v.y_of(y) as f32 * r.height());
    let value = |p: egui::Pos2| {
        let y = ((p.y - r.top()) / r.height()) as f64;
        [((p.x - r.left()) / r.width()) as f64, hi - y * (hi - lo)]
    };
    let polys = |h: &Harness<'static, App>| h.state().s.persist.mask.polygons.clone();
    // the pointer's resolution: a point across and down, as values
    let (dx, dy) = (1.5 / r.width() as f64, 1.5 * (hi - lo) / r.height() as f64);
    let near = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).abs() <= dx && (a[1] - b[1]).abs() <= dy;

    // a corner dragged: left 30 points and down 20, where the pointer was let go
    let c0 = polys(&h)[0].0[0];
    let to = px(c0) + egui::vec2(-30.0, 20.0);
    drag(&mut h, px(c0), to, Default::default());
    let p = polys(&h);
    assert_eq!(p.len(), 1);
    assert!(near(p[0].0[0], value(to)), "{:?} / {:?}", p[0].0[0], value(to));
    assert_eq!(
        &p[0].0[1..],
        &[
            [0.3, lo + 0.6 * (hi - lo)],
            [0.3, lo + 0.8 * (hi - lo)],
            [0.2, lo + 0.8 * (hi - lo)]
        ]
    );

    // a drag inside it: moved whole, 0.2 of the sweep right and 15 points up, its shape kept
    let before = polys(&h)[0].clone();
    let inside = px([0.27, lo + 0.7 * (hi - lo)]);
    let by = egui::vec2(0.2 * r.width(), -15.0);
    drag(&mut h, inside, inside + by, Default::default());
    let p = polys(&h);
    assert_eq!(p.len(), 1);
    let shift = [
        by.x as f64 / r.width() as f64,
        -(by.y as f64) * (hi - lo) / r.height() as f64,
    ];
    for (a, b) in p[0].0.iter().zip(&before.0) {
        assert!(near([a[0] - b[0], a[1] - b[1]], shift), "{a:?} from {b:?} by {shift:?}");
    }

    // with Ctrl: a copy 0.1 of the sweep left, the first where it was
    let first = polys(&h)[0].clone();
    let inside = px([0.47, lo + 0.7 * (hi - lo) + shift[1]]);
    let by = egui::vec2(-0.1 * r.width(), 0.0);
    drag(&mut h, inside, inside + by, egui::Modifiers::COMMAND);
    let p = polys(&h);
    assert_eq!(p.len(), 2, "copied");
    assert_eq!(p[0], first);
    for (a, b) in p[1].0.iter().zip(&first.0) {
        assert!(near([a[0] - b[0], a[1] - b[1]], [-0.1, 0.0]), "{a:?} from {b:?}");
    }

    // the grid as drawn now (the panel's rows above it may have grown with the copy)
    let r = h.state().t.tools.persist_grid.expect("the grid drawn");
    let px = |[x, y]: [f64; 2]| egui::pos2(r.left() + x as f32 * r.width(), r.top() + v.y_of(y) as f32 * r.height());
    // a click in the middle of the copy's second edge (from its corner 1 to 2): a corner added there
    let c = &p[1].0;
    let mid = [(c[1][0] + c[2][0]) / 2.0, (c[1][1] + c[2][1]) / 2.0];
    click_at(&mut h, px(mid), egui::PointerButton::Primary);
    let p = polys(&h);
    assert_eq!(p[1].0.len(), 5, "{:?}", p[1]);
    assert!(near(p[1].0[2], mid), "{:?} / {mid:?}", p[1].0[2]);
    assert_eq!(p[0], first);

    // a right click on that corner: taken away again
    click_at(&mut h, px(p[1].0[2]), egui::PointerButton::Secondary);
    let p = polys(&h);
    assert_eq!(p[1].0.len(), 4, "{:?}", p[1]);
    assert!(!p[1].0.iter().any(|x| near(*x, mid)));
    let _ = std::fs::remove_dir_all(&dir);
}
