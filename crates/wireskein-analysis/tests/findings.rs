//! What is worth a look, found by itself (`findings::of`): on lines worked out here, each with one thing wrong, and on
//! the same lines with nothing wrong, where nothing may be said.

use serde_json::{Value, json};
use wireskein_analysis::{Shape, analyze_found};
use wireskein_io::Line;

const HZ: f64 = 10e6;
const Q: i64 = 25; // a quarter of a 100 kHz clock

fn line(name: &str, initial: u8, edges: Vec<i64>) -> Line {
    Line {
        name: name.into(),
        initial,
        edges,
        step: 1,
        phase: 0,
        reduction: None,
        acquisition: Default::default(),
    }
}

/// An I2C bus written clock by clock.
struct Bus {
    t: i64,
    scl: Vec<i64>,
    sda: Vec<i64>,
    level: u8,
}

impl Bus {
    fn new() -> Bus {
        Bus {
            t: 600,
            scl: vec![],
            sda: vec![],
            level: 1,
        }
    }
    fn data(&mut self, v: u8) {
        if self.level != v {
            self.sda.push(self.t);
            self.level = v;
        }
    }
    fn start(&mut self) {
        self.data(0);
        self.t += 2 * Q;
        self.scl.push(self.t);
        self.t += Q;
    }
    fn bit(&mut self, v: u8) {
        self.data(v);
        self.t += Q;
        self.scl.push(self.t);
        self.t += 2 * Q;
        self.scl.push(self.t);
        self.t += Q;
    }
    fn byte(&mut self, v: u8, nak: u8) {
        (0..8).rev().for_each(|k| self.bit(v >> k & 1));
        self.bit(nak);
    }
    fn stop(&mut self) {
        self.data(0);
        self.t += Q;
        self.scl.push(self.t);
        self.t += 2 * Q;
        self.data(1);
        self.t += 600;
    }
    /// A write of `bytes` to `addr`, the clock held for `hold` ticks after the address.
    fn write(&mut self, addr: u8, bytes: &[u8], hold: i64) {
        self.start();
        self.byte(addr << 1, 0);
        self.t += hold;
        bytes.iter().for_each(|b| self.byte(*b, 0));
        self.stop();
    }
    fn found(self) -> Vec<Value> {
        found(vec![line("SCL", 1, self.scl), line("SDA", 1, self.sda)], self.t)
    }
}

fn found(lines: Vec<Line>, n: i64) -> Vec<Value> {
    let (claims, _, found) =
        analyze_found(&lines, &Default::default(), HZ, n, &json!({}), &Shape::of("final")).unwrap();
    assert_eq!(claims.len(), 1, "{claims:?}");
    found
}

fn kinds(f: &[Value]) -> Vec<&str> {
    f.iter().map(|x| x["kind"].as_str().unwrap()).collect()
}

#[test]
fn a_good_bus_has_nothing_to_say_and_a_held_clock_is_named_on_its_line() {
    let mut b = Bus::new();
    (0..4).for_each(|k| b.write(0x40, &[0x12, k, 0x5a], 0));
    assert_eq!(b.found(), Vec::<Value>::new());

    let mut b = Bus::new();
    b.write(0x40, &[0x12, 0x34, 0x5a], 0);
    b.write(0x40, &[0x12, 0x34, 0x5a], 5000);
    let f = b.found();
    assert_eq!(kinds(&f), ["clock_stretch"], "{f:?}");
    assert_eq!((&f[0]["level"], &f[0]["lines"]), (&json!("note"), &json!(["SCL"])));
    assert_eq!((&f[0]["addr"], &f[0]["after"]), (&json!(0x40), &json!(0)));
    let held = f[0]["e"].as_i64().unwrap() - f[0]["s"].as_i64().unwrap();
    assert!((5000..5000 + 3 * Q).contains(&held), "{held}");
}

#[test]
fn nobody_there_one_that_was_busy_and_a_scan_are_told_apart() {
    let ask = |b: &mut Bus, a: u8| {
        b.start();
        b.byte(a << 1, 1);
        b.stop();
    };
    let mut b = Bus::new();
    b.write(0x40, &[0x12, 0x34], 0);
    ask(&mut b, 0x48);
    ask(&mut b, 0x40);
    b.write(0x40, &[0x12, 0x35], 0);
    let f = b.found();
    assert_eq!(kinds(&f), ["no_answer", "address_busy"], "{f:?}");
    assert_eq!((&f[0]["addr"], &f[0]["level"]), (&json!(0x48), &json!("error")));

    let mut b = Bus::new();
    (0x08..0x20).for_each(|a| ask(&mut b, a));
    b.write(0x40, &[], 0);
    let f = b.found();
    assert_eq!(kinds(&f), ["address_scan"], "{f:?}");
    assert_eq!((&f[0]["silent"], &f[0]["answered"]), (&json!(24), &json!([0x40])));
}

#[test]
fn a_line_held_low_and_a_thin_pulse() {
    let mut b = Bus::new();
    (0..3).for_each(|k| b.write(0x40, &[0x12, k, 0x5a], 0));
    let at = b.t;
    b.data(0);
    b.t += 9000;
    let f = b.found();
    assert_eq!(kinds(&f), ["sda_held"], "{f:?}");
    assert_eq!((&f[0]["s"], &f[0]["lines"]), (&json!(at), &json!(["SDA"])));

    // (SDA low through the first data byte's zeros: a pulse of 3 samples there)
    let mut b = Bus::new();
    (0..4).for_each(|k| b.write(0x40, &[0x00, k, 0x5a], 0));
    let t = 600 + 3 * Q + 11 * 4 * Q + 2;
    let k = b.sda.partition_point(|&x| x < t);
    b.sda.splice(k..k, [t, t + 3]);
    let f = b.found();
    assert_eq!(kinds(&f), ["spike"], "{f:?}");
    assert_eq!((&f[0]["s"], &f[0]["e"]), (&json!(t), &json!(t + 3)));
    assert_eq!(f[0]["lines"], json!(["SDA"]));
}

#[test]
fn a_uart_off_the_usual_speed() {
    let sent = |baud: f64| {
        let (mut t, mut e, mut was) = (2000.0, vec![], 1u8);
        for c in b"temp=25.5\r\nhumi=48.2\r\n" {
            for b in std::iter::once(0).chain((0..8).map(|k| c >> k & 1)).chain([1]) {
                if b != was {
                    e.push(t as i64);
                    was = b;
                }
                t += HZ / baud;
            }
        }
        found(vec![line("TX", 1, e)], t as i64 + 2000)
    };
    assert_eq!(sent(115_200.0), Vec::<Value>::new());
    assert_eq!(sent(116_300.0), Vec::<Value>::new());
    let f = sent(108_300.0);
    assert_eq!(kinds(&f), ["speed_off"], "{f:?}");
    assert_eq!((&f[0]["usual"], &f[0]["percent"]), (&json!(115200), &json!(-6.0)));
}
