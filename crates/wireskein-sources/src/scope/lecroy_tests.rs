//! LeCroy's, against a stand-in that speaks VICP as the maker's manual says: 1 kHz on channel 1, 2.5 V on channel 2,
//! the others off, the trigger a quarter into them. Its answers come in blocks of odd lengths, a service request (no
//! data) among them.

use super::*;
use std::io::Read;

const N: u64 = 280_000;
const FIRST: f64 = -0.07;
const GAIN: f32 = 1e-4;
const OFFSET: f32 = -0.5;

struct Croy {
    /// places of its description that are not the usual ones
    but: Vec<(usize, Vec<u8>)>,
    model: &'static str,
    /// never triggers
    deaf: bool,
    running: Mutex<bool>,
    setup: Mutex<(u64, u64)>,
    said: Mutex<Vec<String>>,
}

impl Croy {
    fn new() -> Croy {
        Croy {
            but: vec![],
            model: "WS3054Z",
            deaf: false,
            running: Mutex::new(false),
            setup: Mutex::new((0, 0)),
            said: Mutex::default(),
        }
    }
    fn answer(&self, q: &str) -> Option<Vec<u8>> {
        self.said.lock().unwrap().push(q.into());
        let run = |on: bool| {
            *self.running.lock().unwrap() = on;
            None
        };
        let block = |what: &str, b: Vec<u8>| Some([format!("{what},#9{:09}", b.len()).as_bytes(), &b, b"\n"].concat());
        let a = match q {
            "*IDN?" => return Some(format!("LECROY,{},LCRY0000N00001,8.5.0\n", self.model).into_bytes()),
            "STOP" => return run(false),
            "TRMD SINGLE" => return run(true),
            "TRMD?" => {
                let mut r = self.running.lock().unwrap();
                // (it ends one poll after it was started)
                let was = *r;
                *r = was && self.deaf;
                ["STOP", "SINGLE"][was as usize]
            }
            "WAIT 3;*OPC?" => "1",
            "C1:TRA?" | "C2:TRA?" => "ON",
            "C3:TRA?" | "C4:TRA?" => "OFF",
            "C1:WF? DESC" | "C2:WF? DESC" => {
                let mut d = vec![0u8; 346];
                let mut put = |k: usize, b: &[u8]| d[k..k + b.len()].copy_from_slice(b);
                put(0, b"WAVEDESC");
                put(32, &[1, 0, 1, 0]);
                put(116, &(N as u32).to_le_bytes());
                put(144, &[1, 0, 0, 0]);
                put(156, &GAIN.to_le_bytes());
                put(160, &OFFSET.to_le_bytes());
                put(176, &1e-6f32.to_le_bytes());
                put(180, &FIRST.to_le_bytes());
                for (k, b) in &self.but {
                    put(*k, b);
                }
                return block("DESC", d);
            }
            "C1:WF? DAT1" | "C2:WF? DAT1" => {
                let (np, fp) = *self.setup.lock().unwrap();
                let to = if np == 0 { N } else { N.min(fp + np) };
                let of = |k| {
                    if q.starts_with("C2") {
                        2.5
                    } else {
                        3.0 * high(k) as u8 as f64
                    }
                };
                let code = |k| ((of(k) + OFFSET as f64) / GAIN as f64).round() as i16;
                return block("DAT1", (fp..to).flat_map(|k| code(k).to_le_bytes()).collect());
            }
            _ => {
                if let Some(s) = q.strip_prefix("WFSU SP,0,NP,") {
                    let v: Vec<&str> = s.split(',').collect();
                    *self.setup.lock().unwrap() = (v[0].parse().unwrap(), v[2].parse().unwrap());
                } else {
                    assert!(["CHDR OFF", "CORD LO", "CFMT DEF9,WORD,BIN"].contains(&q), "{q}");
                }
                return None;
            }
        };
        Some(format!("{a}\n").into_bytes())
    }
    /// Its port, with the way it is spoken to.
    fn at(self) -> (Arc<Croy>, String) {
        let c = Arc::new(self);
        let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = l.local_addr().unwrap().port();
        let of = c.clone();
        std::thread::spawn(move || {
            for mut s in l.incoming().flatten() {
                let of = of.clone();
                std::thread::spawn(move || {
                    let mut head = [0u8; 8];
                    while s.read_exact(&mut head).is_ok() {
                        assert_eq!((head[0], head[1], head[3]), (0x81, 1, 0));
                        assert_ne!(head[2], 0);
                        let mut q = vec![0; u32::from_be_bytes(head[4..].try_into().unwrap()) as usize];
                        s.read_exact(&mut q).unwrap();
                        let Some(a) = of.answer(String::from_utf8(q).unwrap().trim_end()) else {
                            continue;
                        };
                        let mut out = vec![0x08, 1, head[2], 0, 0, 0, 0, 1, b'x'];
                        let parts: Vec<&[u8]> = a.chunks(60_001).collect();
                        for (k, p) in parts.iter().enumerate() {
                            out.extend([0x80 | (k + 1 == parts.len()) as u8, 1, head[2], 0]);
                            out.extend((p.len() as u32).to_be_bytes());
                            out.extend(*p);
                        }
                        if out.chunks(777).any(|c| s.write_all(c).is_err()) {
                            return;
                        }
                    }
                });
            }
        });
        (c, format!("127.0.0.1:{port}?by=vicp"))
    }
}

#[test]
fn an_acquisition_is_read_whole_and_in_pieces() {
    let (c, at) = Croy::new().at();
    let s = settled(&format!("scope:{at}")).unwrap().unwrap();
    assert_eq!((s.analog.join(" "), s.channels.len()), ("CH1 CH2".into(), 0));
    assert_eq!((s.rate_hz, s.samples), (1_000_000, N));
    let a = take(&at, &req(&[], &["CH1", "CH2"], N)).unwrap();
    assert_eq!((a.tick_hz, a.samples, a.lost.len()), ((1_000_000, 1), Some(N), 0));
    assert_eq!(a.meta["trigger_tick"], 70_000);
    let v: Vec<Vec<f64>> = a.channels.iter().map(values).collect();
    for k in 0..N {
        let i = k as usize;
        assert!((v[0][i] - 3.0 * high(k) as u8 as f64).abs() < 0.001, "{k}: {}", v[0][i]);
        assert!((v[1][i] - 2.5).abs() < 0.001, "{k}");
    }
    let said = c.said.lock().unwrap();
    assert!(said.iter().any(|q| q == "TRMD SINGLE"));
    assert!(said.iter().any(|q| q == "WFSU SP,0,NP,80000,FP,200000,SN,0"));
    // (left as it was found)
    assert_eq!(said.last().unwrap(), "WFSU SP,0,NP,0,FP,0,SN,0");
}

#[test]
fn what_it_holds_is_read_and_no_trigger_is_said() {
    let (c, at) = Croy::new().at();
    let a = take(&format!("{at}&read=held"), &req(&[], &["CH2"], 1000)).unwrap();
    assert_eq!((a.samples, a.lost.len()), (Some(1000), 0));
    assert!(!c.said.lock().unwrap().iter().any(|q| q == "TRMD SINGLE"));
    let (c, at) = Croy {
        deaf: true,
        ..Croy::new()
    }
    .at();
    let mut r = req(&[], &["CH1"], 1000);
    r.timeout_s = 0.1;
    let e = take(&at, &r).unwrap_err();
    assert!(e.to_string().contains("no trigger came"), "{e}");
    assert!(!*c.running.lock().unwrap());
}

#[test]
fn what_cannot_be_read_right_is_refused() {
    let all: [(usize, &[u8], &str); 5] = [
        (116, &[0; 4], "taken nothing yet"),
        (144, &[5, 0, 0, 0], "sequence mode"),
        (316, &[1, 0], "real time sampling"),
        (32, &[0, 0], "words"),
        (0, b"WAVEFORM", "no WAVEDESC"),
    ];
    for (k, b, says) in all {
        let (_, at) = Croy {
            but: vec![(k, b.to_vec())],
            ..Croy::new()
        }
        .at();
        let e = take(&at, &req(&[], &["CH1"], 1000)).unwrap_err();
        assert!(e.to_string().contains(says), "{says}: {e}");
    }
    let (_, at) = Croy {
        model: "T3DSO1104",
        ..Croy::new()
    }
    .at();
    assert!(find(&at).err().unwrap().to_string().contains("not known"));
    let models = [
        ("HDO6104A", true),
        ("WAVERUNNER8104", true),
        ("WS3024", true),
        ("WP254HD", true),
        ("WAVEMASTER 820ZI", true),
        ("WJ354A", false),
        ("WA202", false),
        ("WaveAce 1002", false),
    ];
    for (m, is) in models {
        assert_eq!(lecroy::is_one(m), is, "{m}");
    }
}

/// A stand-in kept up for a while, as `a_scope_to_try`.
#[test]
#[ignore = "a scope to try the programs against, for two minutes"]
fn a_lecroy_to_try() {
    let (_, at) = Croy::new().at();
    println!("scope:{at}");
    std::thread::sleep(Duration::from_secs(120));
}
