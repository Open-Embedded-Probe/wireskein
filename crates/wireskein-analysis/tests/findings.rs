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
    let Split::Pieces(claims, split, found) = got.unwrap() else {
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
    let Split::Pieces(_, split, found) = got.unwrap() else {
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
    found(all, t + 400)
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
