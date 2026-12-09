//! The persistence and XY panels as the desktop app draws them, without a window (`App::panel_image`: egui on a
//! surface of its own, filled on the CPU): on a made-up recording of a sine with one glitch and a cosine whose phase
//! drifts, the pixels of each thing the panels draw looked for in their colours (the sweeps, the mask's band and the
//! samples outside it, the trigger's level; the points coloured by time, the two cursors). With WIRESKEIN_PICTURES
//! set to a directory, the pictures are written there as PNG to look at.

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

fn harness(app: App) -> Harness<'static, App> {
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
