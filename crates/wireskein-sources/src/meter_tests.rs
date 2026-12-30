//! The driver against scripted meters: what they say and how they are asked is what their definitions' sources give.

use super::*;
use std::sync::{Arc, Mutex};

fn known(name: &str) -> Definition {
    definition(name).unwrap()
}

fn reader(name: &str) -> Reader {
    Reader::new(known(name)).unwrap()
}

fn value(line: &str, v: f64) -> Said {
    Said::Value(line.into(), v)
}

/// `n` values at `hz` of the lines `ids`.
fn asked(ids: &[&str], hz: u64, n: u64) -> Request {
    let mut r = Request::new(vec![], hz, n);
    r.analog = ids.iter().map(|l| (l.to_string(), l.to_string(), None)).collect();
    r
}

fn values(got: &Acquired, line: &str) -> Vec<f32> {
    let of = |c: &Chan| match c {
        Chan::Analog(a) if a.name == line => Some(
            a.data
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| f32::from_le_bytes(*b))
                .collect(),
        ),
        _ => None,
    };
    got.channels.iter().find_map(of).unwrap_or_default()
}

#[test]
fn every_definition_is_read() {
    for (name, _) in KNOWN {
        let d = known(name);
        assert!(!d.title.is_empty() && !d.lines.is_empty(), "{name}");
    }
}

#[test]
fn a_load_that_sends_by_itself() {
    let mut r = reader("xy-fz25");
    // (cut anywhere, and the answer to a command between two readings)
    assert_eq!(r.take(b"sucess\r11.90V,0.1").unwrap(), vec![]);
    let got = r.take(b"1A,0.004Ah,00:02\rOCP\r").unwrap();
    assert_eq!(
        got,
        [
            value("Voltage", 11.90),
            value("Current", 0.11),
            value("Charge", 0.004),
            Said::Note("OCP".into())
        ]
    );
    assert_eq!(r.odd.0, 6);
}

#[test]
fn a_bench_meter_asked_for_its_mode_and_its_value() {
    let mut r = reader("owon-xdm");
    assert_eq!(
        r.take(b"\"VOLT\"\r\n-2.758856E-05\r\n").unwrap(),
        [value("Voltage", -2.758856e-5)]
    );
    assert_eq!(r.take(b"\"RES\"\n1.0E+9999\n").unwrap().len(), 1);
    // a mode it has no line for: nothing, and nothing odd either
    assert_eq!(r.take(b"\"XYZ\"\n1.5\n").unwrap(), vec![]);
    assert_eq!(r.odd.0, 0);
}

#[test]
fn fourteen_characters_with_a_unit() {
    let mut r = reader("metex-14");
    assert_eq!(r.take(b"DC -0.0123   mV\r").unwrap(), vec![]); // (one too long)
    let got = r.take(b"DC  01.23  mV\rOH   O.L MOhm\rOH  1.234kOhm\r").unwrap();
    let Said::Value(l, v) = &got[0] else { panic!() };
    assert_eq!(l, "Voltage");
    assert!((v - 1.23e-3).abs() < 1e-12);
    assert!(matches!(&got[1], Said::Value(l, v) if l == "Resistance" && v.is_nan()));
    assert_eq!(got[2], value("Resistance", 1234.0));
}

#[test]
fn seven_bits_and_their_parity() {
    for f in [Frame::O7, Frame::E7, Frame::N7, Frame::N8] {
        for b in 0..128u8 {
            assert_eq!(f.taken(f.out(b)), Some(b), "{f:?} {b}");
        }
    }
    assert_eq!(Frame::O7.out(b'0'), 0xB0);
    assert_eq!(Frame::E7.out(b'0'), 0x30);
    assert_eq!(Frame::O7.taken(0x30), None);
}

#[test]
fn numbers_and_units_as_they_are_written() {
    assert_eq!(number(" -0.012 "), Some(-0.012));
    assert_eq!(number("- 1.5"), Some(-1.5));
    for over in ["OL", " .OL ", "0L.", "-OL", "----", "9.9E37"] {
        assert!(number(over).is_some_and(f64::is_nan), "{over}");
    }
    for no in ["sucess", "nan", "inf", "12V"] {
        assert_eq!(number(no), None, "{no}");
    }
    assert_eq!(unit("mV"), Some((1e-3, "V")));
    assert_eq!(unit("MΩ"), Some((1e6, "Ohm")));
    assert_eq!(unit("µF"), Some((1e-6, "F")));
    assert_eq!(unit("C"), Some((1.0, "°C")));
    assert_eq!(unit("x"), None);
}

#[test]
fn registers_of_a_supply() {
    let d = known("rd6006");
    let m = d.modbus.as_ref().unwrap();
    // (the example of the protocol's own text: unit 1, two registers from 0)
    assert_eq!(crc16(&[1, 3, 0, 0, 0, 2]), [0xC4, 0x0B]);
    let mut answer = vec![1, 3, 10];
    for w in [1250u16, 1500, 0, 1875, 2400] {
        answer.extend(w.to_be_bytes());
    }
    answer.extend(crc16(&answer));
    let mut r = Reader::new(d.clone()).unwrap();
    // (a byte of something else before it, and the end of it later)
    assert_eq!(r.take(&[0xFF]).unwrap(), vec![]);
    assert_eq!(r.take(&answer[..9]).unwrap(), vec![]);
    let got = r.take(&answer[9..]).unwrap();
    let want = [("Voltage", 12.5), ("Current", 1.5), ("Power", 18.75), ("Input", 24.0)];
    assert_eq!(got.len(), 4);
    for (g, (l, v)) in got.iter().zip(want) {
        assert!(
            matches!(g, Said::Value(n, x) if n == l && (x - v).abs() < 1e-9),
            "{g:?}"
        );
    }
    let mut no = vec![1, 0x83, 2];
    no.extend(crc16(&no));
    let e = r.take(&no).unwrap_err().to_string();
    assert!(e.contains("no such register"), "{e}");
    // two registers as one, below 0
    let two = Register {
        line: "x".into(),
        at: 10,
        scale: 0.1,
        signed: true,
        pair: Some(Pair::Low),
    };
    assert!((m.value(&two, &[0xFFF6, 0xFFFF]) + 1.0).abs() < 1e-9);
}

#[test]
fn a_definition_with_a_mistake_says_which() {
    let ok = KNOWN[0].1;
    for (from, to, why) in [
        ("{Charge}Ah", "{Charg}Ah", "Charg: not one of its lines"),
        ("\"Ah\"", "\"Amph\"", "no unit Amph"),
        ("wireskein-meter/1", "wireskein-meter/2", "this version reads"),
        ("{Voltage}V,", "{Voltage}", "two fields with nothing between them"),
        ("every_ms = 1000", "every = 1", "unknown field"),
    ] {
        assert!(ok.contains(from));
        let e = Definition::parse(&ok.replace(from, to), "mine.toml")
            .unwrap_err()
            .to_string();
        assert!(e.contains(why) && e.contains("mine.toml"), "{e}");
    }
}

#[test]
fn the_address_names_the_meter_and_its_port() {
    let (name, d, port) = at("metex-14@tcp:127.0.0.1:9?baud=600").unwrap();
    assert_eq!(
        (name.as_str(), d.link.baud, port.as_str()),
        ("metex-14", 600, "tcp:127.0.0.1:9")
    );
    assert_eq!(at("rd6006@COM5?unit=7").unwrap().1.modbus.unwrap().unit, 7);
    for (a, why) in [
        ("", "xy-fz25"),
        ("nothing@COM5", "no definition"),
        ("xy-fz25", "at which port"),
        ("xy-fz25@COM5?unit=1", "?unit=1"),
        ("xy-fz25@COM5?baud=0", "?baud=0"),
    ] {
        let e = at(a).unwrap_err().to_string();
        assert!(e.contains(why), "{a}: {e}");
    }
    let s = settled("meter:xy-fz25@COM5").unwrap().unwrap();
    assert_eq!((s.analog.join(","), s.rate_hz), ("Voltage,Current,Charge".into(), RATE));
    assert_eq!(settled("demo:buses").unwrap(), None);
}

/// A supply answering its registers, for as long as `until` says.
fn supply(mut volts: impl FnMut(usize) -> Option<u16> + Send + 'static) -> (Meter, Arc<Mutex<usize>>) {
    let asked = Arc::new(Mutex::new(0));
    let count = asked.clone();
    let answer = move |b: &[u8]| {
        assert_eq!(b[..6], [1, 3, 0, 10, 0, 5]);
        assert_eq!(crc16(&b[..6]), b[6..]);
        let k = std::mem::replace(&mut *count.lock().unwrap(), 0) + 1;
        *count.lock().unwrap() = k;
        let Some(v) = volts(k) else { return vec![] };
        let mut a = vec![1, 3, 10];
        for w in [v, 1500, 0, 1875, 2400] {
            a.extend(w.to_be_bytes());
        }
        a.extend(crc16(&a));
        a.chunks(4).map(<[u8]>::to_vec).collect()
    };
    let mut d = known("rd6006");
    d.every_ms = 40;
    let link = Transport::scripted(answer, false);
    (Meter::over(link, "rd6006".into(), d, "test".into()).unwrap(), asked)
}

#[test]
fn a_reading_is_held_until_the_next() {
    let (mut m, asked_) = supply(|k| Some(if k < 6 { 1250 } else { 500 }));
    let got = m
        .capture(&asked(&["Voltage", "Current"], 100, 50), &Ctl::default())
        .unwrap();
    let v = values(&got, "Voltage");
    assert_eq!((v.len(), got.samples, got.lost.len()), (50, Some(50), 0));
    // (none before the first came, then each up to the next)
    let first = v.iter().position(|x| !x.is_nan()).unwrap();
    assert!(first < 20, "{v:?}");
    assert!((v[first] - 12.5).abs() < 1e-6 && (v[49] - 5.0).abs() < 1e-6, "{v:?}");
    let turn = v.iter().position(|x| *x == 5.0).unwrap();
    assert!(
        v[first..turn].iter().all(|x| *x == 12.5) && v[turn..].iter().all(|x| *x == 5.0),
        "{v:?}"
    );
    assert!(*asked_.lock().unwrap() >= 6);
    assert!(got.meta.contains_key(wireskein_capture::when::START));
    let Chan::Analog(a) = &got.channels[1] else { panic!() };
    assert_eq!((a.unit, a.float), ("A", true));
}

#[test]
fn a_reading_that_does_not_come_leaves_a_gap() {
    let (mut m, _) = supply(|k| (!(3..=9).contains(&k)).then_some(1000));
    let got = m.capture(&asked(&["Voltage"], 100, 60), &Ctl::default()).unwrap();
    let v = values(&got, "Voltage");
    let first = v.iter().position(|x| !x.is_nan()).unwrap();
    let gap = first + v[first..].iter().position(|x| x.is_nan()).unwrap();
    assert!(v[gap..].contains(&10.0), "{v:?}");
}

#[test]
fn what_it_did_not_measure_is_no_line() {
    let answer = |b: &[u8]| match b {
        b"FUNC1?\n" => vec![b"\"CURR\"\n".to_vec()],
        b"MEAS1?\n" => vec![b"1.5E-3\n".to_vec()],
        _ => panic!("{b:?}"),
    };
    let mut d = known("owon-xdm");
    d.every_ms = 20;
    let link = Transport::scripted(answer, false);
    let mut m = Meter::over(link, "owon-xdm".into(), d, "test".into()).unwrap();
    let got = m
        .capture(&asked(&["Voltage", "Current", "Resistance"], 100, 20), &Ctl::default())
        .unwrap();
    assert_eq!(got.channels.iter().map(Chan::name).collect::<Vec<_>>(), ["Current"]);
}

#[test]
fn nothing_read_says_why() {
    let of = |bytes: &'static [u8]| {
        let sent = move |_: &[u8]| vec![bytes.to_vec()];
        let mut d = known("xy-fz25");
        d.every_ms = 20;
        Meter::over(Transport::scripted(sent, false), "xy-fz25".into(), d, "test".into()).unwrap()
    };
    let why = |bytes| {
        let mut r = of(bytes).capture(&asked(&["Voltage"], 100, 1000), &Ctl::default());
        r.as_mut().err().map(|e| e.to_string()).unwrap()
    };
    std::thread::scope(|s| {
        let a = s.spawn(|| why(b""));
        let b = s.spawn(|| why(b"\xf0\x91\x22\x04"));
        let c = s.spawn(|| why(b"V=12.0 I=0.1\r"));
        let (a, b, c) = (a.join().unwrap(), b.join().unwrap(), c.join().unwrap());
        assert!(a.contains("nothing came"), "{a}");
        assert!(b.contains("another speed than 9600"), "{b}");
        assert!(c.contains("V=12.0 I=0.1"), "{c}");
    });
}
