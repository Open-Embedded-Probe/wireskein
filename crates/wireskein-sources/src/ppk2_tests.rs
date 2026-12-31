//! The driver against a stand-in kit: it tells of itself in text, and from the command to measure on sends words whose
//! current and lines are known.

use super::*;
use std::sync::Mutex;

/// The current it is given to send: 5 mA, from sample 1000 on 50 mA (another range), from 2000 on 5 mA again.
fn amps(at: u64) -> f64 {
    if (1000..2000).contains(&at) { 0.05 } else { 0.005 }
}

const R: [f64; 5] = [1003.35, 101.58, 10.3, 0.96, 0.056];

fn word(at: u64) -> u32 {
    let a = amps(at);
    let k = if a > 0.01 { 3 } else { 2 };
    let reading = (a * R[k] / (1.8 / 163_840.0) / 4.0).round() as u32;
    // D0 turns every 50 samples, D7 is high
    let lines = (at / 50 % 2) as u32 | 0x80;
    reading | (k as u32) << 14 | (at as u32 & 63) << 18 | lines << 24
}

fn about() -> String {
    let r: String = (0..5).map(|k| format!("R{k}: {}\n", R[k])).collect();
    format!("Calibrated: 1\n{r}VDD: 3000\nHW: 9173\nmode: 1\nIA: 56\nEND\n")
}

/// A kit whose stream is `bytes`, and the commands it got.
fn kit(bytes: Vec<u8>) -> (Kit, Arc<Mutex<Vec<Vec<u8>>>>) {
    let said: Arc<Mutex<Vec<Vec<u8>>>> = Arc::default();
    let log = said.clone();
    let answer = move |b: &[u8]| {
        log.lock().unwrap().push(b.to_vec());
        match b[0] {
            // (in two pieces)
            ABOUT => about().as_bytes().chunks(90).map(<[u8]>::to_vec).collect(),
            MEASURE => bytes.chunks(333).map(<[u8]>::to_vec).collect(),
            _ => vec![],
        }
    };
    let k = Kit::over(Transport::scripted(answer, false), "test", Some("C0FFEE")).unwrap();
    said.lock().unwrap().clear();
    (k, said)
}

fn stream(n: u64) -> Vec<u8> {
    (0..n).flat_map(|k| word(k).to_le_bytes()).collect()
}

fn asked(lines: &[&str], n: u64) -> Request {
    let mut r = Request::new(lines.iter().map(|l| (l.to_string(), l.to_string())).collect(), RATE, n);
    r.analog = vec![("Current".into(), CURRENT.into(), None)];
    r
}

fn current(p: &Part) -> (&AnalogChan, Vec<f64>) {
    let c = p.channels.iter().find_map(|c| match c {
        Chan::Analog(a) => Some(a),
        _ => None,
    });
    let c = c.expect("a current");
    let of = |b: &[u8]| (i64::from(u32::from_le_bytes(b.try_into().unwrap())) - NA_ZERO) as f64 * 1e-9;
    (c, c.data.chunks(4).map(of).collect())
}

fn spent(a: Acquired) {
    a.discard();
}

#[test]
fn a_current_and_its_lines_by_one_clock() {
    let (mut k, said) = kit(stream(3500));
    let a = k.capture(&asked(&["D0", "D7"], 3000), &Ctl::new()).unwrap();
    let parts = a.parts.as_ref().unwrap();
    assert_eq!((parts.len(), a.lost.len(), a.tick_hz), (1, 0, (RATE, 1)));
    let p = &parts[0];
    assert_eq!(p.samples, Some(3000));
    let Chan::Bits { data, n, .. } = &p.channels[0] else {
        panic!("D0")
    };
    let bits = data.bytes().unwrap();
    assert_eq!(*n, 3000);
    assert!((0..3000).all(|t| u64::from(bits[t / 8] >> (t % 8) & 1) == t as u64 / 50 % 2));
    let (c, v) = current(p);
    assert_eq!((c.n, c.unit, c.t0), (3000, "A", Ratio::int(0)));
    // (half a step of the converter, but for the readings that settle)
    let settling = |t: u64| (1000..1003).contains(&t) || (2000..2003).contains(&t);
    for (t, x) in v.iter().enumerate().filter(|(t, _)| !settling(*t as u64)) {
        assert!((x - amps(t as u64)).abs() < 3e-5, "{t}: {x}");
    }
    // measuring first, then the board's supply on, which stays on: it is the board's own
    assert_eq!(
        *said.lock().unwrap(),
        [vec![MODE, AMMETER], vec![MEASURE], vec![POWER, 1], vec![STOP]]
    );
    spent(a);
}

#[test]
fn a_board_is_fed_only_when_asked_and_no_longer_than_the_capture() {
    let (mut k, said) = kit(stream(200));
    let mut r = asked(&["D0"], 100);
    r.set_option("source_v", &json!(3.3)).unwrap();
    spent(k.capture(&r, &Ctl::new()).unwrap());
    let fed = [
        vec![POWER, 0],
        vec![VOLTAGE, 0x0C, 0xE4],
        vec![MODE, SOURCE],
        vec![MEASURE],
        vec![POWER, 1],
        vec![STOP],
        vec![POWER, 0],
    ];
    assert_eq!(*said.lock().unwrap(), fed);
    said.lock().unwrap().clear();
    r.set_option("leave_on", &json!(true)).unwrap();
    spent(k.capture(&r, &Ctl::new()).unwrap());
    assert_eq!(said.lock().unwrap().last().unwrap(), &vec![STOP]);
    for v in [0.5, 5.5, 12.0] {
        r.set_option("source_v", &json!(v)).unwrap();
        assert!(k.capture(&r, &Ctl::new()).is_err(), "{v} V");
    }
}

#[test]
fn settings_in_its_address() {
    let (mut k, said) = kit(stream(200));
    k.set = settings("source_v=1.8&leave_on=true").unwrap();
    assert_eq!(k.caps().unwrap().options[0].default, json!(1.8));
    spent(k.capture(&asked(&["D0"], 100), &Ctl::new()).unwrap());
    assert!(said.lock().unwrap().contains(&vec![VOLTAGE, 0x07, 0x08]));
    assert_eq!(said.lock().unwrap().last().unwrap(), &vec![STOP]);
    for bad in ["source_v=12", "source_v=on", "volts=3.3", "analog_rate_hz=1000"] {
        assert!(settings(bad).is_err(), "{bad}");
    }
}

#[test]
fn a_loss_is_told_by_the_count_and_each_part_has_its_own_current() {
    // samples 1200 to 1229 never came; later 4 x 10 + 2 bytes are missing, which moves every word after them
    let mut b = stream(4000);
    b.drain(2500 * 4 + 2..2510 * 4 + 4);
    b.drain(1200 * 4..1230 * 4);
    let (mut k, _) = kit(b);
    let mut r = asked(&["D0"], 3500);
    r.on_loss_stop = false;
    let a = k.capture(&r, &Ctl::new()).unwrap();
    let parts = a.parts.as_ref().unwrap();
    let said: Vec<_> = parts.iter().map(|p| (p.tick0.unwrap(), p.samples.unwrap())).collect();
    assert_eq!((said[0], said[1]), ((0, 1200), (1230, 1270)));
    assert_eq!(said[2].0 + said[2].1 as i64, 3500);
    assert!((2511..2515).contains(&said[2].0), "{said:?}");
    assert_eq!(a.lost.len(), 2);
    assert!(
        a.lost
            .iter()
            .all(|l| l.reason.starts_with("samples from the PPK2 were lost")),
        "{:?}",
        a.lost
    );
    for p in parts {
        let (c, v) = current(p);
        assert_eq!((c.n, c.t0), (p.samples.unwrap(), Ratio::int(0)));
        let last = p.tick0.unwrap() as u64 + c.n - 1;
        assert!((v[v.len() - 1] - amps(last)).abs() < 3e-5);
    }
    spent(a);
}

#[test]
fn the_current_alone_and_as_means() {
    let (mut k, _) = kit(stream(3000));
    let mut r = asked(&[], 25);
    r.rate_hz = 1000;
    let a = k.capture(&r, &Ctl::new()).unwrap();
    let p = &a.parts.as_ref().unwrap()[0];
    assert_eq!(p.channels.len(), 1, "no line that was not asked for");
    let (c, v) = current(p);
    assert_eq!((c.n, c.rate, c.t0), (25, Ratio::int(1000), Ratio::new(99, 2)));
    assert!((v[0] - 0.005).abs() < 3e-5 && (v[15] - 0.05).abs() < 3e-5 && (v[24] - 0.005).abs() < 3e-5);
    spent(a);

    r.rate_hz = 30_000;
    assert!(
        k.capture(&r, &Ctl::new()).is_err(),
        "a rate that does not divide its own"
    );
    let mut r = asked(&["D0"], 100);
    r.rate_hz = 1_000_000;
    let e = k.capture(&r, &Ctl::new()).unwrap_err().to_string();
    assert!(e.contains("100000"), "{e}");
}

#[test]
fn one_that_falls_silent_or_is_something_else() {
    let (mut k, said) = kit(stream(500));
    let a = k.capture(&asked(&["D0"], 3000), &Ctl::new()).unwrap();
    assert_eq!(a.parts.as_ref().unwrap()[0].samples, Some(500), "what came is kept");
    assert!(a.lost[0].stopped && a.meta["ended_by"] == "link");
    assert_eq!(said.lock().unwrap().last().unwrap(), &vec![STOP]);
    spent(a);
    let deaf = Transport::scripted(|_| vec![b"login: ".to_vec()], false);
    assert!(Kit::over(deaf, "test", None).is_err());
}

#[test]
fn values_of_its_calibration() {
    let t = Told::of(&about()).unwrap();
    assert_eq!((t.get("HW"), t.get("MODE")), (Some(9173.0), Some(1.0)));
    assert_eq!(t.calibration().r, R);
    assert!(Told::of("R0: 1.0\nR1: 1.0").is_none(), "not all of it");
    assert!(Told::of("2.0\nVDD: 3000\nEND\n").is_none(), "its start cut off");
}

/// A kit on a TCP port, for the programs: `wireskein-rs capture --source ppk2:tcp:127.0.0.1:PORT`, two minutes.
#[test]
#[ignore = "a kit to try the programs against, for two minutes"]
fn a_kit_to_try() {
    let on = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    println!("ppk2:tcp:{}", on.local_addr().unwrap());
    let until = Instant::now() + Duration::from_secs(120);
    on.set_nonblocking(true).unwrap();
    while Instant::now() < until {
        let Ok((mut s, _)) = on.accept() else {
            std::thread::sleep(Duration::from_millis(20));
            continue;
        };
        s.set_nonblocking(true).unwrap();
        let mut from: Option<(Instant, u64)> = None;
        let mut b = [0u8; 64];
        loop {
            match s.read(&mut b) {
                Ok(0) => break,
                Ok(n) => {
                    for c in &b[..n] {
                        match *c {
                            ABOUT => s.write_all(about().as_bytes()).unwrap(),
                            MEASURE => from = Some((Instant::now(), 0)),
                            STOP => from = None,
                            _ => {}
                        }
                    }
                }
                Err(_) => std::thread::sleep(Duration::from_millis(5)),
            }
            if let Some((t0, sent)) = &mut from {
                let to = t0.elapsed().as_micros() as u64 / 10;
                let w: Vec<u8> = (*sent..to).flat_map(|k| word(k % 64_000).to_le_bytes()).collect();
                s.set_nonblocking(false).unwrap();
                if s.write_all(&w).is_err() {
                    break;
                }
                s.set_nonblocking(true).unwrap();
                *sent = to;
            }
        }
    }
}
