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

/// The summary of `l` built in steps of at most `cap` changes, against the one built at once; the most changes a
/// step read (its level-0 counts grown).
fn stepped_as_whole(l: &dyn EdgeSource, s0: u32, cap: usize) -> u64 {
    let whole = build_lod(l, s0);
    let mut b = LodBuild::new(l, s0).max_edges(cap);
    let mut lod = b.empty(l.initial());
    let (mut most, mut before) = (0u64, 0u64);
    loop {
        let more = b.step(l, &mut lod);
        let now: u64 = lod.levels[0].count.iter().map(|&c| c as u64).sum();
        // (a step's changes counted once their bucket closes: at most the cap and the bucket left open before)
        most = most.max(now - before);
        before = now;
        if !more {
            break;
        }
    }
    assert_eq!(lod.built_until, l.n_ticks());
    assert_eq!(lod.levels.len(), whole.levels.len(), "cap {cap}");
    for (a, w) in lod.levels.iter().zip(&whole.levels) {
        assert_eq!(a.count, w.count, "cap {cap}");
        assert_eq!(a.ends, w.ends, "cap {cap}");
    }
    most
}

#[test]
fn a_summary_built_in_steps_bounded_by_changes_is_the_same() {
    // made-up lines: a step stopped at the cap ends at the last change read
    let (n, lines) = synth_lines(200_000, 3);
    for l in &lines {
        let s0 = shift_for(n, l.approx_edges(), 32);
        for cap in [1, 7, 100, 4096] {
            let most = stepped_as_whole(l, s0, cap);
            assert!(most <= cap as u64 + 32 * 8, "cap {cap}: {most}");
        }
    }
    // in memory: a burst in one bucket, changes at one tick (more than the cap: that tick read whole), quiet
    // stretches
    let mut edges: Vec<i64> = (0..5000).map(|k| 1000 + k).collect();
    edges.extend(std::iter::repeat_n(10_000, 50));
    edges.extend([10_001, 10_002, 10_002, 10_003]);
    edges.extend((0..2000).map(|k| 50_000 + k * 37));
    let src = VecEdges::new(1, 200_000, edges);
    for s0 in [0, 3, 6] {
        for cap in [1, 2, 49, 50, 51, 1000, usize::MAX] {
            stepped_as_whole(&src, s0, cap);
        }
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
    // (level 0's buckets are wider than a pixel here: the changes of each pixel counted)
    assert_eq!(lv.level, -2);
    assert!(lv.cols.iter().skip(1).all(|c| c.known && c.count >= 19));
    digital_segs(&lv, &vp, &mut segs);
    assert!(segs.iter().all(|s| matches!(s, Seg::Busy { .. })), "{segs:?}");
    // bursts of changes, a pixel or two each, far apart: busy where they are and nowhere else
    let edges: Vec<i64> = (0..10)
        .flat_map(|b| (0..200).map(move |k| b * 10_000 + 5000 + k))
        .collect();
    let src = VecEdges::new(1, 100_000, edges);
    let lod = build_lod(&src, shift_for(100_000, src.approx_edges(), 32));
    read_view(&src, &lod, &vp, 500, &mut lv);
    digital_segs(&lv, &vp, &mut segs);
    let busy = segs.iter().filter_map(|s| match s {
        Seg::Busy { x0, x1, .. } => Some((*x0, *x1)),
        _ => None,
    });
    let at: Vec<(f32, f32)> = (0..10)
        .map(|b| (50.0 * b as f32 + 25.0, 50.0 * b as f32 + 26.0))
        .collect();
    assert_eq!(busy.collect::<Vec<_>>(), at);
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
fn a_crowd_of_changes_is_one_block_whichever_way_it_is_read() {
    // a clock that changes every 10 ticks for 3000, at 14 ticks a pixel: a pixel of one change, one of two, ...
    let src = VecEdges::new(0, 100_000, (100..400).map(|k| k * 10).collect());
    let lod = build_lod(&src, shift_for(100_000, src.approx_edges(), 32));
    let vp = Viewport::new(0.0, 14.0, 400.0);
    let (mut lv, mut segs) = (LineView::default(), vec![]);
    for (cap, exact) in [(400, true), (0, false)] {
        read_view(&src, &lod, &vp, cap, &mut lv);
        assert_eq!(lv.exact, exact);
        digital_segs(&lv, &vp, &mut segs);
        assert!(!segs.iter().any(|s| matches!(s, Seg::Edge { .. })), "{segs:?}");
        let busy: Vec<(f32, f32)> = (segs.iter())
            .filter_map(|s| match s {
                Seg::Busy { x0, x1, density } => {
                    assert_eq!(*density, 0.0);
                    Some((*x0, *x1))
                }
                _ => None,
            })
            .collect();
        let [(x0, x1)] = busy[..] else { panic!("{busy:?}") };
        assert!((x0 - 71.4).abs() < 1.0 && (x1 - 285.0).abs() < 1.1, "{x0} {x1}");
        // three hundred changes: low before them and after
        let ends = [&segs[0], segs.last().unwrap()].map(|s| matches!(s, Seg::Run { high: false, .. }));
        assert_eq!(ends, [true, true]);
    }
    // a few of them apart: each a line of its own
    let src = VecEdges::new(0, 100_000, vec![1000, 1010, 1020, 1100, 1200, 1300]);
    let lod = build_lod(&src, shift_for(100_000, src.approx_edges(), 32));
    read_view(&src, &lod, &vp, 400, &mut lv);
    digital_segs(&lv, &vp, &mut segs);
    assert_eq!(segs.iter().filter(|s| matches!(s, Seg::Edge { .. })).count(), 6);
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
    // a longer text: as much of it as there is room for, between words, where that is more than the short one
    let long = (*t.item(0), "SBUS: 1500 1200 988".to_string(), "SBUS".to_string());
    let long = Track::new("rc", vec![long]);
    for (px, said) in [(130.0, "SBUS: 1500 1200…"), (100.0, "SBUS: 1500…"), (60.0, "SBUS")] {
        long.layout(&Viewport::new(0.0, 80.0 / px, 800.0), 7.0, &mut out);
        let AnnShape::Box { fit, .. } = out[0] else {
            panic!("{:?}", out[0])
        };
        assert_eq!(long.said(0, fit).as_deref(), Some(said));
    }
    // where not even the short one has room, what of it has, three characters or more
    let long = (*t.item(0), "1c A released".to_string(), "A released".to_string());
    let long = Track::new("keys", vec![long]);
    for (px, said) in [(80.0, Some("A released")), (65.0, Some("A rele…")), (40.0, None)] {
        long.layout(&Viewport::new(0.0, 80.0 / px, 800.0), 7.0, &mut out);
        let AnnShape::Box { fit, .. } = out[0] else {
            panic!("{:?}", out[0])
        };
        assert_eq!(long.said(0, fit).as_deref(), said, "{px}");
    }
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

#[test]
fn merged_annotations_tell_their_share_of_errors() {
    use wireskein_view::ann::Tally;
    // 100 000 items, every 200th an error (0.5 %), every 1000th doubtful, every 5000th unread
    let status = |i: usize| {
        if i % 5000 == 7 {
            Status::Unread
        } else if i % 1000 == 3 {
            Status::Warn
        } else if i.is_multiple_of(200) {
            Status::Error
        } else if i % 10 == 1 {
            Status::Note
        } else {
            Status::Ok
        }
    };
    let n = 100_000usize;
    let items: Vec<(Item, String, String)> = (0..n)
        .map(|i| {
            let s = i as i64 * 10;
            (
                Item {
                    s,
                    e: s + 8,
                    status: status(i),
                    id: i as u32,
                },
                String::new(),
                String::new(),
            )
        })
        .collect();
    let t = Track::new("tx", items);
    let brute = |i0: usize, i1: usize| {
        let mut x = Tally::default();
        for i in i0..i1 {
            x.add(status(i), 1);
        }
        x
    };
    for (i0, i1) in [
        (0, 0),
        (0, 1),
        (0, n),
        (199, 201),
        (1000, 7000),
        (4999, 5008),
        (n - 3, n),
    ] {
        assert_eq!(t.tally(i0, i1), brute(i0, i1), "{i0}..{i1}");
    }
    let whole = brute(0, n);
    assert_eq!((whole.error, whole.warn, whole.unread), (500, 100, 20));
    let mut out = vec![];
    // dense (far more items than pixels) and merged by the plain way (a few items a merge): every item counted
    // once, the tallies add up to the whole, a merge's worst status is its tally's
    for vp in [Viewport::fit(n as i64 * 10, 300.0), Viewport::new(0.0, 6.0, 2000.0)] {
        t.layout(&vp, 7.0, &mut out);
        let mut sum = Tally::default();
        let mut items = 0;
        for s in &out {
            match *s {
                AnnShape::Busy { n, status, tally, .. } => {
                    items += n;
                    sum.merge(tally);
                    assert!(tally.bad() <= n);
                    assert_eq!(status.max(Status::Note), tally.worst().max(Status::Note), "{s:?}");
                }
                AnnShape::Box { status, .. } | AnnShape::Mark { status, .. } => {
                    items += 1;
                    sum.add(status, 1);
                }
            }
        }
        let shown = t.range(vp.t0 as i64, vp.t1().ceil() as i64);
        assert_eq!(items as usize, shown.len(), "{vp:?}");
        assert_eq!(sum, brute(shown.start, shown.end), "{vp:?}");
    }
    // at the whole, a merge's share of errors is about the 0.5 % it holds: a thin line, not all red
    t.layout(&Viewport::fit(n as i64 * 10, 300.0), 7.0, &mut out);
    let shares: Vec<f32> = out
        .iter()
        .filter_map(|s| match *s {
            AnnShape::Busy { n, tally, .. } => tally.shares(n).into_iter().find(|x| x.0 == Status::Error).map(|x| x.1),
            _ => None,
        })
        .collect();
    assert!(!shares.is_empty());
    assert!(shares.iter().all(|&s| s > 0.0 && s < 0.02), "{shares:?}");
    let shares = Tally {
        warn: 1,
        error: 2,
        unread: 3,
    }
    .shares(10);
    assert_eq!(
        shares,
        vec![(Status::Unread, 0.3), (Status::Error, 0.2), (Status::Warn, 0.1)]
    );
    assert!(Tally::default().shares(5).is_empty());
}

#[test]
fn events_at_an_instant_are_marks_as_wide_at_every_zoom() {
    use wireskein_view::ann::MARK_HALF;
    // a START, a STOP 40 ticks after it, the next START 1000 ticks on; 2000 such pairs
    let mut items = vec![];
    for k in 0..2000i64 {
        for (dt, full, short) in [(0, "START", "S"), (40, "STOP", "P")] {
            let s = k * 1000 + dt;
            items.push((
                Item {
                    s,
                    e: s + 1,
                    status: Status::Ok,
                    id: items.len() as u32,
                },
                full.to_string(),
                short.to_string(),
            ));
        }
    }
    let t = Track::new("conditions", items).with_instant(true);
    assert!(t.instant());
    let mut out = vec![];
    // close: a mark each, its text right of it where it fits before the next mark
    t.layout(&Viewport::new(0.0, 0.25, 800.0), 7.0, &mut out);
    let AnnShape::Mark { x, idx: 0, fit, .. } = out[0] else {
        panic!("{:?}", out[0])
    };
    assert_eq!((x, fit), (0.0, Fit::Full));
    // 4 px from a START to its STOP (40 ticks at 10 a pixel): the marks would touch, one block as wide as both marks
    t.layout(&Viewport::new(-100.0, 10.0, 800.0), 7.0, &mut out);
    let AnnShape::Busy { x0, x1, n: 2, .. } = out[0] else {
        panic!("{:?}", out[0])
    };
    assert_eq!((x0, x1), (10.0 - MARK_HALF, 14.0 + MARK_HALF));
    // 32 px apart: marks of their own, the short text fitting in the room between them (the full one does not)
    t.layout(&Viewport::new(-100.0, 1.25, 800.0), 7.0, &mut out);
    assert!(
        matches!(
            out[0],
            AnnShape::Mark {
                idx: 0,
                fit: Fit::Short,
                ..
            }
        ),
        "{:?}",
        out[0]
    );
    // the whole (far more items than pixels): merged, each block still as wide as a mark each side
    t.layout(&Viewport::fit(2_000_000, 200.0), 7.0, &mut out);
    let mut n = 0;
    for s in &out {
        let AnnShape::Busy { x0, x1, n: k, .. } = *s else {
            panic!("{s:?}")
        };
        assert!(x1 - x0 >= 2.0 * MARK_HALF, "{x0} {x1}");
        n += k;
    }
    assert_eq!(n, 4000);
    // a track of spans is not laid out as marks
    let one = Item {
        s: 0,
        e: 1,
        status: Status::Ok,
        id: 0,
    };
    let spans = Track::new("tx", vec![(one, "a".into(), "a".into())]);
    spans.layout(&Viewport::new(0.0, 10.0, 800.0), 7.0, &mut out);
    assert!(matches!(out[0], AnnShape::Box { .. }));
}
