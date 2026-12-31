//! The makers added after RIGOL's and Siglent's later scopes, each against a stand-in that answers what its programming
//! manual says: 1 kHz on channel 1 and on D0, 2.5 V steady on channel 2, D9 high, the others off, the trigger a quarter
//! into it. What it is not told by the manual to know it does not answer.

use super::*;
use tektronix::Tektronix;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Of {
    Keysight,
    SiglentX,
    Rohde,
    Tek,
    Tek2,
    /// a 5 Series, the logic probes on its third input and its fourth
    Tek5,
}
const ALL: [Of; 6] = [Of::Keysight, Of::SiglentX, Of::Rohde, Of::Tek, Of::Tek2, Of::Tek5];

const N: u64 = 280_000;
const FIRST: f64 = -0.07;

struct Other {
    of: Of,
    /// it has no logic lines, and does not answer what asks for them
    plain: bool,
    /// it writes the command before its answers whatever it is told
    wordy: bool,
    /// an answer other than the usual one
    but: Vec<(&'static str, &'static str)>,
    running: Mutex<bool>,
    said: Mutex<Vec<String>>,
}

fn level(id: &str, k: u64) -> u8 {
    match id {
        "D0" => high(k) as u8,
        "D9" => 1,
        _ => 0,
    }
}
fn volt(ch: u64, k: u64) -> f64 {
    match (ch, high(k)) {
        (1, true) => 3.0,
        (1, false) => 0.0,
        _ => 2.5,
    }
}
fn block(n: u64, b: Vec<u8>, end: &[u8]) -> Option<Vec<u8>> {
    Some([format!("#9{n:09}").as_bytes(), &b, end].concat())
}

impl Other {
    fn new(of: Of) -> Other {
        Other {
            of,
            plain: false,
            wordy: false,
            but: vec![],
            running: Mutex::new(false),
            said: Mutex::default(),
        }
    }
    fn last(&self, what: &str) -> String {
        let all = self.said.lock().unwrap();
        let got = all.iter().rev().find_map(|s| s.strip_prefix(what));
        got.unwrap_or_else(|| panic!("{what} was not said")).trim().to_string()
    }
    fn has(&self, what: &str) -> bool {
        self.said.lock().unwrap().iter().any(|s| s == what)
    }
    fn run(&self, on: bool) -> Option<Vec<u8>> {
        *self.running.lock().unwrap() = on;
        None
    }

    fn answer(&self, q: &str) -> Option<Vec<u8>> {
        self.said.lock().unwrap().push(q.into());
        if let Some((_, a)) = self.but.iter().find(|b| b.0 == q) {
            return Some(format!("{a}\n").into_bytes());
        }
        let logic = |s: &str| {
            let d = s.trim_start_matches(|c: char| !c.is_ascii_digit());
            let d: String = d.chars().take_while(|c| c.is_ascii_digit()).collect();
            matches!(d.as_str(), "0" | "9")
        };
        // (it ends one poll after it was started)
        let runs = || std::mem::replace(&mut *self.running.lock().unwrap(), false);
        let a = match self.of {
            Of::Keysight => match q {
                "*IDN?" => "KEYSIGHT TECHNOLOGIES,MSO-X 3014T,MY00000001,07.50.2021102830",
                ":SINGle" => return self.run(true),
                ":STOP" => return self.run(false),
                ":OPERegister:CONDition?" if runs() => "+40",
                ":OPERegister:CONDition?" => "+32",
                ":CHANnel1:DISPlay?" | ":CHANnel2:DISPlay?" => "1",
                ":CHANnel3:DISPlay?" | ":CHANnel4:DISPlay?" => "0",
                ":ACQuire:SRATe?" => "+1.0000000E+06",
                ":ACQuire:POINts?" => "+280000",
                ":TIMebase:MODE?" => "MAIN",
                ":ACQuire:TYPE?" => "NORM",
                ":WAVeform:POINts? MAXimum" => "+280000",
                ":WAVeform:PREamble?" => {
                    "+0,+2,+280000,+1,+1.00000000E-06,-7.00000000E-02,+0,+4.00000000E-02,+1.00000000E+00,+128"
                }
                ":WAVeform:DATA?" => {
                    assert_eq!(self.last(":WAVeform:POINts:MODE"), "RAW");
                    assert_eq!(self.last(":WAVeform:UNSigned"), "1");
                    assert_eq!(self.last(":WAVeform:POINts "), N.to_string());
                    let b = match self.last(":WAVeform:SOURce").as_str() {
                        "CHANnel1" => (0..N)
                            .map(|k| (128.0 + (volt(1, k) - 1.0) / 0.04).round() as u8)
                            .collect(),
                        "CHANnel2" => (0..N).map(|k| if k == 7 { 0 } else { 166 }).collect(),
                        "POD1" => (0..N).map(|k| level("D0", k)).collect(),
                        "POD2" => vec![0x02; N as usize],
                        other => panic!("{other}"),
                    };
                    return block(N, b, b"\n");
                }
                _ if q.starts_with(":DIGital") && !self.plain => ["0", "1"][logic(q) as usize],
                _ => return None,
            },
            Of::SiglentX => match q {
                "*IDN?" => "Siglent Technologies,SDS1204X-E,SDS1EE0X000001,8.2.6.1.37R9",
                "TRMD SINGLE" => return self.run(true),
                "STOP" => return self.run(false),
                "SAST?" if runs() => "Ready",
                "SAST?" => "Stop",
                "C1:TRA?" | "C2:TRA?" => "ON",
                "C3:TRA?" | "C4:TRA?" => "OFF",
                "SARA?" => "1.00E+06Sa/s",
                "DI:SARA?" => "1.00MSa/s",
                "SANU? C1" => "2.80E+05pts",
                "TDIV?" if self.wordy => "TDIV 2.00E-02S",
                "TDIV?" => "20.0ms",
                // (the middle of the screen is 70 ms after the trigger)
                "TRDL?" => "7.00E-02S",
                "C1:VDIV?" | "C2:VDIV?" if self.wordy => "C1:VDIV 1.00E+00V",
                "C1:VDIV?" | "C2:VDIV?" => "1.00E+00V",
                "C1:OFST?" | "C2:OFST?" => "-1.00E+00V",
                "DGST?" if !self.plain => "ON",
                _ if q.ends_with(":DGCH?") => ["OFF", "ON"][logic(q) as usize],
                _ if q.ends_with(":WF? DAT2") => {
                    let set = self.last("WFSU");
                    let set: Vec<&str> = set.split(',').collect();
                    let &["SP", "0", "NP", n, "FP", from] = &set[..] else {
                        panic!("{set:?}")
                    };
                    let (n, from): (u64, u64) = (n.parse().unwrap(), from.parse().unwrap());
                    let to = (from + n).min(N);
                    let id = q.split(':').next().unwrap();
                    let b = if let Some(ch) = id.strip_prefix('C') {
                        let ch = ch.parse().unwrap();
                        let code = |k| ((volt(ch, k) - 1.0) * 25.0).round() as i8 as u8;
                        (from..to).map(code).collect()
                    } else {
                        (from / 8..to.div_ceil(8))
                            .map(|j| (0..8).fold(0, |b, k| b | level(id, j * 8 + k) << k))
                            .collect()
                    };
                    return block(to - from, b, b"\n\n");
                }
                _ => return None,
            },
            Of::Rohde => match q {
                "*IDN?" => "Rohde&Schwarz,RTB2004,1333.1005k04/000001,02.400",
                "SINGle" => return self.run(true),
                "STOP" => return self.run(false),
                "ACQuire:STATe?" if runs() => "RUN",
                "ACQuire:STATe?" => "COMP",
                "CHANnel1:STATe?" | "CHANnel2:STATe?" => "1",
                "CHANnel3:STATe?" | "CHANnel4:STATe?" => "0",
                "ACQuire:SRATe?" => "1.000000E+06",
                "TIMebase:SCALe?" => "2.3333333E-02",
                "TIMebase:DIVisions?" => "12",
                "LOGic1:STATe?" | "LOGic2:STATe?" if !self.plain => "1",
                _ if q.ends_with(":DISPlay?") => ["0", "1"][logic(q) as usize],
                _ if q.ends_with(":DATA:HEADer?") => "-7.0000E-02,2.09999E-01,280000,1",
                _ if q.ends_with(":DATA:XINCrement?") => "9.999999975E-07",
                _ if q.ends_with(":DATA?") => {
                    let id = q.trim_end_matches(":DATA?");
                    assert_eq!(self.last(&format!("{id}:DATA:POINts")), "DMAXimum");
                    assert_eq!(self.last("FORMat:BORDer"), "LSBFirst");
                    let form = self.last("FORMat ");
                    let b: Vec<u8> = if let Some(ch) = id.strip_prefix("CHANnel") {
                        assert_eq!(form, "REAL,32");
                        let ch = ch.parse().unwrap();
                        (0..N).flat_map(|k| (volt(ch, k) as f32).to_le_bytes()).collect()
                    } else {
                        assert_eq!(form, "UINT,8");
                        let id = id.replace("DIGital", "D");
                        (0..N).map(|k| level(&id, k)).collect()
                    };
                    return block(b.len() as u64, b, b"\n");
                }
                _ => return None,
            },
            Of::Tek | Of::Tek2 | Of::Tek5 => {
                let five = self.of == Of::Tek5;
                let two = self.of == Of::Tek2 || five;
                match q {
                    "*IDN?" if five => "TEKTRONIX,MSO56,C000001,CF:91.1CT FV:1.44.3.433",
                    "DISplay:GLObal:CH3:STATE?" | "DISplay:GLObal:CH4:STATE?" if five && !self.plain => "1",
                    "DISplay:GLObal:CH5:STATE?" | "DISplay:GLObal:CH6:STATE?" if five => "0",
                    "CH1:PROBETYPE?" | "CH2:PROBETYPE?" if five => "ANALOG",
                    "CH3:PROBETYPE?" | "CH4:PROBETYPE?" if five => "DIGITAL",
                    "*IDN?" if two => "TEKTRONIX,MSO24,C000001,CF:91.1CT FV:1.44.3.433",
                    "*IDN?" => "TEKTRONIX,MDO3104,C000001,CF:91.1CT FV:v1.30",
                    "ACQuire:STATE RUN" => {
                        assert_eq!(self.last("ACQuire:STOPAfter"), "SEQuence");
                        return self.run(true);
                    }
                    "ACQuire:STATE STOP" => return self.run(false),
                    "ACQuire:STATE?" if runs() => "1",
                    "ACQuire:STATE?" => "0",
                    "SELect:CH1?" | "SELect:CH2?" if !two => "1",
                    "SELect:CH3?" | "SELect:CH4?" if !two => "0",
                    "DISplay:GLObal:CH1:STATE?" | "DISplay:GLObal:CH2:STATE?" if two => "1",
                    "DISplay:GLObal:CH3:STATE?" | "DISplay:GLObal:CH4:STATE?" if two => "0",
                    "DISplay:GLObal:DCH1:STATE?" if two && !five && !self.plain => "1",
                    "HORizontal:SAMPLERate?" => "1.0000E+6",
                    "HORizontal:RECOrdlength?" => "280000",
                    "HORizontal:DIGital:SAMPLERate:MAIn?" if !two => "1.0000E+6",
                    "HORizontal:DIGital:RECOrdlength:MAIn?" if !two => "280000",
                    "WFMOutpre:PT_Fmt?" => "Y",
                    "WFMOutpre:XINcr?" if self.wordy => ":WFMOUTPRE:XINCR 1.0000E-6",
                    "WFMOutpre:XINcr?" => "1.0000E-6",
                    // (the 2 Series tells where the trigger is, the others when the first sample was)
                    "WFMOutpre:XZEro?" => ["-70.0000E-3", "0.0E+0"][two as usize],
                    "WFMOutpre:PT_Off?" => ["0", "70000"][two as usize],
                    // (by the width: the same volts in 256 times the steps)
                    "WFMOutpre:YMUlt?" if self.last("DATa:WIDth") == "2" => "156.2500E-6",
                    "WFMOutpre:YMUlt?" => "40.0000E-3",
                    "WFMOutpre:YOFf?" => ["-25.0000", "0.0"][five as usize],
                    "WFMOutpre:YZEro?" => ["0.0E+0", "1.0E+0"][five as usize],
                    "CURVe?" => {
                        assert_eq!(self.last("DATa:ENCdg"), "RIBinary");
                        let from: u64 = self.last("DATa:STARt").parse().unwrap();
                        let to: u64 = self.last("DATa:STOP").parse().unwrap();
                        let source = self.last("DATa:SOUrce");
                        let b: Vec<u8> = if let Some(pod) = source.strip_suffix("_DAll") {
                            assert_eq!(self.last("DATa:WIDth"), "1");
                            // (D0 on the third input's first line, D9 on the fourth's second)
                            let of = |k| match pod {
                                "CH3" => level("D0", k),
                                _ => 0x02,
                            };
                            (from - 1..to.min(N)).map(of).collect()
                        } else if five {
                            assert_eq!(self.last("DATa:WIDth"), "2");
                            let ch = source[2..].parse().unwrap();
                            let code = |k| ((volt(ch, k) - 1.0) / 156.25e-6).round() as i16;
                            (from - 1..to.min(N)).flat_map(|k| code(k).to_be_bytes()).collect()
                        } else if let Some(ch) = source.strip_prefix("CH") {
                            let ch = ch.parse().unwrap();
                            let code = |k| (volt(ch, k) / 0.04 - 25.0).round() as i8 as u8;
                            (from - 1..to.min(N)).map(code).collect()
                        } else {
                            let id = if two {
                                source.strip_prefix("DCH1_").unwrap()
                            } else {
                                &source
                            };
                            (from - 1..to.min(N)).map(|k| level(id, k)).collect()
                        };
                        return block(b.len() as u64, b, b"\n");
                    }
                    _ if !two && q.starts_with("SELect:D") && !self.plain => ["0", "1"][logic(q) as usize],
                    _ => return None,
                }
            }
        };
        Some(format!("{a}\n").into_bytes())
    }
}

fn other(o: Other) -> (Arc<Other>, String) {
    let o = Arc::new(o);
    let of = o.clone();
    (o, serve(move |q| of.answer(q)))
}

/// A stand-in kept up for a while, as `a_scope_to_try`: `WIRESKEIN_SCOPE_STAND=keysight`, `siglentx`, `rohde`, `tek`,
/// `tek2`.
#[test]
#[ignore = "a scope to try the programs against, for two minutes"]
fn another_to_try() {
    let name = std::env::var("WIRESKEIN_SCOPE_STAND").unwrap_or_default();
    let of = ALL.into_iter().find(|o| format!("{o:?}").eq_ignore_ascii_case(&name));
    let (_, at) = other(Other::new(of.unwrap_or(Of::Keysight)));
    println!("scope:{at}");
    std::thread::sleep(Duration::from_secs(120));
}

#[test]
fn each_maker_s_acquisition_is_read_whole() {
    for of in ALL {
        let (o, at) = other(Other::new(of));
        let s = settled(&format!("scope:{at}")).unwrap().unwrap();
        // (a 2 Series is not asked which of its logic lines are on)
        let on = if matches!(of, Of::Tek2 | Of::Tek5) { 16 } else { 2 };
        assert_eq!((s.analog.join(" "), s.channels.len()), ("CH1 CH2".into(), on), "{of:?}");
        assert_eq!((s.rate_hz, s.samples), (1_000_000, N), "{of:?}");
        let a = take(
            &at,
            &req(
                if of == Of::Tek5 { &["D16", "D25"] } else { &["D0", "D9"] },
                &["CH1", "CH2"],
                N,
            ),
        )
        .unwrap();
        assert_eq!((a.tick_hz, a.samples), ((1_000_000, 1), Some(N)), "{of:?}");
        assert_eq!(a.meta["trigger_tick"], (-FIRST * RATE).round() as i64, "{of:?}");
        // (a place where the scope says that it has no sample)
        let lost: Vec<&str> = a.lost.iter().map(|l| l.reason.as_str()).collect();
        if of == Of::Keysight {
            assert!(
                lost.len() == 1 && lost[0].contains("CH2: 1 samples not taken"),
                "{lost:?}"
            );
        } else {
            assert!(lost.is_empty(), "{of:?}: {lost:?}");
        }
        let v: Vec<Vec<f64>> = a.channels.iter().map(values).collect();
        assert!(v.iter().all(|x| x.len() as u64 == N), "{of:?}");
        for k in (0..N).step_by(251).chain([7]) {
            let i = k as usize;
            assert_eq!((v[0][i], v[1][i]), (high(k) as u8 as f64, 1.0), "{of:?} {k}");
            let off = [v[2][i] - volt(1, k), v[3][i] - 2.5];
            assert!(off.iter().all(|d| d.abs() < 0.03), "{of:?} {k}: {off:?}");
        }
        let started = ["TRMD SINGLE", ":SINGle", "SINGle", "ACQuire:STATE RUN"];
        assert!(started.iter().any(|c| o.has(c)), "{of:?}");
    }
}

#[test]
fn what_each_holds_is_read_without_a_new_acquisition() {
    for of in ALL {
        let (o, at) = other(Other {
            plain: true,
            wordy: true,
            running: Mutex::new(true),
            ..Other::new(of)
        });
        let s = settled(&format!("scope:{at}")).unwrap().unwrap();
        assert_eq!((s.channels.len(), s.analog.len()), (0, 2), "{of:?}");
        let a = take(&format!("{at}?read=held"), &req(&[], &["CH1"], 100_000)).unwrap();
        assert_eq!((a.samples, a.lost.len()), (Some(100_000), 0), "{of:?}");
        assert_eq!(a.meta["trigger_tick"], 70_000, "{of:?}");
        let v = values(&a.channels[0]);
        assert!((v[100] - 3.0).abs() < 0.03 && v[600].abs() < 0.03, "{of:?}");
        let started = ["TRMD SINGLE", ":SINGle", "SINGle", "ACQuire:STATE RUN"];
        assert!(!started.iter().any(|c| o.has(c)), "{of:?}");
    }
}

#[test]
fn a_setting_its_memory_cannot_be_read_with_is_said() {
    let all = [
        (Of::Keysight, (":TIMebase:MODE?", "ROLL"), "ROLL"),
        (Of::Keysight, (":ACQuire:TYPE?", "PEAK"), "peak detect"),
        (Of::Rohde, ("CHANnel1:DATA:HEADer?", "-1E-3,1E-3,2000,2"), "envelope"),
        (Of::Tek, ("WFMOutpre:PT_Fmt?", "ENV"), "envelope"),
        (Of::SiglentX, ("C1:VDIV?", "what"), "no number"),
    ];
    for (of, but, says) in all {
        let (o, at) = other(Other {
            but: vec![but],
            ..Other::new(of)
        });
        let e = take(&format!("{at}?read=held"), &req(&[], &["CH1"], 100)).unwrap_err();
        assert!(e.to_string().contains(says), "{of:?}: {e}");
        if of == Of::Keysight {
            // before a trigger is waited for
            let e = take(&at, &req(&[], &["CH1"], 100)).unwrap_err();
            assert!(e.to_string().contains(says) && !o.has(":SINGle"), "{of:?}: {e}");
        }
    }
}

#[test]
fn a_model_whose_commands_are_others_is_refused() {
    let all = [
        ("DSO-X 2024A", keysight::is_one as fn(&str) -> bool, true),
        ("EDUX1052G", keysight::is_one, true),
        ("DSOX92004A", keysight::is_one, false),
        ("MXR608A", keysight::is_one, false),
        ("SDS1104X-E", siglent_x::is_one, true),
        ("SDS2304X", siglent_x::is_one, true),
        ("SDS1102CML+", siglent_x::is_one, false),
        ("RTM3004", rohde::is_one, true),
        ("RTO2044", rohde::is_one, false),
        ("MSO22", |m| tektronix::of(m) == Some(&Tektronix::Two), true),
        ("MDO34", |m| tektronix::of(m) == Some(&Tektronix::Older), true),
        ("DPO4104B", |m| tektronix::of(m) == Some(&Tektronix::Older), true),
        ("MSO58LP", |m| tektronix::of(m) == Some(&Tektronix::Flex), true),
        ("LPD64", |m| tektronix::of(m) == Some(&Tektronix::Flex), true),
        ("MSO46B", |m| tektronix::of(m) == Some(&Tektronix::Flex), true),
        ("MSO70404C", |m| tektronix::of(m).is_some(), false),
        ("TBS1052C", |m| tektronix::of(m).is_some(), false),
        ("", |m| tektronix::of(m).is_some(), false),
    ];
    for (model, is, want) in all {
        assert_eq!(is(model), want, "{model}");
    }
    let (_, at) = other(Other {
        but: vec![("*IDN?", "TEKTRONIX,MSO70404C,C000001,CF:91.1CT FV:1.44")],
        ..Other::new(Of::Tek)
    });
    let e = find(&at).err().unwrap().to_string();
    assert!(e.contains("MSO70404C") && e.contains("MDO3000"), "{e}");
}

/// Each of them on the network and on USB: its serial number, its address.
pub(super) fn on_usb() -> Vec<(&'static str, String)> {
    let of = |of: Of| {
        let serial: &str = format!("ON-USB-{of:?}").leak();
        let (o, at) = other(Other::new(of));
        usb::plug(serial, move |q| o.answer(q));
        (serial, at)
    };
    ALL.into_iter().map(of).collect()
}
