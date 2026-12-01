//! The drawing parts moved from the prototype: summaries, the reading of a view, tiles, annotations, analog bands.

use wireskein_view::Viewport;
use wireskein_view::analog::{AnalogLine, AnalogView};
use wireskein_view::ann::{AnnShape, Fit, Item, Status, Track};
use wireskein_view::digital::{EdgeSource, LineView, LodBuild, VecEdges, build_lod, read_view, shift_for};
use wireskein_view::shapes::{Seg, digital_segs};
use wireskein_view::synth::{SynthEdges, synth_lines};
use wireskein_view::tiles::{TILE_PX, placement, tile_viewport, tiles_for};

#[test]
fn a_summary_built_in_steps_is_the_one_built_at_once() {
    let (n, lines) = synth_lines(200_000, 3);
    for l in &lines {
        let s0 = shift_for(n, l.approx_edges(), 32);
        let whole = build_lod(l, s0);
        let mut b = LodBuild::new(l, s0);
        let mut lod = b.empty(l.initial());
        while b.step(l, &mut lod) {
            assert!(lod.built_until <= n);
        }
        assert_eq!(lod.built_until, n);
        assert_eq!(lod.levels.len(), whole.levels.len());
        for (a, w) in lod.levels.iter().zip(&whole.levels) {
            assert_eq!(a.count, w.count);
            assert_eq!(a.ends, w.ends);
        }
        let total: u64 = lod.levels[0].count.iter().map(|&c| c as u64).sum();
        let mut v = vec![];
        l.edges_in(0, n, usize::MAX, &mut v);
        assert_eq!(total, v.len() as u64);
    }
}

#[test]
fn a_view_read_exactly_close_and_by_columns_far() {
    // a change every 10 ticks over 100,000 ticks
    let edges: Vec<i64> = (1..10_000).map(|k| k * 10).collect();
    let src = VecEdges::new(0, 100_000, edges);
    let lod = build_lod(&src, shift_for(100_000, src.approx_edges(), 32));
    let mut lv = LineView::default();
    let mut segs = vec![];
    // 200 ticks over 400 px: exact, 20 edges
    let vp = Viewport::new(1000.0, 0.5, 400.0);
    read_view(&src, &lod, &vp, 400, &mut lv);
    assert!(lv.exact);
    digital_segs(&lv, &vp, &mut segs);
    assert_eq!(segs.iter().filter(|s| matches!(s, Seg::Edge { .. })).count(), 20);
    // the whole over 500 px: by columns from the summary, each pixel 200 ticks, 20 changes: busy
    let vp = Viewport::fit(100_000, 500.0);
    read_view(&src, &lod, &vp, 0, &mut lv);
    assert!(!lv.exact);
    assert!(lv.level >= 0);
    // (level 0's buckets are wider than a pixel here: each spread over its pixels, at least 2 a pixel)
    assert!(lv.cols.iter().all(|c| c.known && c.count >= 2));
    digital_segs(&lv, &vp, &mut segs);
    assert!(segs.iter().all(|s| matches!(s, Seg::Busy { .. })), "{segs:?}");
    // a line made on the fly, its summary not built: what is not summarised reads as not known
    let syn = SynthEdges {
        line: 1,
        n_ticks: 1 << 30,
        period: 40,
        seg_len: 40 * 4096,
    };
    let empty = wireskein_view::digital::Lod::new(syn.n_ticks(), 0, shift_for(syn.n_ticks(), syn.approx_edges(), 32));
    let vp = Viewport::fit(syn.n_ticks(), 300.0);
    read_view(&syn, &empty, &vp, 300, &mut lv);
    digital_segs(&lv, &vp, &mut segs);
    assert!(matches!(segs.last(), Some(Seg::Unknown { .. })), "{segs:?}");
}

#[test]
fn tiles_cover_a_view_and_place_back_onto_it() {
    let vp = Viewport::new(12_345.0, 3.0, 1000.0);
    let ks = tiles_for(&vp, 1 << 30);
    assert!(!ks.is_empty());
    // 2^1 ticks a pixel: the octave of 3
    assert!(ks.iter().all(|k| k.z == 1));
    let first = tile_viewport(ks[0]);
    let last = tile_viewport(*ks.last().unwrap());
    assert!(first.t0 <= vp.t0 && last.t1() >= vp.t1());
    let (off, scale) = placement(ks[0], &vp);
    assert!((scale - 2.0 / 3.0).abs() < 1e-6);
    assert!(off <= 0.0 && off + TILE_PX as f32 * scale > 0.0);
    // nothing past the recording's end
    assert!(tiles_for(&Viewport::new(2e9, 1.0, 100.0), 1 << 30).is_empty());
}

#[test]
fn annotations_fold_their_text_and_merge_when_dense() {
    let items: Vec<(Item, String, String)> = (0..1000)
        .map(|i| {
            let s = i * 100;
            let st = if i == 500 { Status::Error } else { Status::Ok };
            (
                Item {
                    s,
                    e: s + 80,
                    status: st,
                    id: i as u32,
                },
                format!("W 0x50 {i:04}"),
                "W50".into(),
            )
        })
        .collect();
    let t = Track::new("tx", items);
    let mut out = vec![];
    // 80 ticks an item over 2 px a tick: 160 px, the full text fits at 7 px a character
    t.layout(&Viewport::new(0.0, 0.5, 800.0), 7.0, &mut out);
    assert!(matches!(out[0], AnnShape::Box { fit: Fit::Full, .. }));
    // 40 px an item: the short text
    t.layout(&Viewport::new(0.0, 2.0, 800.0), 7.0, &mut out);
    assert!(matches!(out[0], AnnShape::Box { fit: Fit::Short, .. }));
    // the whole over 100 px: far more items than pixels, merged with their worst status
    t.layout(&Viewport::fit(100_000, 100.0), 7.0, &mut out);
    let n: u32 = out
        .iter()
        .map(|s| if let AnnShape::Busy { n, .. } = s { *n } else { 1 })
        .sum();
    assert_eq!(n, 1000);
    assert!(out.iter().any(|s| matches!(
        s,
        AnnShape::Busy {
            status: Status::Error,
            ..
        }
    )));
    assert_eq!(t.hit(50_010), Some(500));
    assert_eq!(t.next_bad(None, 0), Some(500));
    assert_eq!(t.prev_bad(None, 60_000), Some(500));
}

#[test]
fn analog_points_close_and_bands_far() {
    let vals: Vec<f32> = (0..100_000).map(|i| (i % 100) as f32).collect();
    let a = AnalogLine::new("A0", "V", 0.0, 10.0, vals);
    assert_eq!((a.min, a.max), (0.0, 99.0));
    match a.read_view(&Viewport::new(0.0, 10.0, 100.0)) {
        AnalogView::Points(p) => assert!(p.len() >= 100),
        x => panic!("{x:?}"),
    }
    match a.read_view(&Viewport::fit(a.end_tick(), 100.0)) {
        AnalogView::Bands(b) => {
            assert_eq!(b.len(), 100);
            let band = b[50].unwrap();
            assert!(band.min <= 1.0 && band.max >= 98.0);
        }
        x => panic!("{x:?}"),
    }
}
