//! "Trigger now" on a real OEP probe (op 0x13, `Ctl::force_trigger`): a one-shot waiting on a line nothing drives
//! ends soon after the force is asked, not at its timeout. Run with WIRESKEIN_BENCH_OEP=oep://<unit_id>:
//! cargo test -p wireskein-oep --test probe_force -- --ignored --nocapture. The probe is held by its own lease;
//! it reads GPIO30..36 only (a P4X on 0.0.69 refuses GPIO37) (GPIO34: nothing on it on the bench).

use std::time::{Duration, Instant};
use wireskein_capture::{Ctl, Driver, Open, Request};
use wireskein_oep::driver::Oep;

#[test]
#[ignore]
fn a_probe_s_capture_taken_at_once_when_forced() {
    let Ok(target) = std::env::var("WIRESKEIN_BENCH_OEP") else {
        eprintln!("no bench probe (WIRESKEIN_BENCH_OEP)");
        return;
    };
    let mut dev = Oep.open(&target, &Open::new("wireskein-test")).unwrap();
    let caps = dev.caps().unwrap();
    assert_eq!(
        caps.extra.get("force_trigger"),
        Some(&serde_json::json!(true)),
        "{:?}",
        caps.extra
    );
    let lines: Vec<(String, String)> = (0..7).map(|k| (format!("L{k}"), format!("GPIO{}", 30 + k))).collect();
    let mut req = Request::new(lines, 10_000_000, 200_000);
    req.trigger = Some(("L4".into(), "rise".into()));
    req.pretrigger = Some(20_000);
    req.timeout_s = 20.0;
    let ctl = Ctl::new();
    let c2 = ctl.clone();
    let asks = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(1500));
        c2.force_trigger();
    });
    let t0 = Instant::now();
    let got = dev.capture(&req, &ctl);
    let took = t0.elapsed();
    asks.join().unwrap();
    dev.close().unwrap();
    let got = got.unwrap();
    println!("took {took:?}; meta {}", serde_json::Value::Object(got.meta.clone()));
    assert!(
        took >= Duration::from_millis(1400),
        "ended before the force: the line moved? {took:?}"
    );
    assert!(
        took < Duration::from_secs(10),
        "the force did not end the wait: {took:?}"
    );
}
