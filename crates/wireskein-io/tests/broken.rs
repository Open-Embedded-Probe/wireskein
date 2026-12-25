//! Files with something wrong in them (`wrong/mod.rs`) read: each is refused with words, or gives a capture that
//! keeps to what every other part of WireSkein takes for granted, and that can be written again in every form.

mod wrong;

use wireskein_io::{Capture, read_bytes};

/// What a capture is, whatever file it came from.
fn sound(cap: &Capture) {
    assert!(cap.tick_hz.0 > 0 && cap.tick_hz.1 > 0, "tick_hz {:?}", cap.tick_hz);
    assert!(!cap.parts.is_empty());
    for p in &cap.parts {
        assert!((0..1 << 57).contains(&p.ticks), "{} ticks", p.ticks);
        for l in &p.lines {
            assert!(l.initial < 2 && l.step > 0 && l.phase >= 0, "{l:?}");
            assert!(
                l.edges.first().is_none_or(|&t| t >= 0),
                "{}: {:?}",
                l.name,
                l.edges.first()
            );
            assert!(
                l.edges.last().is_none_or(|&t| t < p.ticks),
                "{}: {:?} of {}",
                l.name,
                l.edges.last(),
                p.ticks
            );
            assert!(l.edges.windows(2).all(|w| w[0] < w[1]), "{}: out of order", l.name);
        }
        for a in &p.analog {
            assert!(
                a.rate_hz.0 > 0 && a.rate_hz.1 > 0 && a.t0_ticks.1 > 0,
                "{}: {:?} {:?}",
                a.name,
                a.rate_hz,
                a.t0_ticks
            );
        }
    }
}

/// What was written as `ext` read back: the same lines, by name, with the same changes.
fn same(cap: &Capture, back: &Capture, ext: &str) {
    let of = |c: &Capture| -> Vec<(String, u8, Vec<i64>)> {
        let lines = c.parts[0].lines.iter();
        // (a change at tick 0 is what the line starts at: samples cannot say more)
        let from = |l: &wireskein_io::Line| match l.edges.first() {
            Some(0) => (1 - l.initial, l.edges[1..].to_vec()),
            _ => (l.initial, l.edges.clone()),
        };
        let mut v: Vec<_> = lines.map(|l| (l.name.clone(), from(l).0, from(l).1)).collect();
        v.sort();
        v
    };
    let (want, got) = (of(cap), of(back));
    let names = |v: &[(String, u8, Vec<i64>)]| v.iter().map(|l| l.0.clone()).collect::<Vec<_>>();
    assert_eq!(names(&got), names(&want), "written as {ext}: the names");
    for (g, w) in got.iter().zip(&want) {
        assert!(
            g == w,
            "written as {ext}, {}: {} {:?}..., was {} {:?}...",
            w.0,
            g.1,
            &g.2[..g.2.len().min(5)],
            w.1,
            &w.2[..w.2.len().min(5)]
        );
    }
}

#[test]
fn a_file_with_something_wrong_is_refused_or_read_sound() {
    let dir = std::env::temp_dir().join(format!("wireskein-broken-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let out = dir.clone();
    let read = std::sync::atomic::AtomicUsize::new(0);
    let seeds = wrong::seeds(0..1500);
    let n = seeds.end - seeds.start;
    let counted = std::panic::AssertUnwindSafe(&read);
    wrong::each(seeds, move |name, bytes| {
        let cap = match read_bytes(bytes) {
            Ok(c) => c,
            Err(e) => {
                let seed: u64 = name["seed-".len()..].split('.').next().unwrap().parse().unwrap();
                assert!(seed >= 40, "a sound file refused: {e}");
                assert!(!e.is_empty());
                return;
            }
        };
        sound(&cap);
        counted.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        for ext in ["wireskein", "sr", "vcd", "csv"] {
            // (a .sr has every tick in it: a few thousand million of them are written right, and slowly)
            if ext == "sr" && cap.parts[0].ticks > 1 << 26 {
                continue;
            }
            let p = out.join(format!("out.{ext}"));
            // (refused in words: a form that cannot hold it)
            let wrote = match ext {
                "csv" => wireskein_io::csv::write_csv(&p, &cap),
                _ => wireskein_io::write::write(&p, &cap, &[]),
            };
            if wrote.is_ok() {
                match wireskein_io::read(&p) {
                    Ok(c) => {
                        sound(&c);
                        same(&cap, &c, ext);
                    }
                    // (a tick or none of it: one row has no time to tell a rate from)
                    Err(e) => assert!(
                        ext == "csv" && cap.parts[0].ticks <= 1,
                        "written as {ext}, not read: {e}"
                    ),
                }
            }
        }
    });
    let read = read.into_inner();
    std::fs::remove_dir_all(&dir).unwrap();
    eprintln!("{read} of {n} read");
    assert!(
        n < 1000 || read as u64 * 5 > n,
        "{read} of {n} read: the files are too wrong to tell much"
    );
}
