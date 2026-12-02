//! The web's summary workers as the core worker drives them (natively: the same Rust as the wasm): each made-up
//! line's summary handed out (`{"summary": ...}`), built elsewhere a block at a time (`RemoteSummary`, as
//! `WebSummary` builds it) and fed back in pieces.

use serde_json::json;
use wireskein_view::digital::Block;
use wireskein_view::job::RemoteSummary;
use wireskein_view_wasm::core::Core;

/// Every job stepped here (none of these recordings has a job for the engine).
fn settle(c: &mut Core) {
    for _ in 0..1_000_000 {
        assert!(c.take_remote().is_none(), "a job for the engine");
        if !c.step(64) && !c.busy() {
            return;
        }
    }
    panic!("jobs never ended");
}

#[test]
fn made_up_summaries_built_apart_are_those_built_here() {
    let open = json!({"OpenSynth": {"changes": 3_000_000, "lines": 5}}).to_string();
    let mut here = Core::new();
    here.apply_json(&open);
    settle(&mut here);
    for gather in [1usize, 3, 1000] {
        let mut c = Core::new();
        c.set_summaries_apart(true);
        c.apply_json(&open);
        let mut live = vec![];
        while let Some(j) = c.take_remote() {
            assert!(j["request"].get("summary").is_some(), "only summaries go out: {j}");
            live.push((
                j["id"].as_u64().unwrap(),
                RemoteSummary::from_request(&j["request"]).unwrap(),
            ));
        }
        assert_eq!(live.len(), 5, "a summary a line handed out");
        assert!(c.s.doc.as_ref().unwrap().summary_progress() < 1e-9);
        // the lines in turn, `gather` blocks a piece (as a summary worker's slice sends them), the made-up
        // analysis stepped here between
        while !live.is_empty() {
            live.retain_mut(|(id, b)| {
                let (mut counts, mut ends, mut last) = (vec![], vec![], false);
                for _ in 0..gather {
                    let Some(blk) = b.read() else { break };
                    blk.append_parts(&mut counts, &mut ends);
                    last = blk.is_last();
                    if last {
                        break;
                    }
                }
                c.feed_remote(*id, counts, ends, last, b.fraction());
                !last
            });
            c.step(1);
        }
        settle(&mut c);
        let (a, b) = (here.s.doc.as_ref().unwrap(), c.s.doc.as_ref().unwrap());
        assert_eq!(b.summary_progress(), 1.0);
        assert_eq!(c.state()["progress"]["summary"], json!(1.0));
        for (la, lb) in a.lines.iter().zip(&b.lines) {
            let (x, y) = (la.lod(), lb.lod());
            assert_eq!(x.built_until, y.built_until, "{}", la.name);
            assert_eq!(x.levels.len(), y.levels.len(), "{}", la.name);
            for (p, q) in x.levels.iter().zip(&y.levels) {
                assert_eq!(
                    (p.shift, &p.count, &p.ends),
                    (q.shift, &q.count, &q.ends),
                    "{}",
                    la.name
                );
            }
        }
        // and the frames drawn from them
        let fa = here.frame(1, 1200.0, 600.0, 6.6, 0.016);
        let fb = c.frame(1, 1200.0, 600.0, 6.6, 0.016);
        assert_eq!(fa, fb);
    }
    // off (the default): every summary is stepped here, none handed out
    let mut c = Core::new();
    c.apply_json(&open);
    assert!(c.take_remote().is_none());
}

#[test]
fn a_summary_handed_out_failed_or_cancelled() {
    let mut c = Core::new();
    c.set_summaries_apart(true);
    c.apply_json(&json!({"OpenSynth": {"changes": 1_000_000, "lines": 2}}).to_string());
    let a = c.take_remote().unwrap();
    let b = c.take_remote().unwrap();
    assert!(a["request"].get("summary").is_some() && b["request"].get("summary").is_some());
    // a block of the wrong shape fails its job (the error shown); one for no job is let go
    c.feed_remote(a["id"].as_u64().unwrap(), vec![1, 2], vec![0], false, 0.1);
    c.feed_remote(987_654, vec![1], vec![0], true, 1.0);
    let jobs = c.state()["jobs"].to_string();
    assert!(jobs.contains("2 counts and 1 ends"), "{jobs}");
    // a block that is not the next one cannot be told from the right one: the build elsewhere is trusted; another
    // recording opened cancels the summary still out (its worker stopped)
    c.apply_json(&json!({"OpenSynth": {"changes": 1000, "lines": 1}}).to_string());
    assert_eq!(c.take_cancelled_remote(), vec![b["id"].as_u64().unwrap()]);
    // a request that is not a summary's, or a line that cannot be made again
    assert!(RemoteSummary::from_request(&json!({"analyze": {}})).is_err());
    assert!(RemoteSummary::from_request(&json!({"summary": {"shift0": 3, "source": {"vcd": 1}}})).is_err());
    assert!(Block::from_parts(vec![1], vec![0, 1], true).is_err());
}
