//! GW Instek's, against a stand-in that answers as the GDS-1000B's programming manual says: 1 kHz on channel 1, 2.5 V
//! on channel 2, the others off, the trigger a quarter into them; its memory twice as wide as its screen, as in the
//! manual's own example.

use super::*;

const N: u64 = 10_000;

struct Gds {
    /// a sample's high byte first
    high_first: bool,
    /// a field of the header other than the usual one
    but: Option<(&'static str, &'static str)>,
    model: &'static str,
    /// it has taken nothing
    empty: bool,
    running: Mutex<bool>,
    said: Mutex<Vec<String>>,
}

impl Gds {
    fn new() -> Gds {
        Gds {
            high_first: true,
            but: None,
            model: "GDS-1054B",
            empty: false,
            running: Mutex::new(false),
            said: Mutex::default(),
        }
    }
    fn at(self) -> (Arc<Gds>, String) {
        let c = Arc::new(self);
        let of = c.clone();
        (c, serve(move |q| of.answer(q)))
    }
    fn memory(&self, second: bool) -> Vec<u8> {
        let mut head = "Format,2.0E;Memory Length,10000;IntpDistance,0;Trigger Address,2500;Trigger Level,9.400E-02;\
             Source,CH1;Vertical Units,V;Vertical Units Div,0;Vertical Units Extend Div,13;Label,#1 ;Probe Type,0;\
             Probe,1.000e+01;Vertical Scale,1.000e+00;Vertical Position,-9.400e-02;Horizontal Units,S;\
             Horizontal Scale,1.000E-03;Horizontal Position,0.000E+00;Horizontal Mode,Main;SincET Mode,Real Time;\
             Sampling Period,2.000e-06;Horizontal Old Scale,1.000E-03;Horizontal Old Position,0.000E+00;\
             Firmware,V0.99.03;Time,19-Sep-12 10:04:48;Waveform Data;\n"
            .to_string();
        if let Some((k, v)) = self.but {
            let from = head.find(&format!(";{k},")).unwrap() + 1;
            let to = from + head[from..].find(';').unwrap();
            head.replace_range(from..to, &format!("{k},{v}"));
        }
        let of = |k: u64| match second {
            true => 62i16, // (2.48 V: a step is 40 mV)
            false => 75 * high(2 * k) as i16,
        };
        let code = |k| match self.high_first {
            true => of(k).to_be_bytes(),
            false => of(k).to_le_bytes(),
        };
        let b: Vec<u8> = (0..N).flat_map(code).collect();
        [head.as_bytes(), b"#520000", &b, b"\n"].concat()
    }
    fn answer(&self, q: &str) -> Option<Vec<u8>> {
        self.said.lock().unwrap().push(q.into());
        let run = |on: bool| {
            *self.running.lock().unwrap() = on;
            None
        };
        let a = match q {
            "*IDN?" => return Some(format!("GW,{},PXXXXXX,V1.00\n", self.model).into_bytes()),
            ":SINGle" => return run(true),
            ":STOP" => return run(false),
            ":HEADer ON" => return None,
            // (it ends one poll after it was started)
            ":TRIGger:STATe?" => {
                ["*SAVE", "*READY"][std::mem::replace(&mut *self.running.lock().unwrap(), false) as usize]
            }
            ":CHANnel1:DISPlay?" | ":CHANnel2:DISPlay?" => "ON",
            ":CHANnel3:DISPlay?" | ":CHANnel4:DISPlay?" => "OFF",
            ":ACQuire:RECOrdlength?" if self.model.ends_with('B') => "1.000E+04",
            // (an older one has no such command)
            ":ACQuire:RECOrdlength?" => return None,
            ":TIMebase:SCALe?" => "1.000E-03",
            ":ACQuire1:STATe?" | ":ACQuire2:STATe?" => ["1", "0"][self.empty as usize],
            ":ACQuire1:MEMory?" => return Some(self.memory(false)),
            ":ACQuire2:MEMory?" => return Some(self.memory(true)),
            other => panic!("{other}"),
        };
        Some(format!("{a}\n").into_bytes())
    }
}

#[test]
fn its_samples_say_themselves_what_they_are() {
    for high_first in [true, false] {
        let (c, at) = Gds {
            high_first,
            ..Gds::new()
        }
        .at();
        let s = settled(&format!("scope:{at}")).unwrap().unwrap();
        assert_eq!((s.analog.join(" "), s.channels.len()), ("CH1 CH2".into(), 0));
        // (by its screen; its memory is wider)
        assert_eq!((s.rate_hz, s.samples), (1_000_000, N));
        let a = take(&at, &req(&[], &["CH1", "CH2"], N)).unwrap();
        assert_eq!((a.tick_hz, a.samples, a.lost.len()), ((500_000, 1), Some(N), 0));
        assert_eq!(a.meta["trigger_tick"], 2_500);
        assert_eq!(a.meta["probe"]["model"], "GW Instek GDS-1054B");
        let v: Vec<Vec<f64>> = a.channels.iter().map(values).collect();
        for k in 0..N {
            let i = k as usize;
            assert!(
                (v[0][i] - 3.0 * high(2 * k) as u8 as f64).abs() < 0.001,
                "{k}: {}",
                v[0][i]
            );
            assert!((v[1][i] - 2.48).abs() < 0.001, "{k}: {}", v[1][i]);
        }
        assert!(c.said.lock().unwrap().iter().any(|q| q == ":SINGle"));
    }
}

#[test]
fn what_it_holds_is_read_from_its_beginning() {
    let (c, at) = Gds::new().at();
    let a = take(&format!("{at}?read=held"), &req(&[], &["CH2"], 1000)).unwrap();
    assert_eq!((a.samples, a.lost.len()), (Some(1000), 0));
    assert!(!c.said.lock().unwrap().iter().any(|q| q == ":SINGle"));
}

#[test]
fn what_cannot_be_read_right_is_refused() {
    let all = [
        (("Vertical Units", "A"), "current probe"),
        (("Sampling Period", "none"), "no number"),
        (("Sampling Period", "0"), "between its samples"),
    ];
    for (but, says) in all {
        let (_, at) = Gds {
            but: Some(but),
            ..Gds::new()
        }
        .at();
        let e = take(&at, &req(&[], &["CH1"], 1000)).unwrap_err();
        assert!(e.to_string().contains(says), "{says}: {e}");
    }
    let (_, at) = Gds {
        empty: true,
        ..Gds::new()
    }
    .at();
    let e = take(&at, &req(&[], &["CH1"], 1000)).unwrap_err();
    assert!(e.to_string().contains("holds nothing for CH1"), "{e}");
    let (_, at) = Gds {
        model: "GDS-1102A",
        ..Gds::new()
    }
    .at();
    assert!(find(&at).err().unwrap().to_string().contains("not known"));
}
