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
    /// A read of `bytes` from `addr`, `wait` ticks after what was before.
    fn read(&mut self, addr: u8, bytes: &[u8], wait: i64) {
        self.t += wait;
        self.start();
        self.byte(addr << 1 | 1, 0);
        for (k, b) in bytes.iter().enumerate() {
            self.byte(*b, u8::from(k + 1 == bytes.len()));
        }
        self.stop();
    }
    /// An address nobody answers.
    fn nobody(&mut self, addr: u8) {
        self.start();
        self.byte(addr << 1, 1);
        self.stop();
    }
    fn found(self) -> Vec<Value> {
        found(vec![line("SCL", 1, self.scl), line("SDA", 1, self.sda)], self.t)
    }
}

fn found(lines: Vec<Line>, n: i64) -> Vec<Value> {
    found_of(lines, n, 1)
}

/// Of a recording that `buses` are read of.
fn found_of(lines: Vec<Line>, n: i64, buses: usize) -> Vec<Value> {
    let (claims, _, found) =
        analyze_found(&lines, &Default::default(), HZ, n, &json!({}), &Shape::of("final")).unwrap();
    assert_eq!(claims.len(), buses, "{claims:?}");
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

    // SCL stops while SDA goes on: said where it stopped, on SCL
    let mut b = Bus::new();
    (0..12).for_each(|k| b.write(0x40, &[0x12, k, 0x5a], 0));
    let cut = (b.scl.len() / 2) & !1;
    let at = b.scl[cut - 1];
    b.scl.truncate(cut);
    let f = b.found();
    let stopped: Vec<&Value> = f.iter().filter(|x| x["kind"] == "clock_stopped").collect();
    assert_eq!(stopped.len(), 1, "{f:?}");
    assert_eq!((&stopped[0]["s"], &stopped[0]["lines"]), (&json!(at), &json!(["SCL"])));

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

#[test]
fn a_gps_that_looks_for_its_satellites() {
    let sent = |said: &[&str]| {
        let (mut t, mut e, mut was) = (200_000.0, vec![], 1u8);
        for s in said {
            let sum = s.bytes().fold(0u8, |a, c| a ^ c);
            for c in format!("${s}*{sum:02X}\r\n").bytes() {
                for b in std::iter::once(0).chain((0..8).map(|k| c >> k & 1)).chain([1]) {
                    if b != was {
                        e.push(t as i64);
                        was = b;
                    }
                    t += HZ / 9600.0;
                }
            }
        }
        found(vec![line("TX", 1, e)], t as i64 + 200_000)
    };
    let none = "GNGGA,031530.00,,,,,0,00,99.99,,,,,,";
    let some = "GNGGA,031630.00,3540.8800,N,13946.0200,E,1,08,1.01,12.3,M,39.5,M,,";
    let seen = "GPGSV,1,1,02,05,,,24,13,,,19";
    assert_eq!(sent(&[some, seen]), Vec::<Value>::new());
    let f = sent(&[none, seen, none, some]);
    assert_eq!(kinds(&f), ["no_fix"], "{f:?}");
    assert_eq!((&f[0]["in_view"], &f[0]["level"]), (&json!(2), &json!("note")));
    assert!(sent(&[none])[0]["in_view"].is_null());
}

/// An infrared link's zeros are pulses of 1.6 us on a line at rest low: nothing of it is inverted, thin or late.
#[test]
fn an_infrared_link_has_nothing_to_say() {
    let (mut e, mut t) = (vec![], 20_000.0);
    let unit = HZ / 9600.0;
    for c in b"Hello from here, 0123456789\r\n".repeat(3) {
        for b in std::iter::once(0).chain((0..8).map(|k| c >> k & 1)).chain([1]) {
            if b == 0 {
                e.extend([t as i64, t as i64 + 16]);
            }
            t += unit;
        }
    }
    let f = found(vec![line("IR", 0, e)], t as i64 + 20_000);
    assert!(f.is_empty(), "{f:?}");
}

#[test]
fn a_line_whose_changes_come_late_one_way() {
    let sent = |rise: f64, fall: f64| {
        let (bit, mut t, mut e, mut was) = (HZ / 115_200.0, 2000.0, vec![], 1u8);
        for c in b"temp=25.5\r\nhumi=48.2\r\n" {
            for b in std::iter::once(0).chain((0..8).map(|k| c >> k & 1)).chain([1]) {
                if b != was {
                    e.push((t + bit * if b == 1 { rise } else { fall }) as i64);
                    was = b;
                }
                t += bit;
            }
        }
        found(vec![line("TX", 1, e)], t as i64 + 2000)
    };
    assert_eq!(sent(0.0, 0.0), Vec::<Value>::new());
    assert_eq!(sent(0.08, 0.0), Vec::<Value>::new());
    for (rise, fall, late) in [(0.3, 0.0, "rise"), (0.0, 0.3, "fall")] {
        let f = sent(rise, fall);
        assert_eq!(kinds(&f), ["uneven_bits"], "{f:?}");
        assert_eq!((&f[0]["late"], &f[0]["lines"]), (&json!(late), &json!(["TX"])));
        let (ns, percent) = (f[0]["late_ns"].as_f64().unwrap(), f[0]["percent"].as_f64().unwrap());
        assert!((ns - 2604.0).abs() < 100.0 && (percent - 30.0).abs() <= 1.0, "{f:?}");
    }
}

/// A string of LEDs: `frames` of bytes, a rest of `rest` ticks after each, the highs of a 0 and a 1 in ns; and a stop
/// of so many ticks before bit `at` of a frame.
fn leds(frames: &[&[u8]], rest: i64, (t0, t1): (i64, i64), stop: Option<(usize, usize, i64)>) -> Vec<Value> {
    const NS: i64 = 20; // a tick
    let (mut t, mut e) = (5000, vec![]);
    for (n, data) in frames.iter().enumerate() {
        for k in 0..8 * data.len() {
            if let Some((_, _, d)) = stop.filter(|s| (s.0, s.1) == (n, k)) {
                t += d;
            }
            let one = data[k / 8] >> (7 - k % 8) & 1 == 1;
            e.extend([t, t + if one { t1 } else { t0 } / NS]);
            t += 1260 / NS;
        }
        t += rest;
    }
    let lines = [line("DIN", 0, e)];
    let shape = Shape::of("final");
    let (claims, _, found) = analyze_found(&lines, &Default::default(), 50e6, t + 5000, &json!({}), &shape).unwrap();
    assert_eq!(claims[0]["protocol"], "rgb_led", "{claims:?}");
    found
}

#[test]
fn a_string_of_leds_paused_and_one_out_of_its_times() {
    let data: &[u8] = &[0x10, 0x80, 0x33, 0x40, 0x20, 0x01, 0x05, 0xf0, 0x5a, 0x0c, 0x22, 0x71];
    let five = [data; 5];
    let usual = (400, 800);
    assert_eq!(leds(&five, 50_000, usual, None), Vec::<Value>::new());
    // 20 us between the second LED and the third, 80 us inside the third's second byte (ticks of 20 ns)
    for (at, stop, level, led) in [(48, 1000, "warn", 3), (59, 4000, "error", 3)] {
        let f = leds(&five, 50_000, usual, Some((1, at, stop)));
        assert_eq!(kinds(&f), ["led_paused"], "{f:?}");
        assert_eq!(
            (&f[0]["level"], &f[0]["led"], &f[0]["leds"]),
            (&json!(level), &json!(led), &json!(4))
        );
        let long = f[0]["e"].as_i64().unwrap() - f[0]["s"].as_i64().unwrap();
        assert!((long - stop).abs() < 60, "{f:?}");
    }
    // a rest the string always has is no pause, nor is a string of another length after it
    assert_eq!(
        leds(&[data, data, &data[..6], data], 50_000, usual, None),
        Vec::<Value>::new()
    );
    let f = leds(&five, 50_000, (580, 940), None);
    assert_eq!(kinds(&f), ["led_timing"], "{f:?}");
    assert_eq!((&f[0]["bit"], &f[0]["high_ns"]), (&json!(0), &json!(580.0)));
    let f = leds(&five, 50_000, (240, 480), None);
    assert_eq!((kinds(&f), &f[0]["bit"]), (vec!["led_timing"], &json!(1)));
}

#[test]
fn i2c_data_settling_too_late() {
    // (100 kHz: 250 ns, twenty-five samples of these)
    let with = |late: i64| {
        let mut b = Bus::new();
        (0..4).for_each(|k| b.write(0x40, &[0x12, k, 0x5a], 0));
        for e in [&mut b.scl, &mut b.sda] {
            e.iter_mut().for_each(|t| *t *= 10);
        }
        // the third bit of the first byte that moves SDA, `late` samples before its clock
        let k = b.sda.iter().position(|&t| t > b.scl[3]).unwrap();
        let rise = b.scl[b.scl.partition_point(|&t| t < b.sda[k])];
        b.sda[k] = rise - late;
        let n = (b.t + 600) * 10;
        let all = vec![line("SCL", 1, b.scl), line("SDA", 1, b.sda)];
        analyze_found(&all, &Default::default(), HZ * 10.0, n, &json!({}), &Shape::of("final"))
            .unwrap()
            .2
    };
    assert_eq!(with(40), Vec::<Value>::new());
    let f = with(12);
    assert_eq!(kinds(&f), ["short_setup"], "{f:?}");
    assert_eq!(
        (&f[0]["setup_ns"], &f[0]["limit_ns"], &f[0]["bits"], &f[0]["lines"]),
        (&json!(120.0), &json!(250.0), &json!(1), &json!(["SDA"]))
    );
}

#[test]
fn a_uarts_break() {
    // a line of text, the line low for `low` bits, the text again; the recording ends `rest` bits after that
    let sent = |low: i64, again: bool| {
        let (bit, mut t, mut e, mut was) = (87i64, 2000i64, vec![], 1u8);
        let mut put = |v: u8, bits: i64| {
            if v != was {
                e.push(t);
                was = v;
            }
            t += bits * bit;
        };
        for k in 0..2 {
            for c in b"boot v1.2 ready\r\n" {
                put(0, 1);
                (0..8).for_each(|k| put(c >> k & 1, 1));
                put(1, 1);
            }
            put(1, 30);
            if k == 0 {
                put(0, low);
                if !again {
                    break;
                }
                put(1, 30);
            }
        }
        found(vec![line("TX", 1, e)], t)
    };
    let f = sent(13, true);
    assert_eq!(kinds(&f), ["break"], "{f:?}");
    assert_eq!((&f[0]["level"], &f[0]["lines"]), (&json!("note"), &json!(["TX"])));
    assert_eq!(f[0]["e"].as_i64().unwrap() - f[0]["s"].as_i64().unwrap(), 13 * 87);
    let f = sent(400, true);
    assert_eq!(kinds(&f), ["break"], "{f:?}");
    let f = sent(400, false);
    assert_eq!((kinds(&f), &f[0]["level"]), (vec!["break"], &json!("warn")), "{f:?}");
}

/// A long part read in pieces says what the same part read whole says.
#[test]
fn a_part_read_in_pieces_says_the_same() {
    use wireskein_analysis::split::{Options, Split, analyze};
    let mut b = Bus::new();
    for k in 0..400 {
        match k % 40 {
            7 => b.nobody(0x48),
            // (nobody at 0x51 but at the end)
            13 if k < 300 => b.nobody(0x51),
            13 => b.write(0x51, &[1], 0),
            21 => b.write(0x40, &[0x12, 0x34], 900),
            _ => b.write(0x40, &[k as u8, 0x34], 0),
        }
    }
    // a thin pulse on the data every so often, the clock low
    let n = b.t + 1000;
    let mut sda = b.sda.clone();
    let highs: Vec<i64> = b.scl.iter().copied().skip(1).step_by(2).collect();
    for t in highs.iter().step_by(701) {
        if sda.iter().all(|x| (x - t - 6).abs() > 8) {
            sda.extend([t + 5, t + 7]);
        }
    }
    sda.sort();
    let lines = [line("SCL", 1, b.scl.clone()), line("SDA", 1, sda)];
    let short = |v: &[Value]| -> Vec<(String, i64, i64, Value)> {
        v.iter()
            .map(|f| {
                let at = |k: &str| f[k].as_i64().unwrap();
                (
                    f["kind"].as_str().unwrap().to_string(),
                    at("s"),
                    at("e"),
                    f["addr"].clone(),
                )
            })
            .collect()
    };
    let shape = Shape::of("final");
    let (_, _, whole) = analyze_found(&lines, &Default::default(), HZ, n, &json!({}), &shape).unwrap();
    let count = |k: &str| whole.iter().filter(|f| f["kind"] == json!(k)).count();
    assert_eq!(
        (count("no_answer"), count("address_busy"), count("clock_stretch")),
        (10, 8, 10)
    );
    assert!(count("spike") > 5);
    let o = Options {
        max_edges: 4000,
        min_edges: 500,
        overlap_edges: 300,
        ..Default::default()
    };
    let mut src = wireskein_io::stream::MemSource::new(&lines, n);
    let got = analyze(
        &mut src,
        HZ,
        &json!({}),
        &o,
        None,
        &Default::default(),
        None,
        "protocol",
        &Default::default(),
    );
    let Split::Pieces(claims, split, found, _) = got.unwrap() else {
        panic!("read whole")
    };
    assert!(split["pieces"].as_array().is_some_and(|p| p.len() > 3), "{split}");
    let read = claims[0]["result"]["transactions"].as_array().map_or(0, |t| t.len());
    assert_eq!(read, 400, "{split:#} {:#}", claims[0]["fit_pieces"]);
    assert_eq!(short(&found), short(&whole));
}

/// Something else on the lines part way through a long recording: that stretch is told as not read.
#[test]
fn a_stretch_not_read_is_said() {
    use wireskein_analysis::split::{Options, Split, analyze};
    let mut b = Bus::new();
    (0..200).for_each(|k| b.write(0x40, &[k as u8, 0x34], 0));
    let from = b.t;
    for _ in 0..12_000 {
        b.scl.push(b.t);
        b.t += Q;
    }
    let to = b.t;
    b.t += 600;
    (0..200).for_each(|k| b.write(0x40, &[k as u8, 0x34], 0));
    let n = b.t + 1000;
    let lines = [line("SCL", 1, b.scl), line("SDA", 1, b.sda)];
    let o = Options {
        max_edges: 4000,
        min_edges: 500,
        overlap_edges: 300,
        ..Default::default()
    };
    let mut src = wireskein_io::stream::MemSource::new(&lines, n);
    let got = analyze(
        &mut src,
        HZ,
        &json!({}),
        &o,
        None,
        &Default::default(),
        None,
        "protocol",
        &Default::default(),
    );
    let Split::Pieces(_, split, found, _) = got.unwrap() else {
        panic!("read whole")
    };
    let at: Vec<(i64, i64)> = found
        .iter()
        .filter(|f| f["kind"] == json!("not_read"))
        .map(|f| (f["s"].as_i64().unwrap(), f["e"].as_i64().unwrap()))
        .collect();
    let [(s, e)] = at[..] else {
        panic!("{at:?} of {from}..{to}: {}", split["doubtful"])
    };
    let mid = (from + to) / 2;
    assert!(s <= mid && mid < e, "{s}..{e} of {from}..{to}");
}

/// Transfers of (what is sent, what comes back) in mode 0 at 1 MHz, the select low around each.
fn spi(ts: &[(&[u8], &[u8])]) -> Vec<Value> {
    let (all, n) = spi_lines(ts);
    found(all, n)
}

fn spi_lines(ts: &[(&[u8], &[u8])]) -> (Vec<Line>, i64) {
    let (mut clk, mut cs, mut t) = (vec![], vec![], 400i64);
    let mut data = [(0u8, vec![]), (1u8, vec![])];
    for (sent, back) in ts {
        cs.push(t);
        for (a, b) in sent.iter().zip(*back) {
            for k in (0..8).rev() {
                for (d, v) in data.iter_mut().zip([a, b]) {
                    if d.0 != v >> k & 1 {
                        d.0 ^= 1;
                        d.1.push(t + 1);
                    }
                }
                clk.extend([t + 5, t + 10]);
                t += 10;
            }
        }
        t += 5;
        cs.push(t);
        t += 60;
    }
    let [(_, mosi), (_, miso)] = data;
    let all = vec![
        line("CLK", 0, clk),
        line("CS", 1, cs),
        line("MOSI", 0, mosi),
        line("MISO", 1, miso),
    ];
    (all, t + 400)
}

#[test]
fn a_chip_that_does_not_say_who_it_is_and_a_select_let_go_too_soon() {
    let page: &[u8] = &[0x03, 0, 1, 0, 0, 0, 0, 0, 0, 0];
    let held: &[u8] = &[255, 255, 255, 255, 0x57, 0x69, 0x72, 0x65, 0x53, 0x6b];
    let (who, id): (&[u8], &[u8]) = (&[0x9f, 0, 0, 0], &[255, 0xef, 0x40, 0x18]);
    assert_eq!(spi(&[(who, id), (page, held), (who, id)]), Vec::<Value>::new());

    // asked twice, silent once
    let f = spi(&[(who, id), (page, held), (who, &[255; 4])]);
    assert_eq!(kinds(&f), ["id_no_answer"], "{f:?}");
    assert_eq!((&f[0]["level"], &f[0]["lines"]), (&json!("warn"), &json!(["MISO"])));

    // no line answers at all
    let f = spi(&[(who, &[255; 4]), (page, &[255; 10]), (&[6], &[255])]);
    assert_eq!(kinds(&f), ["id_no_answer"], "{f:?}");
    assert_eq!((&f[0]["level"], &f[0]["lines"]), (&json!("note"), &json!(["MOSI"])));

    // each byte a transfer of its own
    let cut: Vec<(&[u8], &[u8])> = [0x9f, 0, 0, 0, 6, 2, 0, 1, 0, 0x57, 0x69]
        .chunks(1)
        .map(|b| (b, &[255u8][..]))
        .collect();
    let f = spi(&cut);
    assert_eq!(kinds(&f), ["cs_each_byte"], "{f:?}");
    assert_eq!((&f[0]["level"], &f[0]["lines"]), (&json!("warn"), &json!(["CS"])));
}

#[test]
fn an_spi_clock_with_a_pulse_too_many_or_too_few() {
    let read = |k: u8| -> (Vec<u8>, Vec<u8>) {
        let data = (0..8u8).map(|i| (k * 37).wrapping_add(i.wrapping_mul(91)) ^ 0x35);
        (
            [3, 0, k, 0].into_iter().chain([0; 8]).collect(),
            [255; 4].into_iter().chain(data).collect(),
        )
    };
    let ts: Vec<(Vec<u8>, Vec<u8>)> = (1..7).map(read).collect();
    let ts: Vec<(&[u8], &[u8])> = ts.iter().map(|(a, b)| (&a[..], &b[..])).collect();
    // each tick ten samples: a pulse of the clock far thinner than its half has room
    let with = |change: &dyn Fn(&mut Vec<i64>)| {
        let (mut all, n) = spi_lines(&ts);
        for l in &mut all {
            l.edges.iter_mut().for_each(|e| *e *= 10);
        }
        change(&mut all[0].edges);
        all[0].edges.sort();
        found(all, n * 10)
    };
    assert_eq!(with(&|_| ()), Vec::<Value>::new());

    // a program's clock, high for a tenth of the time: none of it is a thin pulse
    let f = with(&|e| (0..e.len() / 2).for_each(|k| e[2 * k + 1] = e[2 * k] + 11));
    assert_eq!(f, Vec::<Value>::new());

    // the fourth transfer: 96 clocks, 192 changes, from the 576th
    let f = with(&|e| {
        let at = e[3 * 192 + 40] + 20;
        e.extend([at, at + 4]);
    });
    assert_eq!(kinds(&f), ["spike"], "{f:?}");
    assert_eq!(f[0]["lines"], json!(["CLK"]));

    let f = with(&|e| {
        e.drain(3 * 192 + 40..3 * 192 + 42);
    });
    assert_eq!(kinds(&f), ["odd_clocks"], "{f:?}");
    assert_eq!(
        (&f[0]["level"], &f[0]["lines"], &f[0]["clocks"], &f[0]["word"]),
        (&json!("warn"), &json!(["CLK"]), &json!(95), &json!(8))
    );
}

#[test]
fn an_hx711_turned_off_by_its_clock_and_one_out_of_range() {
    // 1 us a half clock, a reading each 2 ms; one clock of the third held for `hold`
    let sent = |values: &[i64], hold: i64| {
        let (mut clk, mut dat, mut level, mut t) = (vec![], vec![], 1u8, 10_000i64);
        for (i, v) in values.iter().enumerate() {
            let mut to = |x: i64, l: u8| {
                if l != level {
                    dat.push(x);
                    level = l;
                }
            };
            to(t, 0);
            let mut x = t + 3000;
            for k in 0..25 {
                to(x + 1, if k < 24 { (v >> (23 - k) & 1) as u8 } else { 1 });
                let high = if (i, k) == (2, 9) { hold } else { 10 };
                clk.extend([x, x + high]);
                x += high + 10;
            }
            t += 20_000;
        }
        found(vec![line("SCK", 0, clk), line("DT", 1, dat)], t)
    };
    let values = [84213, 84377, 84290, 84301];
    assert_eq!(sent(&values, 10), Vec::<Value>::new());
    assert_eq!(sent(&values, 400), Vec::<Value>::new());
    let f = sent(&values, 750);
    assert_eq!(kinds(&f), ["chip_off"], "{f:?}");
    assert_eq!(
        (&f[0]["lines"], &f[0]["bit"], &f[0]["high_ns"]),
        (&json!(["SCK"]), &json!(9), &json!(75000.0))
    );
    let f = sent(&[84213, 0x7f_ffff, 84290], 10);
    assert_eq!(
        (kinds(&f), &f[0]["lines"]),
        (vec!["out_of_range"], &json!(["DT"])),
        "{f:?}"
    );
}

#[test]
fn a_modbus_request_refused_and_one_nobody_answers() {
    // 9600 baud, 6 ms of silence after each message
    let sent = |ms: &[&[u8]]| {
        let (mut e, mut t, mut level) = (vec![], 20_000.0f64, 1u8);
        for m in ms {
            let mut crc = 0xFFFFu16;
            for &x in *m {
                crc ^= x as u16;
                for _ in 0..8 {
                    crc = if crc & 1 != 0 { (crc >> 1) ^ 0xA001 } else { crc >> 1 };
                }
            }
            for x in m.iter().copied().chain(crc.to_le_bytes()) {
                for k in 0..10 {
                    let l = if k == 0 { 0 } else { (x as u16 | 0x100) >> (k - 1) & 1 } as u8;
                    if l != level {
                        e.push(t.round() as i64);
                        level = l;
                    }
                    t += HZ / 9600.0;
                }
            }
            t += 60_000.0;
        }
        found(vec![line("RX", 1, e)], t as i64)
    };
    let (ask, told): (&[u8], &[u8]) = (&[1, 3, 0, 0, 0, 2], &[1, 3, 4, 0, 255, 1, 226]);
    let (other, no): (&[u8], &[u8]) = (&[5, 3, 0, 10, 0, 1], &[5, 0x83, 2]);
    assert_eq!(sent(&[ask, told, other]), Vec::<Value>::new());
    // (a line of the master's own has no answers: none is missed)
    assert_eq!(sent(&[ask, ask, other]), Vec::<Value>::new());
    let f = sent(&[ask, told, other, no]);
    assert_eq!(kinds(&f), ["modbus_refused"], "{f:?}");
    assert_eq!((&f[0]["unit"], &f[0]["error"]), (&json!(5), &json!(2)));
    let f = sent(&[ask, told, other, ask, told]);
    assert_eq!(kinds(&f), ["modbus_no_answer"], "{f:?}");
    assert_eq!((&f[0]["unit"], &f[0]["lines"]), (&json!(5), &json!(["RX"])));
}

#[test]
fn a_lin_header_no_slave_answers() {
    // 19200 baud: a break of 13 bits, the sync, the identifier with its parity, and the answer or none
    let sent = |headers: &[(u8, bool)]| {
        let (mut e, mut t) = (vec![], 20_000.0f64);
        let bit = HZ / 19200.0;
        for &(pid, answered) in headers {
            e.push(t as i64);
            t += 13.0 * bit;
            e.push(t as i64);
            t += bit;
            let data = [0x55u8, pid, 1, 2, 3, !6];
            for x in &data[..if answered { 6 } else { 2 }] {
                let mut level = 1;
                for k in 0..10 {
                    let l = if k == 0 { 0 } else { (*x as u16 | 0x100) >> (k - 1) & 1 };
                    if l != level {
                        e.push(t.round() as i64);
                        level = l;
                    }
                    t += bit;
                }
            }
            t += 50_000.0;
        }
        found(vec![line("LIN", 1, e)], t as i64)
    };
    let (a, b, c) = (0x50, 0x11, 0x92); // (10, 11 and 12 with their parity)
    assert_eq!(sent(&[(a, true), (b, true), (c, true)]), Vec::<Value>::new());
    // (the last one's answer may come after the recording)
    assert_eq!(sent(&[(a, true), (b, true), (c, false)]), Vec::<Value>::new());
    let f = sent(&[(a, true), (b, false), (c, true)]);
    assert_eq!(kinds(&f), ["lin_no_answer"], "{f:?}");
    assert_eq!((&f[0]["id"], &f[0]["lines"]), (&json!(0x11), &json!(["LIN"])));
}

#[test]
fn lines_named_the_other_way_about() {
    let written = |scl: &str, sda: &str| {
        let mut b = Bus::new();
        (0..4).for_each(|k| b.write(0x40, &[0x12, k, 0x5a], 0));
        found(vec![line(scl, 1, b.scl), line(sda, 1, b.sda)], b.t)
    };
    assert_eq!(written("I2C1_SCL", "I2C1_SDA"), Vec::<Value>::new());
    assert_eq!(written("D0", "D1"), Vec::<Value>::new());
    let f = written("SDA", "SCL");
    assert_eq!(kinds(&f), ["names_crossed"], "{f:?}");
    let roles = json!([{"line": "SDA", "role": "scl"}, {"line": "SCL", "role": "sda"}]);
    assert_eq!((&f[0]["roles"], &f[0]["level"]), (&roles, &json!("note")));
}

#[test]
fn where_addresses_of_ten_bits_begin() {
    let told = |low: &[u8]| {
        let mut b = Bus::new();
        low.iter().for_each(|x| b.write(0x7A, &[*x, 0x10, 0x20], 0));
        b.found()
    };
    let f = told(&[0xA5; 4]);
    assert_eq!(kinds(&f), ["ten_bit_address"], "{f:?}");
    assert_eq!((&f[0]["addr"], &f[0]["read_as"]), (&json!(0x2A5), &json!(0x7A)));
    // (a part of seven bits there is told of many registers)
    assert_eq!(told(&[1, 2, 3, 4]), Vec::<Value>::new());
}

#[test]
fn a_receiver_that_lost_its_transmitter() {
    // SBUS: 100000 baud, 8E2, upside down, a frame each 7 ms
    let sent = |flags: &[u8]| {
        let (mut e, mut level) = (vec![], 0u8);
        for (k, &f) in flags.iter().enumerate() {
            let mut t = 20_000 + 70_000 * k as i64;
            let sticks = (0..22u8).map(|x| x.wrapping_mul(37).wrapping_add(k as u8));
            for x in [0x0F].into_iter().chain(sticks).chain([f, 0]) {
                let bits = (x as u16) << 1 | ((x.count_ones() & 1) as u16) << 9 | 0b11 << 10;
                for b in 0..12 {
                    let l = (bits >> b & 1) as u8 ^ 1;
                    if l != level {
                        e.push(t);
                        level = l;
                    }
                    t += 100;
                }
            }
        }
        found(vec![line("RX", 0, e)], 20_000 + 70_000 * flags.len() as i64)
    };
    // (it rests low by its rules: nothing to see)
    assert_eq!(sent(&[0; 8]), Vec::<Value>::new());
    let f = sent(&[0, 0, 4, 0, 4, 4, 12, 12, 12, 0]);
    let said: Vec<_> = f
        .iter()
        .map(|x| (x["kind"].as_str().unwrap(), x["frames"].clone()))
        .collect();
    assert_eq!(
        said,
        [("rc_lost", json!(1)), ("rc_lost", json!(2)), ("rc_failsafe", json!(3))]
    );
    assert_eq!(
        (&f[2]["level"], &f[2]["s"]),
        (&json!("error"), &json!(20_000 + 6 * 70_000))
    );
}

#[test]
fn a_thermometer_asked_too_early_and_one_that_is_gone() {
    // a tick a microsecond: a reset, a presence pulse or none, bytes with the lowest bit first
    let (mut e, mut t) = (vec![], 1000i64);
    let mut ask = |there: bool, bytes: &[u8]| {
        let s = t;
        e.extend([t, t + 500]);
        if there {
            e.extend([t + 530, t + 650]);
        }
        t += 1000;
        for b in bytes {
            for k in 0..8 {
                e.extend([t, t + if b >> k & 1 == 1 { 6 } else { 60 }]);
                t += 70;
            }
        }
        t += 2000;
        s
    };
    let pad = |crc: u8| [0xCC, 0xBE, 0x50, 0x05, 0x4B, 0x46, 0x7F, 0xFF, 0x0C, 0x10, crc];
    ask(true, &[0xCC, 0x44]);
    let early = ask(true, &pad(0x1C));
    let wrong = ask(true, &pad(0x1D));
    let gone = ask(false, &[0xCC, 0x44]);
    let lines = [line("DQ", 1, e)];
    let (_, _, f) = analyze_found(&lines, &Default::default(), 1e6, t, &json!({}), &Shape::of("final")).unwrap();
    let said: Vec<_> = f
        .iter()
        .map(|x| (x["kind"].as_str().unwrap(), x["s"].as_i64().unwrap()))
        .collect();
    assert_eq!(
        said,
        [("power_on_value", early), ("bad_checksum", wrong), ("no_device", gone)]
    );
}

#[test]
fn a_bus_with_nobody_on_it() {
    // MDIO reads of registers 2 and 3 of each address, the data the pull-up's ones or, at address 1, a PHY's
    let read = |phy: bool| {
        let (mut mdc, mut mdio, mut t, mut level) = (vec![], vec![], 1000i64, 1u32);
        for (addr, reg) in (0..4u32).flat_map(|a| [(a, 2u32), (a, 3)]) {
            let answer = if phy && addr == 1 { 0x2_0007 } else { 0x3_FFFF };
            let sent: u64 = 0xFFFF_FFFF << 32 | u64::from(0b0110 << 28 | addr << 23 | reg << 18 | answer);
            for k in (0..64).rev() {
                let b = (sent >> k & 1) as u32;
                if b != level {
                    mdio.push(t);
                    level = b;
                }
                mdc.extend([t + 10, t + 20]);
                t += 20;
            }
            if level == 0 {
                mdio.push(t + 5);
                level = 1;
            }
            t += 1000;
        }
        found(vec![line("MDC", 0, mdc), line("MDIO", 1, mdio)], t)
    };
    assert_eq!(kinds(&read(true)), Vec::<&str>::new());
    let f = read(false);
    assert_eq!(kinds(&f), ["nobody_answers"], "{f:?}");
}

#[test]
fn a_writing_past_the_end_of_a_memorys_page() {
    // 22 bytes from 0x0018 of a memory of 32 bytes a page: the last 14 go to 0x0000, and the next page is as it was
    let said = b"ssid=home;pass=secret;";
    let of = |back: &[u8]| {
        let mut b = Bus::new();
        b.write(0x50, &[&[0, 0x18], &said[..]].concat(), 0);
        b.t += 5_000_000;
        b.write(0x50, &[0, 0x18], 0);
        b.read(0x50, back, 0);
        found(vec![line("SCL", 1, b.scl), line("SDA", 1, b.sda)], b.t)
    };
    assert_eq!(of(said), Vec::<Value>::new());
    let f = of(&[&said[..8], &[0xFF; 14]].concat());
    assert_eq!(kinds(&f), ["page_wrap"], "{f:?}");
    let more = ["addr", "page", "bytes", "at"].map(|k| f[0][k].clone());
    assert_eq!(more, [json!(0x50), json!(32), json!(14), json!("0x0000")]);
}

#[test]
fn a_memory_that_does_not_keep_what_is_written() {
    // its WP pin is high: every byte is answered, and what is read is what was there before
    let mut b = Bus::new();
    b.write(0x50, &[&[0, 0x10], &b"interval=60"[..]].concat(), 0);
    b.t += 5_000_000;
    b.write(0x50, &[0, 0x10], 0);
    b.read(0x50, b"interval=10", 0);
    // (all but one byte as before: nothing to be sure of)
    assert_eq!(b.found(), Vec::<Value>::new());
    let mut b = Bus::new();
    b.write(0x50, &[&[0, 0x10], &b"interval=60"[..]].concat(), 0);
    b.t += 5_000_000;
    b.write(0x50, &[0, 0x10], 0);
    b.read(0x50, &[0xFF; 11], 0);
    let f = b.found();
    assert_eq!(kinds(&f), ["not_kept"], "{f:?}");
    assert_eq!(f[0]["at"], json!("0x0010"));
}

#[test]
fn a_converter_read_too_early() {
    // an ADS1115 at 128 a second told to measure AIN0, then AIN1: read after 1 ms, then after 9
    let of = |first: i64, second: i64| {
        let mut b = Bus::new();
        for (conf, wait, got) in [(0xC3, first, [0x41, 0x23]), (0xD3, second, [0x1A, 0x47])] {
            b.write(0x48, &[1, conf, 0x83], 0);
            b.t += wait;
            b.write(0x48, &[0], 0);
            b.read(0x48, &got, 0);
        }
        b.found()
    };
    assert_eq!(of(90_000, 90_000), Vec::<Value>::new());
    let f = of(90_000, 10_000);
    assert_eq!(kinds(&f), ["too_early"], "{f:?}");
    assert_eq!(
        (&f[0]["level"], &f[0]["takes_s"]),
        (&json!("error"), &json!(1.0 / 128.0))
    );
    assert_eq!(kinds(&of(10_000, 90_000)), ["too_early"]);
}

#[test]
fn a_memory_that_is_writing_does_not_answer() {
    let mut b = Bus::new();
    b.write(0x50, &[0x10, 0x55], 0);
    b.nobody(0x50);
    b.nobody(0x50);
    b.t += 5_000_000;
    b.write(0x50, &[0x10], 0);
    b.read(0x50, &[0x55], 0);
    let f = b.found();
    assert_eq!(kinds(&f), ["address_busy"; 2], "{f:?}");
    assert!(f.iter().all(|f| f["writing"] == json!(true)), "{f:?}");
}

#[test]
fn a_clock_that_had_stopped() {
    // a DS3231 asked for its status and the time before it is set (told once), and after
    let mut b = Bus::new();
    let (first, now) = ([5, 0, 0, 1, 1, 1, 0], [5, 0x31, 0x15, 1, 0x28, 0x12, 0x26]);
    for (status, time) in [(0x88, first), (0x88, first), (0x08, now)] {
        b.write(0x68, &[0x0F], 0);
        b.read(0x68, &[status], 0);
        b.write(0x68, &[0], 0);
        b.read(0x68, &time, 0);
    }
    let f = b.found();
    assert_eq!(kinds(&f), ["time_lost"], "{f:?}");
    assert_eq!((&f[0]["addr"], &f[0]["level"]), (&json!(0x68), &json!("warn")));
}

#[test]
fn a_sensor_nobody_woke() {
    // an MPU-6050 read twice before its SLEEP bit is cleared (told once), and after
    let mut b = Bus::new();
    b.write(0x68, &[0x75], 0);
    b.read(0x68, &[0x68], 0);
    for (wake, value) in [(false, 0), (false, 0), (true, 7)] {
        if wake {
            b.write(0x68, &[0x6B, 0], 0);
        }
        b.write(0x68, &[0x3B], 0);
        b.read(0x68, &[value; 14], 0);
    }
    let f = b.found();
    assert_eq!(kinds(&f), ["asleep"], "{f:?}");
    assert_eq!(f[0]["device"], json!("MPU-6050"));
}

#[test]
fn a_barometer_that_never_measured() {
    // a BME280 read twice before it is told to measure (told once), and after: without its humidity, then with it
    let mut b = Bus::new();
    b.write(0x76, &[0xD0], 0);
    b.read(0x76, &[0x60], 0);
    let none = [0x80, 0, 0, 0x80, 0, 0, 0x80, 0];
    let (dry, all) = (
        [0x65, 0x5A, 0xC0, 0x7E, 0xED, 0, 0x80, 0],
        [0x65, 0x5A, 0xC0, 0x7E, 0xED, 0, 0x6A, 0x21],
    );
    for (set, value) in [(None, none), (None, none), (Some(0xF4), dry), (Some(0xF2), all)] {
        if let Some(register) = set {
            b.write(0x76, &[register, 0x27], 0);
        }
        b.write(0x76, &[0xF7], 0);
        b.read(0x76, &value, 0);
    }
    let f = b.found();
    assert_eq!(kinds(&f), ["not_measured"; 2], "{f:?}");
    let of = |k: usize| (f[k]["what"].as_str().unwrap(), f[k]["level"].as_str().unwrap());
    assert_eq!((of(0), of(1)), (("all", "warn"), ("humidity", "note")));
}

#[test]
fn a_current_monitor_without_its_calibration() {
    // an INA219: the current read while 10 mV are across its shunt
    let of = |calibration: Option<u16>, currents: &[u16]| {
        let mut b = Bus::new();
        b.write(0x40, &[0, 0x39, 0x9F], 0);
        if let Some(c) = calibration {
            b.write(0x40, &[&[5], &c.to_be_bytes()[..]].concat(), 0);
        }
        for i in currents {
            for (register, value) in [(1u8, 1000u16), (2, 0x1F42), (4, *i)] {
                b.write(0x40, &[register], 0);
                b.read(0x40, &value.to_be_bytes(), 0);
            }
        }
        b.found()
    };
    assert_eq!(of(Some(4096), &[1000, 1001]), Vec::<Value>::new());
    // (one 0 alone: the load was off just then)
    assert_eq!(of(Some(4096), &[1000, 0, 1000]), Vec::<Value>::new());
    assert_eq!(kinds(&of(None, &[0, 0])), ["not_calibrated"]);
    assert_eq!(kinds(&of(Some(4096), &[1000, 0, 0])), ["not_calibrated"]);
}

#[test]
fn displays_and_drivers_never_turned_on() {
    // an OLED set up and drawn on, turned on or not, then 0.3 s of nothing
    let oled = |last: &[u8], rest: i64| {
        let mut b = Bus::new();
        for c in [
            &[0xAEu8][..],
            &[0xA8, 0x3F],
            &[0xD3, 0],
            &[0x8D, 0x14],
            &[0x20, 0],
            &[0xDA, 0x12],
        ] {
            b.write(0x3C, &[&[0], c].concat(), 0);
        }
        b.write(0x3C, &[&[0], last].concat(), 0);
        for _ in 0..4 {
            b.write(0x3C, &[&[0x40u8][..], &[0x5A; 16]].concat(), 0);
        }
        b.t += rest;
        b.found()
    };
    assert_eq!(oled(&[0xAF], 3_000_000), Vec::<Value>::new());
    assert_eq!(oled(&[0xA6], 100_000), Vec::<Value>::new());
    let f = oled(&[0xA6], 3_000_000);
    assert_eq!(kinds(&f), ["still_off"], "{f:?}");
    let f = oled(&[0x8D, 0x10, 0xAF], 0);
    assert_eq!((kinds(&f), &f[0]["why"]), (vec!["still_off"], &json!("pump")));

    // a colour display with a D/C line, reset by its command: woken and turned on, or only one of the two
    let colours = |told: &[u8]| {
        let (mut sent, mut dc) = (vec![], vec![]);
        for (c, with) in [
            (0x01u8, &[][..]),
            (0x3A, &[0x55]),
            (0x36, &[0]),
            (0x2A, &[0, 0, 0, 7]),
            (0x2B, &[0, 0, 0, 7]),
        ]
        .into_iter()
        .chain(told.iter().map(|c| (*c, &[][..])))
        .chain([(0x2C, &[0xF8, 0, 7, 0xE0, 0, 0x1F, 0xFF, 0xFF][..])])
        {
            sent.push(vec![c]);
            dc.push(false);
            if !with.is_empty() {
                sent.push(with.to_vec());
                dc.push(true);
            }
        }
        let idle = [0xFFu8; 8];
        let ts: Vec<(&[u8], &[u8])> = sent.iter().map(|b| (&b[..], &idle[..b.len()])).collect();
        let (mut all, n) = spi_lines(&ts);
        let select = all.iter().find(|l| l.name == "CS").unwrap().edges.clone();
        let (mut e, mut was) = (vec![], 0u8);
        for (k, data) in dc.iter().enumerate() {
            if *data as u8 != was {
                was ^= 1;
                e.push(select[2 * k] - 20);
            }
        }
        all.push(line("DC", 0, e));
        all.retain(|l| l.name != "MISO");
        found(all, n + 3_000_000)
    };
    assert_eq!(colours(&[0x11, 0x29]), Vec::<Value>::new());
    assert_eq!(kinds(&colours(&[0x11])), ["still_off"]);
    assert_eq!(kinds(&colours(&[0x29])), ["still_off"]);

    // sixteen servos' driver: its clock set while it sleeps, then its outputs, woken or not
    let servos = |mode: u8| {
        let mut b = Bus::new();
        b.write(0x40, &[0, 0x10], 0);
        b.write(0x40, &[0xFE, 0x79], 0);
        b.write(0x40, &[0, mode], 0);
        for k in 0..6u8 {
            b.write(0x40, &[6 + 4 * k, 0, 0, 0x33, 1], 0);
        }
        b.t += 3_000_000;
        b.found()
    };
    assert_eq!(servos(0x20), Vec::<Value>::new());
    assert_eq!(kinds(&servos(0x10)), ["still_off"]);

    // eight digits: set up, shut down as at power-on, or turned on
    let digits = |power: &[u8]| {
        let mut sent = vec![[0x0F, 0], [0x0B, 7], [0x09, 0], [0x0A, 8]];
        sent.extend(power.iter().map(|p| [0x0C, *p]));
        sent.extend((1..=8).map(|d| [d, 0x3C ^ d]));
        let ts: Vec<(&[u8], &[u8])> = sent.iter().map(|b| (&b[..], &[0xFFu8, 0xFF][..])).collect();
        let (all, n) = spi_lines(&ts);
        found(all, n + 3_000_000)
    };
    assert_eq!(digits(&[1]), Vec::<Value>::new());
    assert_eq!(kinds(&digits(&[])), ["still_off"]);
    assert_eq!(kinds(&digits(&[1, 0])), ["still_off"]);
}

#[test]
fn a_humidity_sensor_asked_again_too_soon() {
    let of = |every: f64| {
        let (mut t, mut e) = (10_000i64, vec![]);
        for _ in 0..3 {
            let from = t;
            let mut put = |us: i64| {
                e.push(t);
                t += us * 10;
            };
            [1100, 30, 80, 80].into_iter().for_each(&mut put);
            for byte in [0x02u8, 0x4B, 0x00, 0xF1, 0x3E] {
                for k in (0..8).rev() {
                    put(50);
                    put(if byte >> k & 1 == 1 { 70 } else { 26 });
                }
            }
            put(50);
            e.push(t);
            t = from + (every * HZ) as i64;
        }
        found(vec![line("DATA", 1, e)], t)
    };
    assert_eq!(of(2.0), Vec::<Value>::new());
    let f = of(0.5);
    assert_eq!(kinds(&f), ["too_early"], "{f:?}");
    assert_eq!((&f[0]["device"], &f[0]["takes_s"]), (&json!("DHT22"), &json!(2.0)));
}

#[test]
fn a_command_without_its_line_end() {
    // what a terminal sends to a radio module, a second and a half apart; what the module says 20 ms after each
    let bit = HZ / 9600.0;
    let chars = |all: &[(i64, &str)]| {
        let (mut e, mut was) = (vec![], 1u8);
        for (at, text) in all {
            let mut t = *at as f64;
            for c in text.bytes() {
                for v in std::iter::once(0).chain((0..8).map(|k| c >> k & 1)).chain([1]) {
                    if v != was {
                        e.push(t as i64);
                        was = v;
                    }
                    t += bit;
                }
            }
        }
        e
    };
    let of = |end: &str, answer: &str| {
        let at = |k: usize| 100_000 + 15_000_000 * k as i64;
        let sent: Vec<(i64, String)> = ["AT", "AT+VERSION?", "AT+NAME?", "AT+UART?"]
            .iter()
            .enumerate()
            .map(|(k, c)| (at(k), format!("{c}{end}")))
            .collect();
        let sent: Vec<(i64, &str)> = sent.iter().map(|(t, c)| (*t, &c[..])).collect();
        let mut all = vec![line("TX", 1, chars(&sent))];
        if !answer.is_empty() {
            let said: Vec<(i64, &str)> = (0..4).map(|k| (at(k) + 400_000, answer)).collect();
            all.push(line("RX", 1, chars(&said)));
        }
        found_of(all, at(4), 1 + !answer.is_empty() as usize)
    };
    assert_eq!(of("\r\n", "OK\r\n"), Vec::<Value>::new());
    assert_eq!(of("\r\n", ""), Vec::<Value>::new());
    // (a module that goes by the pause)
    assert_eq!(of("", "OK+done\r\n"), Vec::<Value>::new());
    let f = of("", "");
    assert_eq!(
        (kinds(&f), &f[0]["level"]),
        (vec!["no_line_end"; 4], &json!("warn")),
        "{f:?}"
    );
    let f = of("\n", "");
    assert_eq!(
        (kinds(&f), &f[0]["ends"]),
        (vec!["no_line_end"; 4], &json!("LF")),
        "{f:?}"
    );
}

#[test]
fn two_sensors_of_one_address_answer_at_once() {
    // two SHT40 at 0x44: a bit is low where either has it low, and no checksum holds
    let one: [[u8; 6]; 2] = [
        [0x61, 0x23, 0xF5, 0x6D, 0x4A, 0x72],
        [0x61, 0x2B, 0x4C, 0x6D, 0x31, 0x60],
    ];
    let both: [[u8; 6]; 2] = [
        [0x60, 0x00, 0x40, 0x4C, 0x08, 0x60],
        [0x60, 0x08, 0x0C, 0x4C, 0x00, 0x40],
    ];
    let said = |answers: &[[u8; 6]]| {
        let mut b = Bus::new();
        for a in answers {
            b.write(0x44, &[0xFD], 0);
            b.read(0x44, a, 80_000);
        }
        found(vec![line("SCL", 1, b.scl), line("SDA", 1, b.sda)], b.t)
    };
    assert_eq!(said(&one), Vec::<Value>::new());
    let f = said(&both);
    assert_eq!(kinds(&f), ["never_right"], "{f:?}");
    assert_eq!(
        (&f[0]["device"], &f[0]["addr"], &f[0]["answers"]),
        (&json!("SHT4x"), &json!(0x44), &json!(2))
    );
    // (one that holds: the other was disturbed on its way)
    let f = said(&[one[0], both[0], one[1]]);
    assert_eq!(kinds(&f), ["bad_checksum"], "{f:?}");
}
