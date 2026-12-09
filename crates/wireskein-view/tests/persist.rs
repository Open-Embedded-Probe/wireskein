//! The persistence panel (`Command::Persist`, `Session::persist_view`): an analog line's periods drawn over each
//! other, each rising crossing at the middle. All through `apply`, on a made-up recording of a square wave of 1 V at
//! 1 kHz, a sample every 10 ticks of 1 MHz (100 a period, rising at 50, 150, ...), with one glitch to the middle in
//! the low half of one period (the truth: every sweep on the same cells but the glitch's, which two sweeps hold).

use std::sync::Arc;
use wireskein_view::analog::AnalogLine;
use wireskein_view::command::{Command, UiAction};
use wireskein_view::document::{Document, Source};
use wireskein_view::mask::{MaskCmd, Polygon, X_COLS_DEFAULT};
use wireskein_view::persist::{COLS, PersistCmd, ROWS, Slope, YScale};
use wireskein_view::stats::Scope;
use wireskein_view::{Session, Tick};

const TICKS: Tick = 40_960;
/// the glitch's sample: 25 samples after the fall at 700, 25 before the rise at 750
const GLITCH: usize = 725;

fn doc() -> Document {
    let part = wireskein_io::Part {
        part: 0,
        parts: None,
        ticks: TICKS,
        tick0: Some(0),
        meta: Default::default(),
        lines: vec![],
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
            if k == GLITCH {
                0.5
            } else if k % 100 >= 50 {
                1.0
            } else {
                0.0
            }
        })
        .collect();
    d.analog.push(AnalogLine::new("Q", "V", 0.0, 10.0, sq));
    d.analog
        .push(AnalogLine::new("K", "V", 0.0, 10.0, vec![0.25; (TICKS / 10) as usize]));
    d
}

fn open() -> Session {
    let mut s = Session::new();
    s.open(doc());
    s.apply(Command::Resize { width: 1000.0 }).unwrap();
    s.apply(Command::Fit).unwrap();
    s
}

#[test]
fn a_square_wave_s_periods_over_each_other_its_glitch_faint() {
    let mut s = open();
    assert_eq!(s.command_for("persist.show"), Some(Command::Ui(UiAction::ShowPersist)));
    // the first analog line over the view (nothing selected): 4096 samples, rising at 50 .. 4050 (41 crossings);
    // two periods a sweep, so the first and last (half a sweep, 100 samples, from either end) left out
    let v = s.persist_view().unwrap();
    assert_eq!((v.line.as_str(), v.crossings, v.sweeps, v.step), ("Q", 41, 39, 1));
    assert_eq!(
        (v.period, v.span, v.lo, v.hi, v.truncated),
        (1000.0, 2000.0, 0.0, 1.0, false)
    );
    assert_eq!(v.period_text(1e6), wireskein_view::time::fmt_time(1e-3));
    assert_eq!(v.range_text(), "Q: 0.0000 V … 1.0000 V");
    assert_eq!(
        v.ends_texts(1e6),
        [-1e-3, 0.0, 1e-3].map(wireskein_view::time::fmt_time)
    );
    // the middle row: the edges (every sweep, each in a column or two) and the glitch's way up and down (the two
    // sweeps around it, the crossings at 650 and 750, each in its own columns: once each)
    let mid: Vec<u32> = v.hits[(ROWS / 2) * COLS..(ROWS / 2 + 1) * COLS].to_vec();
    let edges = mid.iter().filter(|&&c| c == 39).count();
    let glitch = mid.iter().filter(|&&c| c > 0 && c < 39).count();
    assert!((4..=8).contains(&edges) && (2..=8).contains(&glitch), "{mid:?}");
    assert!(mid.iter().all(|&c| c <= 2 || c == 39), "{mid:?}");
    // shown faint, but shown; the edges' bright
    let shades = v.shades();
    let row = &shades[(ROWS / 2) * COLS..(ROWS / 2 + 1) * COLS];
    let faint = mid.iter().position(|&c| c > 0 && c < 39).unwrap();
    let bright = mid.iter().position(|&c| c == 39).unwrap();
    assert!(
        row[faint] >= 24 && row[faint] < row[bright],
        "{} {}",
        row[faint],
        row[bright]
    );
    assert_eq!(shades.iter().copied().max(), Some(255));
    // kept until what it is made from changes
    assert!(Arc::ptr_eq(&v, &s.persist_view().unwrap()));
    // three periods a sweep: a wider sweep, fewer of them in the range
    s.apply(Command::Persist(PersistCmd::Periods(3))).unwrap();
    let v = s.persist_view().unwrap();
    assert_eq!((v.span, v.sweeps), (3000.0, 38));
    assert!(s.apply(Command::Persist(PersistCmd::Periods(0))).is_err());
    assert!(s.apply(Command::Persist(PersistCmd::Periods(17))).is_err());
    s.apply(Command::Persist(PersistCmd::Periods(2))).unwrap();
    // a selection of 10 ms around the middle: 10 crossings, 8 whole sweeps
    s.apply(Command::SelectRange { t0: 15_000, t1: 25_000 }).unwrap();
    let v = s.persist_view().unwrap();
    assert_eq!((v.crossings, v.sweeps), (10, 8));
    // the whole part, the selection kept
    s.apply(Command::Persist(PersistCmd::Scope(Scope::Whole))).unwrap();
    assert_eq!(s.persist_view().unwrap().crossings, 41);
}

#[test]
fn a_line_with_no_swing_or_none_chosen_that_is_gone() {
    let mut s = open();
    // a flat line: no crossing, nothing to draw
    s.apply(Command::Persist(PersistCmd::Line(Some("K".into())))).unwrap();
    assert_eq!(s.persist_line().map(|a| a.name.as_str()), Some("K"));
    assert!(s.persist_view().is_none());
    // a line that is not there: refused, the choice kept
    assert!(
        s.apply(Command::Persist(PersistCmd::Line(Some("nope".into()))))
            .is_err()
    );
    assert_eq!(s.persist_line().map(|a| a.name.as_str()), Some("K"));
    // none chosen: the first
    s.apply(Command::Persist(PersistCmd::Line(None))).unwrap();
    assert_eq!(s.persist_view().unwrap().line, "Q");
}

#[test]
fn falling_edges_a_level_of_its_own_and_the_lane_s_scale() {
    let mut s = open();
    // falling: each fall at the middle (at 100, 200, .. 4000: 40 in the view; the last less than half a sweep from
    // the end left out), the same period, the level the middle
    s.apply(Command::Persist(PersistCmd::Slope(Slope::Falling))).unwrap();
    let v = s.persist_view().unwrap();
    assert_eq!(
        (v.slope, v.crossings, v.sweeps, v.period),
        (Slope::Falling, 40, 39, 1000.0)
    );
    assert_eq!(v.level, 0.5);
    // each sweep's middle columns: the fall there, from the top row to the bottom one
    let at = |r: usize| (COLS / 2 - 3..COLS / 2 + 3).map(|c| v.hits[r * COLS + c]).max();
    assert_eq!([0, ROWS / 2, ROWS - 1].map(at), [Some(39); 3]);
    // a level of its own, typed with its unit: at 0.25 V the glitch's way down from 0.5 crosses it too (41); at
    // 0.75 V it does not (it never reaches 0.75 and a tenth of the swing)
    s.apply(Command::Persist(PersistCmd::LevelText("250 mV".into())))
        .unwrap();
    assert_eq!(s.persist.level, Some(0.25));
    let v = s.persist_view().unwrap();
    assert_eq!((v.level, v.crossings), (0.25, 41));
    assert_eq!(v.level_text(), wireskein_view::stats::fmt_value(0.25, "V"));
    assert!((v.y_of(0.25) - 0.75).abs() < 1e-12);
    s.apply(Command::Persist(PersistCmd::LevelText("0.75".into()))).unwrap();
    assert_eq!(s.persist_view().unwrap().crossings, 40);
    // a level outside the swing: nothing crossed; one not a number refused, the level kept
    s.apply(Command::Persist(PersistCmd::Level(Some(2.0)))).unwrap();
    assert!(s.persist_view().is_none());
    assert!(s.apply(Command::Persist(PersistCmd::LevelText("high".into()))).is_err());
    assert_eq!(s.persist.level, Some(2.0));
    // empty: the middle again
    s.apply(Command::Persist(PersistCmd::LevelText(" ".into()))).unwrap();
    assert_eq!(s.persist.level, None);
    s.apply(Command::Persist(PersistCmd::Slope(Slope::Rising))).unwrap();
    // the lane's scale: none set, the line's least and most (the range's here); one set, the grid on it, the range
    // read the same
    s.apply(Command::Persist(PersistCmd::Y(YScale::Lane))).unwrap();
    let v = s.persist_view().unwrap();
    assert_eq!((v.lo, v.hi, v.data), (0.0, 1.0, [0.0, 1.0]));
    s.apply(Command::SetAnalogRange {
        key: "Q".into(),
        range: "-1..3".into(),
    })
    .unwrap();
    let v = s.persist_view().unwrap();
    assert_eq!((v.lo, v.hi, v.data, v.sweeps), (-1.0, 3.0, [0.0, 1.0], 39));
    assert_eq!(v.range_text(), "Q: 0.0000 V … 1.0000 V");
    // the high level half way down, the low one three quarters: nothing above the one or below the other
    let lit = |r: usize| v.hits[r * COLS..(r + 1) * COLS].iter().any(|&n| n > 0);
    let row = |y: f64| ((ROWS - 1) as f64 * y).round() as usize;
    let (high, low) = (row(v.y_of(1.0)), row(v.y_of(0.0)));
    assert_eq!((high, low), (64, 95));
    assert!(lit(high) && lit(low));
    assert!((0..high).all(|r| !lit(r)) && (low + 1..ROWS).all(|r| !lit(r)));
    // a probe of 10: the values ten times, the level as shown (7.5 V: 0.75 of the samples, the glitch not reaching it)
    s.apply(Command::SetAnalogProbe {
        key: "Q".into(),
        probe: "10".into(),
    })
    .unwrap();
    s.apply(Command::Persist(PersistCmd::Level(Some(7.5)))).unwrap();
    let v = s.persist_view().unwrap();
    assert_eq!((v.data, v.level, v.crossings), ([0.0, 10.0], 7.5, 41));
}

fn mask(c: MaskCmd) -> Command {
    Command::Persist(PersistCmd::Mask(c))
}

#[test]
fn the_mask_test_finds_the_glitch_s_two_sweeps() {
    let mut s = open();
    assert!(s.persist_view().unwrap().mask.is_none());
    // over the whole part: the band made from the 39 sweeps; the glitch (at 7250 ticks) in the sweeps about the
    // rises at 6500 and 7500 only, one sample each, 0.45 outside the band of 0 ± 0.05
    s.apply(Command::Persist(PersistCmd::Scope(Scope::Whole))).unwrap();
    s.apply(mask(MaskCmd::On(true))).unwrap();
    let v = s.persist_view().unwrap();
    let m = v.mask.as_ref().unwrap();
    assert_eq!((m.tested, m.failed, m.fail_samples, m.kept), (39, 2, 2, false));
    assert_eq!((m.y_tol, m.x_cols), (0.05, X_COLS_DEFAULT));
    assert_eq!(m.fails.iter().map(|f| f.at).collect::<Vec<_>>(), vec![6500.0, 7500.0]);
    assert!(m.fails.iter().all(|f| f.samples == 1 && (f.worst - 0.45).abs() < 1e-9));
    assert_eq!(m.count_text(), "2 / 39 (2)");
    assert_eq!(m.fail_hits.iter().sum::<u32>(), 2);
    assert!(m.fail_shades().iter().filter(|&&x| x > 0).all(|&x| x >= 96));
    // gone through, the view zoomed in (4 ms) and centred on each: from its middle (20 000) back to 7500, 6500, then
    // none; forward to 7500, then none
    s.apply(Command::ShowRange {
        t0: 18_000.0,
        t1: 22_000.0,
    })
    .unwrap();
    s.apply(mask(MaskCmd::Prev)).unwrap();
    let mid = |s: &Session| s.view().vp.t0 + s.view().vp.span() / 2.0;
    assert_eq!(mid(&s), 7500.0);
    s.apply(mask(MaskCmd::Prev)).unwrap();
    assert_eq!(mid(&s), 6500.0);
    assert!(s.apply(mask(MaskCmd::Prev)).is_err());
    s.apply(mask(MaskCmd::Next)).unwrap();
    assert_eq!(mid(&s), 7500.0);
    assert!(s.apply(mask(MaskCmd::Next)).is_err());
    // a reach of 0.6 up and down: the glitch inside; typed with a unit; one not a number refused, kept as it was
    s.apply(mask(MaskCmd::YTolText("600 mV".into()))).unwrap();
    assert_eq!(s.persist.mask.y_tol, Some(0.6));
    assert_eq!(s.persist_view().unwrap().mask.as_ref().unwrap().failed, 0);
    assert!(s.apply(mask(MaskCmd::YTolText("wide".into()))).is_err());
    assert!(s.apply(mask(MaskCmd::XTolText("-1 us".into()))).is_err());
    assert_eq!(s.persist.mask.y_tol, Some(0.6));
    s.apply(mask(MaskCmd::YTolText("".into()))).unwrap();
    // each side 10 us: 10 us of a sweep of 2 ms is 1.28 columns, 1
    s.apply(mask(MaskCmd::XTolText("10us".into()))).unwrap();
    assert_eq!(s.persist_view().unwrap().mask.as_ref().unwrap().x_cols, 1);
    s.apply(mask(MaskCmd::XTol(None))).unwrap();
    // the band kept, then a selection of 10 ms away from the glitch tested against it: 8 sweeps, none failed; the
    // glitch's part selected: its two sweeps fail against the band kept
    s.apply(mask(MaskCmd::Keep)).unwrap();
    let kept = s.persist.mask.kept.clone().unwrap();
    assert_eq!((kept.line.as_str(), kept.span, kept.lo.len()), ("Q", 2000.0, COLS));
    s.apply(Command::Persist(PersistCmd::Scope(Scope::Selection))).unwrap();
    s.apply(Command::SelectRange { t0: 15_000, t1: 25_000 }).unwrap();
    let v = s.persist_view().unwrap();
    let m = v.mask.as_ref().unwrap();
    assert_eq!((m.tested, m.failed, m.kept, m.other_span), (8, 0, true, false));
    assert_eq!(m.band, kept);
    s.apply(Command::SelectRange { t0: 5_000, t1: 10_000 }).unwrap();
    assert_eq!(s.persist_view().unwrap().mask.as_ref().unwrap().failed, 2);
    // three periods a sweep: the band kept over two, said
    s.apply(Command::Persist(PersistCmd::Periods(3))).unwrap();
    assert!(s.persist_view().unwrap().mask.as_ref().unwrap().other_span);
    // let go: made from the sweeps again; off: none
    s.apply(mask(MaskCmd::Free)).unwrap();
    assert!(!s.persist_view().unwrap().mask.as_ref().unwrap().kept);
    s.apply(mask(MaskCmd::On(false))).unwrap();
    assert!(s.persist_view().unwrap().mask.is_none());
    assert!(s.apply(mask(MaskCmd::Keep)).is_err());
}

#[test]
fn a_holdoff_keeps_the_glitch_from_starting_a_sweep() {
    let mut s = open();
    // a level of 0.25 V rising: the glitch's way up to 0.5 crosses it too, 25 samples before the rise at 750, and
    // starts a sweep a quarter period off the others (a runt's trigger), which the mask fails with the glitch's two
    s.apply(Command::Persist(PersistCmd::Scope(Scope::Whole))).unwrap();
    s.apply(Command::Persist(PersistCmd::Level(Some(0.25)))).unwrap();
    s.apply(mask(MaskCmd::On(true))).unwrap();
    let v = s.persist_view().unwrap();
    let m = v.mask.as_ref().unwrap();
    assert_eq!((v.crossings, v.held, v.holdoff), (42, 0, 0.0));
    assert_eq!((m.tested, m.failed), (40, 3));
    assert!(m.fails.iter().any(|f| f.at == (GLITCH * 10) as f64));
    // a holdoff of 800 us (0.8 of a period): the glitch's crossing 750 us after the rise at 6500, not taken; the rise
    // at 7500 is (1 ms after); the glitch's two sweeps fail as before, the runt's is gone; the period the same
    s.apply(Command::Persist(PersistCmd::HoldoffText("800 us".into())))
        .unwrap();
    assert_eq!(s.persist.holdoff, Some(8e-4));
    let v = s.persist_view().unwrap();
    let m = v.mask.as_ref().unwrap();
    assert_eq!((v.crossings, v.held, v.holdoff, v.period), (42, 1, 800.0, 1000.0));
    assert_eq!((m.tested, m.failed), (39, 2));
    assert_eq!(m.fails.iter().map(|f| f.at).collect::<Vec<_>>(), vec![6500.0, 7500.0]);
    // a holdoff of a period and a half: every other rise (50, 250, .. 4050; the first and last left out), each sweep
    // as long
    s.apply(Command::Persist(PersistCmd::Holdoff(Some(1.5e-3)))).unwrap();
    let v = s.persist_view().unwrap();
    assert_eq!((v.sweeps, v.span), (19, 2000.0));
    // one not a time or below 0 refused, kept as it was; empty or 0: none
    assert!(
        s.apply(Command::Persist(PersistCmd::HoldoffText("long".into())))
            .is_err()
    );
    assert!(s.apply(Command::Persist(PersistCmd::Holdoff(Some(-1.0)))).is_err());
    assert_eq!(s.persist.holdoff, Some(1.5e-3));
    s.apply(Command::Persist(PersistCmd::HoldoffText("".into()))).unwrap();
    assert_eq!(s.persist.holdoff, None);
    s.apply(Command::Persist(PersistCmd::Holdoff(Some(0.0)))).unwrap();
    assert_eq!(s.persist.holdoff, None);
    assert_eq!(s.persist_view().unwrap().mask.as_ref().unwrap().failed, 3);
}

#[test]
fn a_polygon_drawn_where_the_line_must_not_go() {
    let mut s = open();
    s.apply(Command::Persist(PersistCmd::Scope(Scope::Whole))).unwrap();
    s.apply(mask(MaskCmd::On(true))).unwrap();
    // the glitch (0.5 at 7250) is 0.375 across the sweep about the rise at 7500 and 0.875 across the one about 6500:
    // a box about the first, the band not tested: that sweep alone fails, its one sample (0 outside: in a polygon)
    let square = |x0: f64, x1: f64, y0: f64, y1: f64| Polygon(vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]]);
    s.apply(mask(MaskCmd::Band(false))).unwrap();
    s.apply(mask(MaskCmd::AddPolygon(square(0.35, 0.40, 0.3, 0.7))))
        .unwrap();
    let v = s.persist_view().unwrap();
    let m = v.mask.as_ref().unwrap();
    assert_eq!((m.tested, m.failed, m.fail_samples), (39, 1, 1));
    assert_eq!(m.fails[0].at, 7500.0);
    assert_eq!(m.fails[0].worst, 0.0);
    // a second about the other: both; with the band too, the same two sweeps, how far outside from the band
    s.apply(mask(MaskCmd::AddPolygon(square(0.85, 0.90, 0.3, 0.7))))
        .unwrap();
    assert_eq!(s.persist_view().unwrap().mask.as_ref().unwrap().failed, 2);
    s.apply(mask(MaskCmd::Band(true))).unwrap();
    let v = s.persist_view().unwrap();
    let m = v.mask.as_ref().unwrap();
    assert_eq!((m.failed, m.fail_samples), (2, 2));
    assert!(m.fails.iter().all(|f| (f.worst - 0.45).abs() < 1e-9));
    // one over the line's high level (every sweep's samples there), the band off: all fail
    s.apply(mask(MaskCmd::Band(false))).unwrap();
    s.apply(mask(MaskCmd::AddPolygon(square(0.55, 0.60, 0.9, 1.1))))
        .unwrap();
    assert_eq!(s.persist_view().unwrap().mask.as_ref().unwrap().failed, 39);
    // taken away (the last), then refused: too few corners, a corner off the sweep, one that is not there
    s.apply(mask(MaskCmd::RemovePolygon(2))).unwrap();
    assert_eq!(s.persist_view().unwrap().mask.as_ref().unwrap().failed, 2);
    assert!(
        s.apply(mask(MaskCmd::AddPolygon(Polygon(vec![[0.1, 0.0], [0.2, 0.0]]))))
            .is_err()
    );
    assert!(s.apply(mask(MaskCmd::AddPolygon(square(0.9, 1.2, 0.0, 1.0)))).is_err());
    assert!(s.apply(mask(MaskCmd::RemovePolygon(5))).is_err());
    assert_eq!(s.persist.mask.polygons.len(), 2);
    // all gone, the band off: none tested fails
    s.apply(mask(MaskCmd::ClearPolygons)).unwrap();
    assert_eq!(s.persist_view().unwrap().mask.as_ref().unwrap().failed, 0);
}

#[test]
fn a_grid_as_large_as_the_panel_draws_it() {
    let mut s = open();
    s.apply(Command::Persist(PersistCmd::Scope(Scope::Whole))).unwrap();
    s.apply(mask(MaskCmd::On(true))).unwrap();
    // the band kept on the grid of 256 x 128
    s.apply(mask(MaskCmd::Keep)).unwrap();
    assert_eq!(s.persist.mask.kept.as_ref().unwrap().lo.len(), COLS);
    // a panel drawing it 1000 x 500 pixels: a grid of 1024 x 512, the counts and the mask's on it
    s.apply(Command::Persist(PersistCmd::GridFor {
        width: 1000.0,
        height: 500.0,
    }))
    .unwrap();
    assert_eq!(s.persist.grid, Some((1024, 512)));
    let v = s.persist_view().unwrap();
    assert_eq!((v.cols, v.rows, v.hits.len(), v.sweeps), (1024, 512, 1024 * 512, 39));
    let m = v.mask.as_ref().unwrap();
    // the band kept on 256 columns tested on 1024 (each column the kept one's it falls in): the glitch's two sweeps
    // fail as before, the samples outside in the grid's cells
    assert_eq!((m.band.lo.len(), m.failed, m.x_cols), (1024, 2, 8));
    assert_eq!((m.fail_hits.len(), m.fail_hits.iter().sum::<u32>()), (1024 * 512, 2));
    assert_eq!(m.fail_shades().len(), 1024 * 512);
    // the glitch on the middle row of a grid this fine: its peak in the last column of its way up and the first of its
    // way down (a sample is 5 columns), of each of its two sweeps
    let row = ((511.0 * v.y_of(0.5)).round()) as usize;
    assert_eq!(
        v.hits[row * 1024..(row + 1) * 1024]
            .iter()
            .filter(|&&n| (1..=2).contains(&n))
            .count(),
        4
    );
    // the band made on this grid: the same failed sweeps; each side 8 columns here, as much of the sweep as 2 of 256
    s.apply(mask(MaskCmd::Free)).unwrap();
    let v = s.persist_view().unwrap();
    assert_eq!(v.mask.as_ref().unwrap().failed, 2);
    // a size of its own, clamped; none: the grid of 256 x 128 again
    s.apply(Command::Persist(PersistCmd::Grid(Some((10, 100_000)))))
        .unwrap();
    assert_eq!(s.persist.grid, Some((64, 1024)));
    s.apply(Command::Persist(PersistCmd::Grid(None))).unwrap();
    let v = s.persist_view().unwrap();
    assert_eq!((v.cols, v.rows), (COLS, ROWS));
}
