//! The driver against stand-ins for a RIGOL and a Siglent, which answer the commands of their programming manuals
//! over TCP: a square wave of 1 kHz on channel 1 and on D0, 2.5 V steady on channel 2, D9 high.

use super::*;
use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, TcpListener};
use std::sync::{Arc, Mutex};

#[path = "scope/lecroy_tests.rs"]
mod croy;
#[path = "scope/gwinstek_tests.rs"]
mod gw;
#[path = "scope/hantek_tests.rs"]
mod hantek;
#[path = "scope/more_tests.rs"]
mod more;
#[path = "scope/usb_tests.rs"]
pub(super) mod usb;

#[derive(Default)]
struct Stand {
    siglent: bool,
    /// 12 bits: its samples in words
    fine: bool,
    /// it has no logic lines, and does not answer what asks for them
    plain: bool,
    /// its trigger never comes
    never: bool,
    /// the block ends early: this many samples are all there is
    holds: Option<u64>,
    /// polls it still says it runs for, once started
    runs: Mutex<u32>,
    running: Mutex<bool>,
    said: Mutex<Vec<String>>,
}

const RATE: f64 = 1e6;
const POINTS: u64 = 600_000;
/// volts of channel 1: high in the first half of each millisecond
fn high(k: u64) -> bool {
    k % 1000 < 500
}

impl Stand {
    fn has(&self, what: &str) -> bool {
        self.said.lock().unwrap().iter().any(|s| s == what)
    }
    fn last(&self, what: &str) -> Option<String> {
        let all = self.said.lock().unwrap();
        all.iter()
            .rev()
            .find_map(|s| s.strip_prefix(what).map(|x| x.trim().to_string()))
    }
    fn number(&self, what: &str) -> u64 {
        self.last(what).and_then(|x| x.parse().ok()).unwrap_or(0)
    }

    fn block(&self) -> Vec<u8> {
        let source = self.last(":WAVeform:SOURce").unwrap();
        let there = self.holds.unwrap_or(POINTS);
        let head = |n: u64| format!("#9{n:09}").into_bytes();
        if !self.siglent {
            let (from, to) = (self.number(":WAVeform:STARt") - 1, self.number(":WAVeform:STOP"));
            assert!(to - from <= rigol::PIECE && to <= POINTS);
            let of = |k: u64| match source.as_str() {
                // (0.04 V a step, 0 V at 100 + 28)
                "CHANnel1" => 128 + if high(k) { 75 } else { 0 },
                "CHANnel2" => 128 + 62,
                "D0" => high(k) as u8 | 0x80,
                "D9" => 0x02,
                other => panic!("{other}"),
            };
            let b: Vec<u8> = (from..to.min(there).max(from)).map(of).collect();
            return [head(b.len() as u64), b, b"\n".to_vec()].concat();
        }
        let from = self.number(":WAVeform:STARt");
        let to = (from + self.number(":WAVeform:POINt")).min(there).max(from);
        // (8 V a division, 30 codes in each, the offset of 1 V taken off)
        let code = |v: f64| ((v + 1.0) / 8.0 * 30.0).round();
        let volts = |k: u64| {
            if source == "C1" && !high(k) {
                0.0
            } else if source == "C1" {
                3.0
            } else {
                2.5
            }
        };
        let b: Vec<u8> = match source.as_str() {
            "D0" | "D9" => (from / 8..to.div_ceil(8))
                .map(|j| (0..8).fold(0, |b, k| b | ((source == "D9" || high(j * 8 + k)) as u8) << k))
                .collect(),
            _ if self.last(":WAVeform:WIDTh").unwrap() == "WORD" => {
                (from..to).flat_map(|k| (code(volts(k)) as i16).to_le_bytes()).collect()
            }
            _ => (from..to).map(|k| code(volts(k)) as i8 as u8).collect(),
        };
        // (its header counts points)
        [head(to - from), b, b"\n\n".to_vec()].concat()
    }

    fn described(&self) -> Vec<u8> {
        let mut d = vec![0u8; 346];
        d[..8].copy_from_slice(b"WAVEDESC");
        for (k, v) in [(156, 0.8f32), (160, 0.1), (164, 30.0), (176, 1e-6), (328, 10.0)] {
            d[k..k + 4].copy_from_slice(&v.to_le_bytes());
        }
        d[172..174].copy_from_slice(&if self.fine { 12i16 } else { 8 }.to_le_bytes());
        // (its trigger a quarter of the screen after the start: 0.6 s across)
        d[180..188].copy_from_slice(&0.15f64.to_le_bytes());
        [b"#9000000346".to_vec(), d, b"\n".to_vec()].concat()
    }

    fn status(&self) -> &'static str {
        let mut on = self.running.lock().unwrap();
        let mut left = self.runs.lock().unwrap();
        if *on && !self.never {
            if *left == 0 {
                *on = false;
            } else {
                *left -= 1;
            }
        }
        match (*on, self.siglent) {
            (false, true) => "Stop",
            (false, false) => "STOP",
            (true, true) => "Ready",
            (true, false) => "WAIT",
        }
    }

    /// The answer to a line: none to a command, nor to a query it does not know.
    fn answer(&self, q: &str) -> Option<Vec<u8>> {
        self.said.lock().unwrap().push(q.into());
        let line = |s: &str| Some(format!("{s}\n").into_bytes());
        match (q, self.siglent) {
            ("*IDN?", false) => line("RIGOL TECHNOLOGIES,MSO1072Z,DS1ZD000000001,00.04.05"),
            ("*IDN?", true) => line("Siglent Technologies,SDS2352X Plus,SDS2PC0000001,5.4.1.5.2R3"),
            (":SINGle", false) | (":TRIGger:MODE SINGle", true) => {
                *self.running.lock().unwrap() = true;
                None
            }
            (":STOP", false) | (":TRIGger:STOP", true) => {
                *self.running.lock().unwrap() = false;
                None
            }
            (":TRIGger:STATus?", _) => line(self.status()),
            (":ACQuire:SRATe?", _) => line("1.000000e+06"),
            (":CHANnel1:DISPlay?" | ":CHANnel2:DISPlay?", false) => line("1"),
            (":CHANnel1:SWITch?" | ":CHANnel2:SWITch?", true) => line("ON"),
            (":ACQuire:MDEPth?", false) => line("600000"),
            (":LA:STATe?", false) if !self.plain => line("1"),
            (":WAVeform:PREamble?", false) => line("0,2,600000,1,1.000000e-06,-1.500000e-01,0,4.000000e-02,28,100"),
            (":ACQuire:POINts?" | ":DIGital:POINts?", true) => line("6.00E+05"),
            (":DIGital?", true) if !self.plain => line("ON"),
            (":DIGital:D0?" | ":DIGital:D9?", true) => line("ON"),
            (":DIGital:SRATe?", true) => line("1.00E+06"),
            (":TIMebase:SCALe?", true) => line("6.00E-02"),
            (":WAVeform:MAXPoint?", true) => line("250004"),
            (":WAVeform:PREamble?", true) => Some(self.described()),
            (":WAVeform:DATA?", _) => Some(self.block()),
            (d, true) if d.starts_with(":DIGital:D") => line("OFF"),
            _ => None,
        }
    }
}

/// What answers on a port of its own: its address.
fn serve(answer: impl Fn(&str) -> Option<Vec<u8>> + Send + Sync + 'static) -> String {
    let answer = Arc::new(answer);
    let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let answer = answer.clone();
            std::thread::spawn(move || {
                let mut out = s.try_clone().unwrap();
                for q in BufReader::new(s).lines().map_while(std::result::Result::ok) {
                    if let Some(a) = answer(&q)
                        && out.write_all(&a).is_err()
                    {
                        return;
                    }
                }
            });
        }
    });
    format!("127.0.0.1:{port}")
}

fn stand(st: Stand) -> (Arc<Stand>, String) {
    let st = Arc::new(st);
    let of = st.clone();
    (st, serve(move |q| of.answer(q)))
}

fn siglent_one(fine: bool) -> Stand {
    Stand {
        siglent: true,
        fine,
        ..Stand::default()
    }
}

fn req(logic: &[&str], analog: &[&str], samples: u64) -> Request {
    let own = |s: &&str| (format!("L{s}"), s.to_string());
    let mut r = Request::new(logic.iter().map(own).collect(), RATE as u64, samples);
    r.analog = analog.iter().map(|s| (format!("V{s}"), s.to_string(), None)).collect();
    r
}

fn take(at: &str, r: &Request) -> Result<Acquired> {
    Scope.open(at, &Open::new("test"))?.capture(r, &Ctl::new())
}

/// An analog line's volts, or a logic line's levels.
fn values(c: &Chan) -> Vec<f64> {
    match c {
        Chan::Bits { data, n, .. } => {
            let b = data.bytes().unwrap();
            (0..*n as usize).map(|i| (b[i / 8] >> (i % 8) & 1) as f64).collect()
        }
        Chan::Analog(a) => {
            assert_eq!(a.data.len() as u64, 4 * a.n);
            let scale = a.scale_nv.unwrap() as f64 * 1e-9;
            let raw = a.data.as_chunks::<4>().0.iter().map(|w| u32::from_le_bytes(*w));
            raw.map(|x| (x as i64 - a.zero.unwrap()) as f64 * scale).collect()
        }
        _ => panic!("not of a scope"),
    }
}

/// A stand-in kept up for a while (`WIRESKEIN_SCOPE_STAND=siglent` or a RIGOL), its address said, to try the programs
/// against: `cargo test -p wireskein-sources -- --ignored --nocapture a_scope_to_try`.
#[test]
#[ignore = "a scope to try the programs against, for two minutes"]
fn a_scope_to_try() {
    let siglent = std::env::var("WIRESKEIN_SCOPE_STAND").is_ok_and(|s| s == "siglent");
    let (_, at) = stand(if siglent { siglent_one(true) } else { Stand::default() });
    println!("scope:{at}");
    std::thread::sleep(Duration::from_secs(120));
}

#[test]
fn an_address_is_a_host_a_port_and_what_to_read() {
    let of = |s: &str| parse_address(s).unwrap();
    let at = |host: &str, port, held| Address {
        host: host.into(),
        way: Way::Net,
        port,
        held,
        vicp: port == Some(1861),
    };
    assert_eq!(of("192.168.1.50"), at("192.168.1.50", None, false));
    assert_eq!(of("scope.local:5025?read=held"), at("scope.local", Some(5025), true));
    assert_eq!(of("[fe80::1]:5555"), at("fe80::1", Some(5555), false));
    assert_eq!(of("fe80::1"), at("fe80::1", None, false));
    assert_eq!(of("scope.local:1861"), at("scope.local", Some(1861), false));
    let other = Address {
        vicp: true,
        ..at("h", Some(9000), true)
    };
    assert_eq!(of("h:9000?read=held&by=vicp"), other);
    for (s, way) in [
        ("usb", Way::Usb("".into())),
        ("usb:DS1ZA1?read=held", Way::Usb("DS1ZA1".into())),
        (
            "USB0::0x1AB1::0x04CE::DS1ZA1::INSTR",
            Way::Message("USB0::0x1AB1::0x04CE::DS1ZA1::INSTR".into()),
        ),
        ("/dev/usbtmc0", Way::Message("/dev/usbtmc0".into())),
        ("usb.local", Way::Net),
    ] {
        let a = of(s);
        assert_eq!((a.way, a.held, a.port), (way, s.contains("held"), None), "{s}");
    }
    for bad in ["", "?read=held", "h:0", "h:x", "h?read=all"] {
        assert!(parse_address(bad).is_err(), "{bad}");
    }
}

#[test]
fn numbers_are_read_as_a_scope_writes_them() {
    let all = [
        ("1.00E+09", 1e9),
        ("10M", 1e7),
        ("1.25GSa/s", 1.25e9),
        ("6.00E-02", 0.06),
        ("-5", -5.0),
        ("12k", 12e3),
        ("28Mpts", 28e6),
        ("7.00E+05pts", 7e5),
        ("500us", 500e-6),
        ("20.0ms", 0.02),
        ("5.00E-04S", 5e-4),
    ];
    for (s, v) in all {
        assert_eq!(number(s), Some(v), "{s}");
    }
    assert_eq!((number("AUTO"), number(""), number("OFF")), (None, None, None));
    // a time between samples told in single precision
    assert_eq!(rate_of(2e-10f32 as f64).unwrap(), 5e9);
    assert_eq!(rate_of(8e-10f32 as f64).unwrap(), 1.25e9);
    // (one the rate of is long, and one long itself)
    assert_eq!(rate_of(51.2f32 as f64 * 1e-9).unwrap(), 19_531_250.0);
    assert_eq!(rate_of(3.333333e-10).unwrap(), 3e9);
    assert!(rate_of(0.0).is_err());
    assert_eq!(["DS1054Z", "SDS1202X HD", "DHO5108", "MSO"].map(channels), [4, 2, 8, 4]);
}

#[test]
fn a_scope_tells_what_it_is_set_to() {
    for st in [Stand::default(), siglent_one(false)] {
        let (siglent, (_, at)) = (st.siglent, stand(st));
        let s = settled(&format!("scope:{at}")).unwrap().unwrap();
        assert_eq!(
            (s.analog.join(" "), s.rate_hz, s.samples),
            ("CH1 CH2".into(), 1_000_000, POINTS)
        );
        // (a RIGOL is not asked which of its logic lines are on)
        assert_eq!(s.channels.len(), if siglent { 2 } else { 16 });
        let mut d = Scope.open(&at, &Open::new("test")).unwrap();
        let caps = d.caps().unwrap();
        assert_eq!(
            (caps.rates.clone(), caps.lines.len()),
            (vec![1_000_000], s.channels.len() + 2)
        );
        assert!(caps.check(&req(&["D0"], &["CH1"], 1_000)).is_ok());
        assert!(caps.check(&req(&["D0"], &[], POINTS + 1)).is_err());
        assert!(d.facts()["model"].as_str().unwrap().contains(if siglent {
            "Siglent SDS2352X Plus"
        } else {
            "RIGOL MSO1072Z"
        }));
    }
    assert_eq!(settled("demo:buses").unwrap(), None);
}

#[test]
fn one_acquisition_is_read_whole() {
    for st in [Stand::default(), siglent_one(false), siglent_one(true)] {
        *st.runs.lock().unwrap() = 2;
        let (siglent, fine, (st, at)) = (st.siglent, st.fine, stand(st));
        let a = take(&at, &req(&["D0", "D9"], &["CH1", "CH2"], POINTS)).unwrap();
        assert_eq!((a.tick_hz, a.samples, a.lost.len()), ((1_000_000, 1), Some(POINTS), 0));
        assert_eq!(a.meta["trigger_tick"], 150_000);
        assert_eq!(a.meta["probe_channels"]["LD9"], "D9");
        let v: Vec<Vec<f64>> = a.channels.iter().map(values).collect();
        assert!(v.iter().all(|x| x.len() as u64 == POINTS));
        for k in (0..POINTS).step_by(251) {
            let i = k as usize;
            assert_eq!((v[0][i], v[1][i]), (high(k) as u8 as f64, 1.0), "{k}");
            let want = if high(k) { 3.0 } else { 0.0 };
            assert!(
                (v[2][i] - want).abs() < 0.14 && (v[3][i] - 2.5).abs() < 0.14,
                "{k}: {} {}",
                v[2][i],
                v[3][i]
            );
        }
        assert!(st.has(if siglent { ":TRIGger:MODE SINGle" } else { ":SINGle" }));
        assert_eq!(st.has(":WAVeform:WIDTh WORD"), fine);
    }
}

#[test]
fn what_it_holds_is_read_without_a_new_acquisition() {
    let (st, at) = stand(siglent_one(false));
    *st.running.lock().unwrap() = true;
    *st.runs.lock().unwrap() = 1_000;
    let a = take(&format!("{at}?read=held"), &req(&[], &["CH2"], 1_000)).unwrap();
    assert_eq!((a.samples, a.channels.len()), (Some(1_000), 1));
    assert!(st.has(":TRIGger:STOP") && !st.has(":TRIGger:MODE SINGle"));
    // (the trigger is past the part kept)
    assert!(!a.meta.contains_key("trigger_tick"));
}

#[test]
fn a_scope_without_logic_lines_is_asked_once_and_goes_on() {
    for siglent in [false, true] {
        let (_, at) = stand(Stand {
            siglent,
            plain: true,
            ..Stand::default()
        });
        let s = settled(&format!("scope:{at}")).unwrap().unwrap();
        assert_eq!((s.channels.len(), s.analog.len()), (0, 2));
    }
}

#[test]
fn a_trigger_that_does_not_come_is_a_timeout_and_the_scope_is_stopped() {
    let (st, at) = stand(Stand {
        never: true,
        ..Stand::default()
    });
    let mut r = req(&[], &["CH1"], 1_000);
    r.timeout_s = 0.1;
    let e = take(&at, &r).unwrap_err();
    assert!(matches!(e, Error::Timeout(_)) && e.to_string().contains("0.1 s"), "{e}");
    assert!(st.has(":STOP"));
    // stopped by hand
    let ctl = Ctl::new();
    ctl.stop();
    r.timeout_s = 10.0;
    let e = Scope
        .open(&at, &Open::new("test"))
        .unwrap()
        .capture(&r, &ctl)
        .unwrap_err();
    assert!(e.to_string().contains("before its trigger"), "{e}");
}

#[test]
fn less_than_it_should_hold_is_a_loss() {
    for siglent in [false, true] {
        let (_, at) = stand(Stand {
            siglent,
            holds: Some(300_000),
            ..Stand::default()
        });
        let a = take(&format!("{at}?read=held"), &req(&[], &["CH1"], POINTS)).unwrap();
        assert_eq!((a.samples, a.lost.len()), (Some(300_000), 1));
        assert!(
            a.lost[0].reason.contains("CH1: 300000 of 600000"),
            "{}",
            a.lost[0].reason
        );
    }
}

#[test]
fn what_the_scope_is_not_set_to_is_refused_with_what_to_do() {
    let (_, at) = stand(siglent_one(false));
    let no = |r: &Request| take(&at, r).unwrap_err().to_string();
    let e = no(&req(&["D3"], &[], 100));
    assert!(
        e.contains("D3") && e.contains("D0, D9") && e.contains("turn it on there"),
        "{e}"
    );
    let mut r = req(&[], &["CH1"], 100);
    r.rate_hz = 5_000_000;
    let e = no(&r);
    assert!(e.contains("1000000 Hz") && e.contains("--rate"), "{e}");
    assert!(no(&req(&[], &["CH1"], POINTS + 1)).contains("keeps 600000"));
    let mut r = req(&["D0"], &[], 100);
    r.trigger = Some(("LD0".into(), "rise".into()));
    assert!(no(&r).contains("set on it"));
}

#[test]
fn another_maker_and_no_answer_are_told_apart() {
    let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let at = l.local_addr().unwrap().to_string();
    let of = std::thread::spawn(move || {
        let (mut s, _) = l.accept().unwrap();
        s.write_all(b"ACME,SCOPE 1,0,1.0\n").unwrap();
        s
    });
    let e = find(&at).err().unwrap().to_string();
    assert!(e.contains("ACME") && e.contains("RIGOL"), "{e}");
    drop(of.join());
    let e = find(&at).err().unwrap().to_string();
    assert!(e.contains("LAN control"), "{e}");
}
