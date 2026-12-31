//! Hantek's, against a stand-in that answers as the MPO6000's programming guide says, in each of the ways the guide
//! leaves open: 1 kHz on channel 1 and D0, 2.5 V on channel 3, D9 high, the trigger a quarter into them.

use super::*;

const N: usize = 16_000;
/// Samples a packet, but for the last.
const PIECE: usize = 5000;

#[derive(Clone, Copy)]
struct Mpo {
    /// counts to a division, signed or from 128
    per: f64,
    signed: bool,
    /// what the length in a packet's header leaves out
    beyond: usize,
    /// the first packet has samples too
    full: bool,
    /// what it measures is so much more than what it sends
    more: f64,
    /// it has a measurement
    measures: bool,
    /// a program before left off after this many packets
    left: usize,
    mode: &'static str,
    who: &'static str,
    /// an HRDO2000
    hrdo: bool,
    /// its memory's length as it is set
    depth: &'static str,
    /// it stays stopped, whatever it is told
    deaf: bool,
    /// it says it holds so many bytes more than it sends
    lacks: usize,
}

const USUAL: Mpo = Mpo {
    per: 25.0,
    signed: false,
    beyond: 29,
    full: false,
    more: 0.0,
    measures: true,
    left: 0,
    mode: "MAIN",
    who: "HANTEK,MPO6084D,CN2030000000001,3.0.0",
    hrdo: false,
    depth: "16000",
    deaf: false,
    lacks: 0,
};
const HRDO: Mpo = Mpo {
    per: 24.0,
    who: "HANTEK,HRDO2504E,CN2142000000035,(2025.08.29)",
    hrdo: true,
    ..USUAL
};

impl Mpo {
    /// Volts of a channel at sample `k`: 1 V a division, 1 V of offset (taken off) on channel 1; 2 V on channel 3.
    fn volts(channel: usize, k: usize) -> f64 {
        match channel {
            1 => 3.0 * high(k as u64) as u8 as f64,
            _ => 2.5,
        }
    }
    fn all(&self) -> Vec<u8> {
        let code = |v: f64, scale: f64, offset: f64| {
            let c = ((v + offset) / scale * self.per).round();
            if self.signed { c as i8 as u8 } else { (c + 128.0) as u8 }
        };
        let of = |f: &dyn Fn(usize) -> u8| (0..N).map(f).collect::<Vec<u8>>();
        [
            of(&|k| code(Mpo::volts(1, k), 1.0, 1.0)),
            of(&|k| code(Mpo::volts(3, k), 2.0, 0.0)),
            of(&|k| 0xA0 | high(k as u64) as u8),
            of(&|_| 0x50),
            of(&|_| 0x02),
            of(&|_| 0),
        ]
        .concat()
    }
    fn packet(&self, k: usize) -> Vec<u8> {
        let all = self.all();
        // (the samples of the packets before this one)
        let from = |k: usize| (if self.full { k } else { k.saturating_sub(1) } * PIECE).min(all.len());
        let samples = &all[from(k)..from(k + 1)];
        let mut p = vec![];
        if k == 0 {
            p.extend(b"01"); // (stopped, triggered)
            p.extend([0u8; 16]);
            p.extend(b"1.0e+001.0e+002.0e+001.0e+00".iter().take(28));
            p.extend(b"2233"); // (channels 1 and 3, all four groups)
            p.extend(b"1.000e+06");
            p.resize(128 - 29, b'0');
            // (the trigger 4000 samples of 1 us in, in ps)
            p[103 - 29..111 - 29].copy_from_slice(&4_000_000_000i64.to_le_bytes());
        }
        p.extend(samples);
        if self.hrdo {
            let head = format!("#9{:9}{:09}{:9}", "", all.len(), "").into_bytes();
            let end = &b"\n"[..(self.beyond > 0) as usize];
            return [&head, &p, end].concat();
        }
        let long = 29 + p.len() - self.beyond;
        [
            format!("#9{long:09}{:09}{:09}", all.len() + self.lacks, from(k)).into_bytes(),
            p,
            b"\n".to_vec(),
        ]
        .concat()
    }
    fn at(self) -> (Arc<Mutex<Vec<String>>>, String) {
        let said: Arc<Mutex<Vec<String>>> = Arc::default();
        let (to, k, runs) = (said.clone(), Mutex::new(self.left), Mutex::new(false));
        let at = serve(move |q| {
            to.lock().unwrap().push(q.into());
            let line = |s: String| Some(format!("{s}\n").into_bytes());
            let channel = |q: &str| if q.contains("nel1") { 1 } else { 3 };
            match q {
                "*IDN?" => line(self.who.into()),
                ":SINGle" => {
                    *runs.lock().unwrap() = !self.deaf;
                    None
                }
                ":STOP" if self.hrdo => panic!("{q}"),
                ":TRIGger:POSition?" if self.hrdo => panic!("{q}"),
                // (it is said nowhere what it answers)
                ":TIMebase:MODE?" if self.hrdo => None,
                ":STOP" | ":RUNing OFF" => {
                    *runs.lock().unwrap() = false;
                    None
                }
                ":TRIGger:STATus?" => {
                    line(["STOP", "WAIT"][std::mem::replace(&mut *runs.lock().unwrap(), false) as usize].into())
                }
                ":CHANnel1:DISPlay?" | ":CHANnel3:DISPlay?" => line("1".into()),
                ":CHANnel2:DISPlay?" | ":CHANnel4:DISPlay?" => line("0".into()),
                q if q.starts_with(":LA:POD") => line("1".into()),
                ":ACQuire:SRATe?" => line("1,000,000".into()),
                ":ACQuire:MDEPth?" => line(self.depth.into()),
                // (12 of them are 12,000 samples)
                ":TIMebase:MAIN:SCALe?" => line("1.000e-03".into()),
                ":ACQuire:TYPE?" => line("NORM".into()),
                ":TIMebase:MODE?" => line(self.mode.into()),
                ":TRIGger:POSition?" => line("4000".into()),
                ":CHANnel1:SCALe?" => line("1.000e+00".into()),
                ":CHANnel3:SCALe?" => line("2.000e+00".into()),
                ":CHANnel1:OFFSet?" => line("1.000e+00".into()),
                ":CHANnel3:OFFSet?" => line("0.000e+00".into()),
                q if q.starts_with(":MEASure:ITEM? VMAX") && self.measures => {
                    line(format!("{:e}", [3.0, 2.5][channel(q) / 2] + self.more))
                }
                q if q.starts_with(":MEASure:ITEM? VMIN") && self.measures => {
                    line(format!("{:e}", [0.0, 2.5][channel(q) / 2] + self.more))
                }
                q if q.starts_with(":MEASure") => line("9.9e37".into()),
                ":WAVeform:DATA:ALL?" => {
                    let mut k = k.lock().unwrap();
                    let packets = (6 * N).div_ceil(PIECE) + !self.full as usize;
                    let p = self.packet(*k);
                    *k = (*k + 1) % packets;
                    Some(p)
                }
                other => panic!("{other}"),
            }
        });
        (said, at)
    }
}

#[test]
fn every_line_is_told_from_the_packets_and_its_volts_by_what_the_scope_measures() {
    let all = [
        USUAL,
        Mpo { per: 24.0, ..USUAL },
        Mpo {
            signed: true,
            beyond: 11,
            ..USUAL
        },
        Mpo {
            full: true,
            beyond: 0,
            ..USUAL
        },
        Mpo {
            left: 7,
            who: "ODM,MPO6084D,test,2.0.0.1(181229.0)",
            ..USUAL
        },
        HRDO,
        // (left off after the first: the next says as much as a first one)
        Mpo { left: 1, ..USUAL },
        Mpo {
            left: 1,
            full: true,
            beyond: 0,
            ..USUAL
        },
        Mpo { left: 7, ..HRDO },
        Mpo { full: true, ..HRDO },
        // (no newline after a packet)
        Mpo { beyond: 0, ..HRDO },
    ];
    for (k, mpo) in all.into_iter().enumerate() {
        let (said, at) = mpo.at();
        if k == 0 {
            let s = settled(&format!("scope:{at}")).unwrap().unwrap();
            assert_eq!((s.analog.join(" "), s.channels.len()), ("CH1 CH3".into(), 16));
            assert_eq!((s.rate_hz, s.samples), (1_000_000, N as u64));
        }
        let a = take(&at, &req(&["D0", "D4", "D9", "D12"], &["CH1", "CH3"], N as u64)).unwrap();
        assert_eq!(
            (a.tick_hz, a.samples, a.lost.len()),
            ((1_000_000, 1), Some(N as u64), 0),
            "{k}"
        );
        assert_eq!(a.meta["trigger_tick"], 4000);
        let model = a.meta["probe"]["model"].as_str().unwrap();
        assert_eq!(
            model,
            if mpo.hrdo {
                "Hantek HRDO2504E"
            } else {
                "Hantek MPO6084D"
            }
        );
        assert!(!a.meta.contains_key("capture_notes"));
        let v: Vec<Vec<f64>> = a.channels.iter().map(values).collect();
        for i in 0..N {
            let up = high(i as u64) as u8 as f64;
            assert_eq!([v[0][i], v[1][i], v[2][i], v[3][i]], [up, 0.0, 1.0, 0.0], "{k} {i}");
            // (half a count of 40 and of 80 mV)
            assert!((v[4][i] - 3.0 * up).abs() < 0.03, "{k} {i}: {}", v[4][i]);
            assert!((v[5][i] - 2.5).abs() < 0.05, "{k} {i}: {}", v[5][i]);
        }
        assert!(said.lock().unwrap().iter().any(|q| q == ":SINGle"));
    }
}

#[test]
fn samples_that_are_not_what_it_measures_are_refused() {
    let why = |mpo: Mpo| {
        take(&mpo.at().1, &req(&[], &["CH1"], N as u64))
            .err()
            .unwrap()
            .to_string()
    };
    let e = why(Mpo { more: 1.0, ..USUAL });
    assert!(e.contains("CH1: the scope measures 1.0000 to 4.0000 V"), "{e}");
    assert!(why(Mpo { mode: "ROLL", ..USUAL }).contains("set to roll"));
    let e = why(Mpo {
        who: "HANTEK,DSO2D15,1,1",
        ..USUAL
    });
    assert!(e.contains("not known"), "{e}");
    // with nothing to compare them with, they are read as the later guides say, and that is said
    let (_, at) = Mpo {
        per: 24.0,
        measures: false,
        ..USUAL
    }
    .at();
    let a = take(&at, &req(&[], &["CH3"], N as u64)).unwrap();
    assert!((values(&a.channels[0])[9] - 2.5).abs() < 0.05);
    assert!(
        a.meta["capture_notes"][0]
            .as_str()
            .unwrap()
            .contains("compare them with its screen")
    );
}

#[test]
fn a_memory_set_to_auto_is_read_whole() {
    let (_, at) = Mpo { depth: "AUTO", ..USUAL }.at();
    let s = settled(&format!("scope:{at}")).unwrap().unwrap();
    assert_eq!(s.samples, 12_000);
    let of = |n: u64| take(&at, &req(&["D0"], &["CH1"], n)).unwrap();
    assert_eq!(of(12_000).samples, Some(N as u64));
    assert_eq!(of(50_000).samples, Some(N as u64));
    assert_eq!(of(9000).samples, Some(9000));
}

#[test]
fn what_is_short_or_may_be_old_is_said() {
    let (_, at) = Mpo { lacks: 6000, ..USUAL }.at();
    let e = take(&at, &req(&[], &["CH1"], N as u64)).err().unwrap().to_string();
    assert!(e.contains("sends 96000 bytes of the 102000"), "{e}");
    // (some that are no header's: taken, and said)
    let (_, at) = Mpo { lacks: 100, ..USUAL }.at();
    let a = take(&at, &req(&[], &["CH1"], N as u64)).unwrap();
    assert!(a.meta["capture_notes"][0].as_str().unwrap().contains("may be missing"));
    // (a header or more counted with them is none of them)
    let (_, at) = Mpo { lacks: 128, ..USUAL }.at();
    take(&at, &req(&[], &["CH1"], N as u64)).unwrap();
    let (_, at) = Mpo { deaf: true, ..USUAL }.at();
    let a = take(&at, &req(&[], &["CH1"], N as u64)).unwrap();
    assert!(a.meta["capture_notes"][0].as_str().unwrap().contains("not seen to run"));
}
