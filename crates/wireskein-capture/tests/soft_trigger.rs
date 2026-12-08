//! A software trigger on a stream, with the demo device: its lines are a counter's bits (line Dk is bit k of the
//! sample's index from the stream's start, its tick), so where a pattern first holds is known beforehand.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use wireskein_capture::demo::Demo;
use wireskein_capture::packed::bit;
use wireskein_capture::parts::{Acquired, Chan, Data};
use wireskein_capture::soft::{Len, SoftTrigger};
use wireskein_capture::{Ctl, Mode, Open, Registry, Request};

fn reg() -> Registry {
    Registry::new().with(Box::new(Demo))
}

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("wsk-soft-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A stream of lines A=Da, B=Db at `rate` with a software trigger.
#[allow(clippy::too_many_arguments)] // a test's one call: the lines, the rate, the spec, the window, the count, where
fn req(a: usize, b: usize, rate: u64, spec: &str, pre: u64, post: u64, count: Option<u64>, dir: &Path) -> Request {
    let mut r = Request::new(
        vec![("A".into(), format!("D{a}")), ("B".into(), format!("D{b}"))],
        rate,
        0,
    );
    r.mode = Mode::Stream;
    r.duration_s = Some(10.0);
    r.spool_dir = Some(dir.to_path_buf());
    let mut t = SoftTrigger::parse(spec).unwrap();
    t.pre = Len::Samples(pre);
    t.post = Len::Samples(post);
    t.count = count;
    r.soft_trigger = Some(t);
    r
}

/// Each part's lines are the counter's bits (lines Dk, in order) from its tick0 on; the parts' (tick0, samples,
/// trigger_tick).
fn windows(a: &Acquired, lines: &[usize]) -> Vec<(i64, u64, i64)> {
    let mut out = vec![];
    for p in a.parts.as_ref().expect("parts") {
        let t0 = p.tick0.unwrap() as u64;
        for (c, &k) in p.channels.iter().zip(lines) {
            let Chan::Bits { data, n, .. } = c else { panic!("bits") };
            let bytes = match data {
                Data::Mem(b) => b.clone(),
                Data::File(f) => std::fs::read(f).unwrap(),
            };
            for i in 0..*n as usize {
                let want = ((t0 + i as u64) >> k) as u8 & 1;
                assert_eq!(bit(&bytes, i), want, "line D{k} at {}", t0 + i as u64);
            }
        }
        out.push((
            p.tick0.unwrap(),
            p.samples.unwrap(),
            p.meta["trigger_tick"].as_i64().unwrap(),
        ));
    }
    out
}

fn clean(a: &Acquired, dir: &Path) {
    if let Some(d) = &a.temp_dir {
        let _ = std::fs::remove_dir_all(d);
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_pattern_keeps_the_window_around_its_first_match() {
    // A = D3 rises where i % 16 == 8; B = D6 is high in [64, 128): the first is 72
    let dir = scratch("first");
    let r = req(3, 6, 1_000_000, "A=rise,B=1", 20, 100, Some(1), &dir);
    let t = Instant::now();
    let a = reg()
        .capture("demo:?lines=8", &r, &Open::new("t"), &Ctl::new())
        .unwrap();
    assert!(t.elapsed() < Duration::from_secs(5), "the count reached stops it");
    assert!(a.lost.is_empty(), "{:?}", a.lost);
    assert_eq!(a.layout, "segments");
    assert_eq!(windows(&a, &[3, 6]), vec![(52, 120, 20)]);
    let m = &a.meta["soft_trigger"];
    assert_eq!(m["software"], true);
    assert_eq!(m["spec"], "A=rise,B=1");
    assert_eq!((m["kept"].as_u64(), m["done"].as_bool()), (Some(1), Some(true)));
    assert_eq!(m["skipped_samples"], 0);
    // written out and read back: a segment with its trigger
    let out = dir.join("t.wireskein");
    wireskein_capture::save::save(&a, &out, &serde_json::Map::new()).unwrap();
    let back = wireskein_io::read(&out).unwrap();
    assert_eq!(back.layout, "segments");
    assert_eq!(back.parts[0].tick0, Some(52));
    assert_eq!(back.parts[0].meta["trigger_tick"], 20);
    assert_eq!(back.meta["soft_trigger"]["spec"], "A=rise,B=1");
    clean(&a, &dir);
}

#[test]
fn a_repeat_keeps_n_segments() {
    // after each window (to the trigger + 100) the next match: 72, then 200 (B high in [192, 256)), then 328
    let dir = scratch("repeat");
    let r = req(3, 6, 1_000_000, "A=rise,B=1", 20, 100, Some(3), &dir);
    let a = reg()
        .capture("demo:?lines=8", &r, &Open::new("t"), &Ctl::new())
        .unwrap();
    assert!(a.lost.is_empty());
    assert_eq!(
        windows(&a, &[3, 6]),
        vec![(52, 120, 20), (180, 120, 20), (308, 120, 20)]
    );
    assert_eq!(a.meta["soft_trigger"]["kept"], 3);
    clean(&a, &dir);
}

#[test]
fn a_pulse_width_trigger() {
    // B = D4: a high pulse of 16 us at 1 MHz ends at every multiple of 32 from 32 on; A = D2's are 4 us
    let dir = scratch("pulse");
    let r = req(2, 4, 1_000_000, "B=fall,pulse(B)>10us", 10, 50, Some(2), &dir);
    let a = reg()
        .capture("demo:?lines=8", &r, &Open::new("t"), &Ctl::new())
        .unwrap();
    assert_eq!(windows(&a, &[2, 4]), vec![(22, 60, 10), (86, 60, 10)]);
    clean(&a, &dir);
    // no pulse of A is that long: the trigger never comes, and the failure says so
    let dir = scratch("pulse-none");
    let mut r = req(2, 4, 1_000_000, "A=fall,pulse(A)>10us", 10, 50, Some(1), &dir);
    r.duration_s = Some(0.4);
    let e = reg()
        .capture("demo:?lines=8", &r, &Open::new("t"), &Ctl::new())
        .unwrap_err()
        .to_string();
    assert!(e.contains("did not come") && e.contains("samples evaluated"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_period_and_a_dropout() {
    // A = D4 rises at 16 + 32k: the first period ends at 48
    let dir = scratch("period");
    let r = req(4, 2, 1_000_000, "A=rise,period(A)>20us", 0, 10, Some(1), &dir);
    let a = reg()
        .capture("demo:?lines=8", &r, &Open::new("t"), &Ctl::new())
        .unwrap();
    assert_eq!(windows(&a, &[4, 2]), vec![(48, 10, 0)]);
    clean(&a, &dir);
    // A = D6 low and still for more than 50 us: from the stream's start (it is low in [0, 64)), the hit 51 us in
    let dir = scratch("idle");
    let r = req(6, 2, 1_000_000, "A=0,idle>50us", 0, 10, Some(1), &dir);
    let a = reg()
        .capture("demo:?lines=8", &r, &Open::new("t"), &Ctl::new())
        .unwrap();
    assert_eq!(windows(&a, &[6, 2]), vec![(51, 10, 0)]);
    clean(&a, &dir);
}

#[test]
fn stages_and_a_decoded_value() {
    // A = D0 rises (every odd sample), then B = D5 falls within 2 us: B falls at multiples of 64, an A rise 1 before
    let dir = scratch("stages");
    let r = req(0, 5, 1_000_000, "A=rise; B=fall,within=2us", 0, 10, Some(1), &dir);
    let a = reg()
        .capture("demo:?lines=8", &r, &Open::new("t"), &Ctl::new())
        .unwrap();
    assert_eq!(windows(&a, &[0, 5]), vec![(64, 10, 0)]);
    clean(&a, &dir);
    // the counter's D1 (clock, mode 0) and D4 (data) with no CS: 8 bits from the first rising edge each; D4 at the
    // rising edges of D1 (2 + 4j) is bit 4 of 2 + 4j: 0,0,0,0,1,1,1,1 -> 0x0f at the 8th edge (tick 30)
    let dir = scratch("spi");
    let r = req(1, 4, 1_000_000, "spi(A,B)=0x0f", 0, 8, Some(1), &dir);
    let a = reg()
        .capture("demo:?lines=8", &r, &Open::new("t"), &Ctl::new())
        .unwrap();
    assert_eq!(windows(&a, &[1, 4]), vec![(30, 8, 0)]);
    clean(&a, &dir);
}

#[test]
fn a_slow_evaluator_drops_evaluation_not_data() {
    // 4 MHz, two lines; the evaluator held 40 ms a piece of 65536 samples (16 ms of the stream) and a ring of 256 KiB:
    // it falls behind, the ring lets go what it did not reach, and it says so; the stream loses nothing
    let dir = scratch("slow");
    let mut r = req(3, 6, 4_000_000, "A=rise,B=1", 0, 200_000, None, &dir);
    r.duration_s = Some(1.2);
    let t = r.soft_trigger.as_mut().unwrap();
    t.hold = Some(Duration::from_millis(40));
    t.ring_bytes = Some(256 << 10);
    let a = reg()
        .capture("demo:?lines=8", &r, &Open::new("t"), &Ctl::new())
        .unwrap();
    assert!(a.lost.is_empty(), "{:?}", a.lost);
    assert_eq!(a.meta["probe"]["drops"]["dropped_bytes"], 0);
    let m = &a.meta["soft_trigger"];
    assert!(m["skipped_samples"].as_u64().unwrap() > 0, "{m}");
    assert!(m["ring_most"].as_u64().unwrap() <= 256 << 10, "{m}");
    // what it kept is the counter where it says
    let w = windows(&a, &[3, 6]);
    assert!(!w.is_empty(), "{m}");
    for (t0, _, trig) in &w {
        let at = (t0 + trig) as u64;
        assert!(at % 16 == 8 && (at >> 6) & 1 == 1, "a trigger at {at}");
    }
    clean(&a, &dir);
}

#[test]
fn a_stopped_capture_keeps_what_came() {
    // the window after the first match runs 10 s; stopped at 0.3 s it is kept as far as it came, marked cut short
    let dir = scratch("stopped");
    let r = req(3, 6, 1_000_000, "A=rise,B=1", 20, 10_000_000, None, &dir);
    let ctl = Ctl::new();
    let c2 = ctl.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        c2.stop();
    });
    let a = reg().capture("demo:?lines=8", &r, &Open::new("t"), &ctl).unwrap();
    assert!(a.lost.is_empty());
    let w = windows(&a, &[3, 6]);
    assert_eq!(w.len(), 1);
    assert_eq!((w[0].0, w[0].2), (52, 20));
    assert!(w[0].1 > 1000 && w[0].1 < 10_000_000, "{w:?}");
    assert_eq!(a.parts.as_ref().unwrap()[0].meta["cut_short"], true);
    assert_eq!(a.meta["soft_trigger"]["short"], 1);
    clean(&a, &dir);
}

#[test]
fn a_ring_keeps_the_last_samples_at_the_end() {
    // the stream's end (its duration): one window of the last 1000 samples, the trigger at the end
    let dir = scratch("ring");
    let mut r = req(3, 6, 1_000_000, "end", 1000, 1, Some(1), &dir);
    r.duration_s = Some(0.05);
    let a = reg()
        .capture("demo:?lines=8", &r, &Open::new("t"), &Ctl::new())
        .unwrap();
    assert!(a.lost.is_empty(), "{:?}", a.lost);
    // (the demo sends in pieces: its end at the duration or a little past it)
    let w = windows(&a, &[3, 6]);
    assert_eq!(w.len(), 1, "{w:?}");
    assert_eq!((w[0].1, w[0].2), (1000, 1000));
    assert!(w[0].0 >= 49_000, "{w:?}");
    let m = &a.meta["soft_trigger"];
    assert_eq!((m["spec"].as_str(), m["kept"].as_u64()), (Some("end"), Some(1)));
    clean(&a, &dir);
    // until stopped: the last 2000 samples before the stop, wherever it came
    let dir = scratch("ring-stop");
    let mut r = req(3, 6, 1_000_000, "end", 2000, 1, None, &dir);
    r.duration_s = Some(10.0);
    let ctl = Ctl::new();
    let c2 = ctl.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        c2.stop();
    });
    let t = Instant::now();
    let a = reg().capture("demo:?lines=8", &r, &Open::new("t"), &ctl).unwrap();
    assert!(t.elapsed() < Duration::from_secs(5));
    let w = windows(&a, &[3, 6]);
    assert_eq!(w.len(), 1, "{w:?}");
    assert_eq!((w[0].1, w[0].2), (2000, 2000));
    assert!(w[0].0 > 10_000, "{w:?}");
    clean(&a, &dir);
    // nothing to keep is refused
    let r = req(3, 6, 1_000_000, "end", 0, 1, Some(1), &dir);
    assert!(r.check().unwrap_err().to_string().contains("ring"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_ring_shows_the_stream_to_a_watcher_while_it_runs() {
    // a ring keeps its one window at the end; a watcher sees the stream as it comes (as without a trigger), from its
    // tick 0 on in one part, and not the window again
    let dir = scratch("ring-live");
    let mut r = req(3, 6, 1_000_000, "end", 1000, 1, Some(1), &dir);
    r.duration_s = Some(0.05);
    let lives = Arc::new(Mutex::new(vec![]));
    let l2 = lives.clone();
    let ctl = Ctl::new().watching(move |l| l2.lock().unwrap().push(l.clone()));
    let a = reg().capture("demo:?lines=8", &r, &Open::new("t"), &ctl).unwrap();
    assert_eq!(windows(&a, &[3, 6]).len(), 1);
    let lives = lives.lock().unwrap();
    let spans: Vec<(usize, i64, u64, u64)> = lives
        .iter()
        .flat_map(|l| l.spans.iter().map(|s| (s.part, s.tick0, s.first, s.samples)))
        .collect();
    assert!(spans.iter().all(|s| s.0 == 0 && s.1 == 0), "{spans:?}");
    // one stretch from 0 on, each span where the one before ended
    assert_eq!(spans.first().map(|s| s.2), Some(0), "{spans:?}");
    assert!(spans.windows(2).all(|w| w[1].2 == w[0].2 + w[0].3), "{spans:?}");
    let told: u64 = spans.iter().map(|s| s.3).sum();
    assert!(told >= 49_000, "{told}");
    clean(&a, &dir);
}

#[test]
fn a_watcher_sees_the_windows_only() {
    let dir = scratch("live");
    let r = req(3, 6, 1_000_000, "A=rise,B=1", 20, 100, Some(2), &dir);
    let lives = Arc::new(Mutex::new(vec![]));
    let l2 = lives.clone();
    let ctl = Ctl::new().watching(move |l| l2.lock().unwrap().push(l.clone()));
    let a = reg().capture("demo:?lines=8", &r, &Open::new("t"), &ctl).unwrap();
    let lives = lives.lock().unwrap();
    let spans: Vec<(usize, i64, u64)> = lives
        .iter()
        .flat_map(|l| l.spans.iter().map(|s| (s.part, s.tick0, s.samples)))
        .collect();
    let total: u64 = spans.iter().map(|s| s.2).sum();
    assert_eq!(total, 240, "{spans:?}");
    assert!(
        spans
            .iter()
            .all(|s| (s.0 == 0 && s.1 == 52) || (s.0 == 1 && s.1 == 180)),
        "{spans:?}"
    );
    clean(&a, &dir);
}

#[test]
fn refused_where_it_cannot_run() {
    let dir = scratch("refused");
    let mut r = req(3, 6, 1_000_000, "A=rise", 0, 100, Some(1), &dir);
    let e = reg()
        .capture("demo:?type=memory", &r, &Open::new("t"), &Ctl::new())
        .unwrap_err()
        .to_string();
    assert!(e.contains("streams"), "{e}");
    r.mode = Mode::OneShot;
    r.samples = 1000;
    r.duration_s = None;
    assert!(r.check().unwrap_err().to_string().contains("for a stream"));
    r.mode = Mode::Stream;
    r.soft_trigger = Some(SoftTrigger::parse("C=rise").unwrap());
    assert!(r.check().unwrap_err().to_string().contains("no line C"));
    let _ = std::fs::remove_dir_all(&dir);
}
