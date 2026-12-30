//! The driver against a stand-in for `dwf`: its functions, of the types dwf.h gives them, of devices whose serial
//! numbers say what they are. D0 and CH1 have a square wave of 100 samples a period, its edge at the trigger; D9 is
//! steady high, CH2 steady at 2.6 V. A record's samples count up.

use super::*;
use std::sync::Mutex;

#[derive(Default, Clone)]
struct One {
    source: u8,
    n: i32,
    /// samples (logic) or seconds (analog)
    position: f64,
    mode: i32,
    on: bool,
    polls: u32,
    /// started by an edge on the trigger pin before the other was ready
    alone: bool,
}

#[derive(Default, Clone)]
struct Stand {
    index: usize,
    config: usize,
    logic: One,
    analog: One,
    bits: i32,
    divider: u32,
    prefill: u32,
    masks: Option<[u32; 4]>,
    hz: f64,
    ranges: [Option<f64>; 2],
    edge: (i32, f64, i32),
    /// the trigger has been
    fired: bool,
    /// how often it was asked since the one that finds the trigger was started
    looked: u32,
    /// edges that came too early so far
    early: u32,
    slope: i32,
    /// a record: what was given, what is to be read now
    given: u64,
    ready: (u64, u64),
    reads: u32,
    closed: bool,
}

static STANDS: Mutex<Vec<Stand>> = Mutex::new(vec![]);
type Conf = [i32; 4];
const AD2: [Conf; 3] = [[2, 16, 8192, 4096], [2, 16, 16384, 1024], [2, 16, 512, 16384]];
const DD: [Conf; 1] = [[0, 40, 0, 1 << 20]];
/// (serial, kind, name, its configurations, open elsewhere)
const THERE: [(&str, i32, &str, &[Conf], bool); 14] = [
    ("USED", 10, "Analog Discovery 3", &AD2, true),
    ("MIXED", 3, "Analog Discovery 2", &AD2, false),
    ("LONG", 3, "Analog Discovery 2", &AD2, false),
    ("RANGE", 3, "Analog Discovery 2", &AD2, false),
    ("NEVER", 3, "Analog Discovery 2", &AD2, false),
    ("DIGITAL", 4, "Digital Discovery", &DD, false),
    ("WHOLE", 3, "Analog Discovery 2", &AD2, false),
    ("LATE", 3, "Analog Discovery 2", &AD2, false),
    ("BROKEN", 3, "Analog Discovery 2", &AD2, false),
    ("PROBE", 3, "Analog Discovery 2", &AD2, false),
    ("PIN", 3, "Analog Discovery 2", &AD2, false),
    ("EARLY", 3, "Analog Discovery 2", &AD2, false),
    ("OFTEN", 3, "Analog Discovery 2", &AD2, false),
    ("NOPIN", 3, "Analog Discovery 2", &AD2, false),
];

fn with<T>(h: i32, f: impl FnOnce(&mut Stand) -> T) -> T {
    let mut all = STANDS.lock().unwrap_or_else(|e| e.into_inner());
    let s = &mut all[h as usize - 1];
    assert!(!s.closed, "a call after DeviceClose");
    f(s)
}
fn last(serial: &str) -> Stand {
    let all = STANDS.lock().unwrap_or_else(|e| e.into_inner());
    all.iter()
        .rev()
        .find(|s| THERE[s.index].0 == serial)
        .expect("opened")
        .clone()
}
fn put(s: &str, to: *mut c_char) -> i32 {
    assert!(s.len() < 32 || s.starts_with("Device"));
    // SAFETY: room for 32 characters, or 512 for what went wrong
    unsafe {
        std::ptr::copy_nonoverlapping(s.as_ptr().cast(), to, s.len());
        *to.add(s.len()) = 0;
    }
    1
}
/// high at so many samples from the trigger
fn square(from_trigger: i64) -> bool {
    from_trigger.div_euclid(50) % 2 == 0
}

impl Stand {
    fn clock(&self) -> f64 {
        if THERE[self.index].1 == 4 { 800e6 } else { 100e6 }
    }
    fn room(&self) -> i32 {
        THERE[self.index].3[self.config][3] / (self.bits.max(8) / if THERE[self.index].1 == 4 { 8 } else { 16 }).max(1)
    }
    /// The trigger comes: what waits for another's is to have said that it does.
    fn fire(&mut self, by: u8) {
        for (i, own) in [(&self.logic, 3), (&self.analog, 2)] {
            assert!(!i.on || own == by || i.polls >= 2, "not armed yet");
        }
        self.fired = true;
    }
    fn state(&mut self, analog: bool) -> u8 {
        let i = if analog { &mut self.analog } else { &mut self.logic };
        i.polls += 1;
        let (on, early, source) = (i.on, i.polls < 2, i.source);
        // an edge on the pin while the other is not ready yet: once, or whenever it can
        let most = [("EARLY", 1), ("OFTEN", u32::MAX)];
        let most = most.iter().find(|m| m.0 == THERE[self.index].0).map_or(0, |m| m.1);
        if source == 11 && i.polls == 2 && self.logic.on != self.analog.on && self.early < most {
            self.early += 1;
            if analog {
                self.analog.alone = true
            } else {
                self.logic.alone = true
            }
        }
        let alone = if analog { self.analog.alone } else { self.logic.alone };
        if self.logic.on && source == 3 || self.analog.on && source == 2 || on && source == 11 {
            self.looked += 1;
            if self.looked > 3 && THERE[self.index].0 != "NEVER" && !self.fired {
                self.fire(source);
            }
        }
        match on && !early {
            false => 4,
            true if self.fired || alone || source == 0 => 2,
            true => 1,
        }
    }
}

macro_rules! fake {
    ($(fn $name:ident($($a:ident: $t:ty),*) $body:block)*) => {
        fn find(name: &str) -> Option<*const c_void> {
            $(if name == concat!("FDwf", stringify!($name)) {
                unsafe extern "C" fn f($($a: $t),*) -> i32 { $body }
                return Some(f as unsafe extern "C" fn($($t),*) -> i32 as *const c_void);
            })*
            None
        }
    };
}

/// Written where the call says.
macro_rules! to {
    ($($p:expr => $v:expr),+) => {{ $(unsafe { *$p = $v };)+ 1 }};
}

fake! {
    fn GetLastErrorMsg(to: *mut c_char) { put("Device communication failed\n", to) }
    fn GetVersion(to: *mut c_char) { put("3.22.2", to) }
    fn Enum(what: i32, n: *mut i32) { assert_eq!(what, 0); to!(n => THERE.len() as i32) }
    fn EnumDeviceType(k: i32, id: *mut i32, rev: *mut i32) { to!(id => THERE[k as usize].1, rev => 1) }
    fn EnumDeviceIsOpened(k: i32, to: *mut i32) { to!(to => THERE[k as usize].4 as i32) }
    fn EnumDeviceName(k: i32, to: *mut c_char) { put(THERE[k as usize].2, to) }
    fn EnumSN(k: i32, to: *mut c_char) { put(&format!("SN:{}", THERE[k as usize].0), to) }
    // (what is said of a configuration is of the device it was asked of last: here they say it themselves)
    fn EnumConfig(k: i32, n: *mut i32) {
        ASKED.with(|a| a.set(k as usize));
        to!(n => THERE[k as usize].3.len() as i32)
    }
    fn EnumConfigInfo(c: i32, what: i32, to: *mut i32) {
        let of = THERE[ASKED.with(|a| a.get())].3[c as usize];
        to!(to => of[[1, 4, 7, 9].iter().position(|w| *w == what).unwrap()])
    }
    fn DeviceConfigOpen(k: i32, config: i32, h: *mut i32) {
        let mut all = STANDS.lock().unwrap_or_else(|e| e.into_inner());
        let index = k as usize;
        assert!(all.iter().all(|s| s.closed || s.index != index), "open already");
        all.push(Stand { index, config: config as usize, bits: 16, divider: 1, ..Stand::default() });
        to!(h => all.len() as i32)
    }
    fn DeviceClose(h: i32) { with(h, |s| s.closed = true); 1 }
    fn DeviceAutoConfigureSet(h: i32, on: i32) { assert_eq!(on, 0); with(h, |_| 1) }
    fn DeviceTriggerInfo(h: i32, to: *mut i32) {
        with(h, |s| to!(to => if THERE[s.index].0 == "NOPIN" { 0xF } else { 0x180F }))
    }
    fn DeviceTriggerPC(h: i32) {
        with(h, |s| { assert_eq!((s.logic.source, s.analog.source), (1, 1)); s.fire(1); 1 })
    }

    fn DigitalInReset(h: i32) { with(h, |s| { s.logic = One::default(); s.masks = None; 1 }) }
    fn DigitalInInternalClockInfo(h: i32, hz: *mut f64) { with(h, |s| to!(hz => s.clock())) }
    fn DigitalInInputOrderSet(h: i32, dio_first: i32) { with(h, |s| (dio_first == 0 && THERE[s.index].1 == 4) as i32) }
    fn DigitalInDividerInfo(h: i32, most: *mut u32) { with(h, |_| to!(most => 1 << 31)) }
    fn DigitalInDividerSet(h: i32, by: u32) { with(h, |s| { s.divider = by; 1 }) }
    fn DigitalInDividerGet(h: i32, by: *mut u32) { with(h, |s| to!(by => s.divider)) }
    fn DigitalInSampleFormatSet(h: i32, bits: i32) { with(h, |s| { s.bits = bits; 1 }) }
    fn DigitalInSampleFormatGet(h: i32, bits: *mut i32) { with(h, |s| to!(bits => s.bits)) }
    fn DigitalInBufferSizeInfo(h: i32, most: *mut i32) { with(h, |s| to!(most => s.room())) }
    fn DigitalInBufferSizeSet(h: i32, n: i32) { with(h, |s| { assert!(n <= s.room()); s.logic.n = n; 1 }) }
    fn DigitalInAcquisitionModeSet(h: i32, mode: i32) { with(h, |s| { s.logic.mode = mode; 1 }) }
    fn DigitalInTriggerSourceSet(h: i32, source: u8) { with(h, |s| { s.logic.source = source; 1 }) }
    fn DigitalInTriggerPositionSet(h: i32, n: u32) { with(h, |s| { s.logic.position = n as f64; 1 }) }
    fn DigitalInTriggerSlopeSet(h: i32, how: i32) { with(h, |s| { s.slope = how; 1 }) }
    fn DigitalInTriggerPrefillSet(h: i32, n: u32) { with(h, |s| { s.prefill = n; 1 }) }
    fn DigitalInTriggerAutoTimeoutSet(h: i32, s: f64) { assert_eq!(s, 0.0); with(h, |_| 1) }
    fn DigitalInTriggerSet(h: i32, low: u32, high: u32, rise: u32, fall: u32) {
        with(h, |s| { s.masks = Some([low, high, rise, fall]); 1 })
    }
    fn DigitalInConfigure(h: i32, again: i32, start: i32) {
        assert_eq!(again, start);
        with(h, |s| {
            (s.logic.on, s.logic.polls, s.logic.alone) = (start != 0, 0, false);
            if start != 0 { (s.fired, s.looked, s.given, s.reads) = (false, 0, 0, 0) }
            1
        })
    }
    fn DigitalInStatus(h: i32, read: i32, to: *mut u8) {
        with(h, |s| {
            if s.logic.mode != 3 {
                let state = s.state(false);
                assert!(read == 0 || state == 2);
                return to!(to => state);
            }
            s.reads += 1;
            if s.reads == 5 && THERE[s.index].0 == "BROKEN" { return 0 }
            let late = s.reads == 3 && THERE[s.index].0 == "LATE";
            let left = if s.logic.position > 0.0 { s.logic.position as u64 - s.given } else { u64::MAX };
            // (every other time there is nothing yet)
            let lost = if late { 500.min(left) } else { 0 };
            let have = if s.reads.is_multiple_of(2) { 0 } else { 1000.min(left - lost) };
            s.ready = (have, lost);
            to!(to => if left == 0 { 2 } else { 3 })
        })
    }
    fn DigitalInStatusRecord(h: i32, have: *mut i32, lost: *mut i32, bad: *mut i32) {
        with(h, |s| {
            let (n, gone) = s.ready;
            s.given += gone;
            if n == 0 { s.given += n }
            to!(have => n as i32, lost => gone as i32, bad => if gone > 0 { 20 } else { 0 })
        })
    }
    fn DigitalInStatusData(h: i32, to: *mut c_void, bytes: i32) {
        with(h, |s| {
            let step = s.bits as usize / 8;
            // SAFETY: so much room, as the call says
            let to = unsafe { std::slice::from_raw_parts_mut(to.cast::<u8>(), bytes as usize) };
            let n = bytes as usize / step;
            if s.logic.mode == 3 {
                assert_eq!(n as u64, s.ready.0);
                for (k, b) in to.chunks_mut(step).enumerate() {
                    let v = if s.ready.1 > 0 && k < 20 { 0xFFFF } else { s.given + k as u64 };
                    b.copy_from_slice(&v.to_le_bytes()[..step]);
                }
                s.given += n as u64;
                return 1;
            }
            assert_eq!(n, s.logic.n as usize);
            let at = if s.logic.source == 0 { 0 } else { n as i64 - s.logic.position as i64 };
            for (k, b) in to.chunks_mut(step).enumerate() {
                let v = if square(k as i64 - at) { 0x201u32 } else { 0x200 };
                b.copy_from_slice(&v.to_le_bytes()[..step]);
            }
            1
        })
    }

    fn AnalogInReset(h: i32) { with(h, |s| { (s.analog, s.ranges) = (One::default(), [Some(5.0); 2]); 1 }) }
    fn AnalogInFrequencyInfo(h: i32, least: *mut f64, most: *mut f64) { with(h, |_| to!(least => 0.02, most => 100e6)) }
    fn AnalogInFrequencySet(h: i32, hz: f64) { with(h, |s| { s.hz = 100e6 / (100e6 / hz).round(); 1 }) }
    fn AnalogInFrequencyGet(h: i32, hz: *mut f64) { with(h, |s| to!(hz => s.hz)) }
    fn AnalogInBufferSizeInfo(h: i32, least: *mut i32, most: *mut i32) {
        with(h, |s| to!(least => 16, most => THERE[s.index].3[s.config][2]))
    }
    fn AnalogInBufferSizeSet(h: i32, n: i32) { with(h, |s| { s.analog.n = n; 1 }) }
    fn AnalogInAcquisitionModeSet(h: i32, mode: i32) { assert_eq!(mode, 0); with(h, |_| 1) }
    fn AnalogInChannelRangeSteps(h: i32, to: *mut f64, n: *mut i32) {
        with(h, |_| to!(to => 50.0, to.add(1) => 5.0, n => 2))
    }
    fn AnalogInChannelEnableSet(h: i32, ch: i32, on: i32) {
        with(h, |s| { s.ranges[ch as usize] = (on != 0).then_some(5.0); 1 })
    }
    fn AnalogInChannelOffsetSet(h: i32, ch: i32, v: f64) { assert_eq!(v, 0.0); with(h, |_| (ch < 2) as i32) }
    fn AnalogInChannelRangeSet(h: i32, ch: i32, v: f64) { with(h, |s| { s.ranges[ch as usize] = Some(v); 1 }) }
    fn AnalogInTriggerSourceSet(h: i32, source: u8) { with(h, |s| { s.analog.source = source; 1 }) }
    fn AnalogInTriggerPositionSet(h: i32, at: f64) { with(h, |s| { s.analog.position = at; 1 }) }
    fn AnalogInTriggerPositionStatus(h: i32, at: *mut f64) { with(h, |s| to!(at => s.analog.position)) }
    fn AnalogInTriggerAutoTimeoutSet(h: i32, s: f64) { assert_eq!(s, 0.0); with(h, |_| 1) }
    fn AnalogInTriggerTypeSet(h: i32, what: i32) { assert_eq!(what, 0); with(h, |_| 1) }
    fn AnalogInTriggerChannelSet(h: i32, ch: i32) { with(h, |s| { s.edge.0 = ch; 1 }) }
    fn AnalogInTriggerLevelSet(h: i32, v: f64) { with(h, |s| { s.edge.1 = v; 1 }) }
    fn AnalogInTriggerConditionSet(h: i32, how: i32) { with(h, |s| { s.edge.2 = how; 1 }) }
    fn AnalogInConfigure(h: i32, again: i32, start: i32) {
        assert_eq!(again, start);
        with(h, |s| {
            (s.analog.on, s.analog.polls, s.analog.alone) = (start != 0, 0, false);
            if start != 0 { (s.fired, s.looked) = (false, 0) }
            1
        })
    }
    fn AnalogInStatus(h: i32, read: i32, to: *mut u8) {
        with(h, |s| { let state = s.state(true); assert!(read == 0 || state == 2); to!(to => state) })
    }
    fn AnalogInStatusData(h: i32, ch: i32, to: *mut f64, n: i32) {
        with(h, |s| {
            assert_eq!(n, s.analog.n);
            let most = s.ranges[ch as usize].expect("on") / 2.0;
            // SAFETY: so much room, as the call says
            for (k, v) in unsafe { std::slice::from_raw_parts_mut(to, n as usize) }.iter_mut().enumerate() {
                let t = if s.analog.source == 0 { k as f64 } else {
                    s.analog.position * s.hz + k as f64 - n as f64 / 2.0
                };
                let high = square(t.round() as i64) != (s.analog.source == 2 && s.edge.2 == 1);
                *v = (if ch == 1 { 2.6 } else if high { 2.0 } else { -1.0f64 }).clamp(-most, most);
            }
            1
        })
    }
}

thread_local! {
    static ASKED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn digilent() -> Digilent {
    Digilent {
        library: || Some(Arc::new(Api { of: Of::StandIn(find) })),
    }
}
fn device(address: &str) -> Box<dyn Device> {
    digilent().open(address, &Open::new("test")).unwrap()
}
fn request(logic: &[&str], analog: &[&str], hz: u64, n: u64) -> Request {
    let same = |id: &&str| (id.to_string(), id.to_string());
    let mut r = Request::new(logic.iter().map(same).collect(), hz, n);
    r.analog = analog.iter().map(|id| (id.to_string(), id.to_string(), None)).collect();
    r
}
fn trigger(r: &mut Request, line: &str, how: &str, volts: Option<f64>) {
    r.trigger = Some((line.into(), how.into()));
    r.trigger_volts = volts;
}
fn bit(c: &Chan, k: usize) -> u8 {
    let Chan::Bits { data: Data::Mem(b), .. } = c else {
        panic!("bits")
    };
    b[k / 8] >> (k % 8) & 1
}
fn volt(c: &Chan, k: usize) -> f64 {
    let Chan::Analog(a) = c else { panic!("volts") };
    let raw = u32::from_le_bytes(a.data[k * 4..k * 4 + 4].try_into().unwrap());
    (raw as i64 - a.zero.unwrap()) as f64 * a.scale_nv.unwrap() as f64 * 1e-9
}
fn whole(c: &Chan) -> bool {
    let Chan::Analog(a) = c else { panic!("volts") };
    a.t0 == wireskein_capture::ratio::Ratio::new(0, 1)
}

#[test]
fn those_connected_are_listed_and_one_that_is_open_said_so() {
    let all = digilent().list().unwrap();
    assert_eq!(all.len(), THERE.len());
    assert_eq!(
        (&*all[1].source, &*all[1].label),
        ("digilent:MIXED", "Analog Discovery 2 MIXED")
    );
    let none = Digilent { library: || None };
    assert!(none.list().unwrap().is_empty());
    let why = |d: &Digilent, a: &str| d.open(a, &Open::new("test")).err().unwrap().to_string();
    assert!(why(&none, "").contains("WaveForms is not installed"));
    assert!(why(&digilent(), "X").contains("no X found"));
    assert!(why(&digilent(), "USED").contains("another program has the USED open"));
}

#[test]
fn lines_and_voltages_have_one_trigger_whichever_of_them_finds_it() {
    let mut d = device("MIXED");
    let c = d.caps().unwrap();
    assert_eq!(c.lines.len(), 18);
    assert_eq!(
        c.memory.as_ref().unwrap().limits,
        [RateLimit {
            lines: 16,
            max_hz: 100_000_000
        }]
    );

    let mut r = request(&["D0", "D9"], &["CH1", "CH2"], 1_000_000, 1001);
    trigger(&mut r, "D0", "rise", None);
    r.pretrigger = Some(210);
    let got = d.capture(&r, &Ctl::new()).unwrap();
    assert_eq!(got.tick_hz, (1_000_000, 1));
    assert_eq!(
        (got.samples, got.meta["trigger_tick"].as_i64()),
        (Some(1001), Some(210))
    );
    let edges = |got: &Acquired, l: usize, a: usize, before: usize| {
        let c = &got.channels;
        assert_eq!([bit(&c[l], before - 1), bit(&c[l], before)], [0, 1]);
        assert!(whole(&c[a]));
        [volt(&c[a], before - 1), volt(&c[a], before)]
    };
    assert_eq!(edges(&got, 0, 2, 210), [-1.0, 2.0]);
    assert_eq!([bit(&got.channels[1], 0), bit(&got.channels[1], 1000)], [1, 1]);
    assert!((volt(&got.channels[3], 5) - 2.6).abs() < 1e-6);
    let s = last("MIXED");
    assert_eq!(
        (s.masks, s.prefill, s.logic.source, s.analog.source),
        (Some([0, 0, 1, 0]), 210, 3, 3)
    );

    // the analog input finds it: the lines wait for it
    let mut r = request(&["D0"], &["CH1"], 1_000_000, 1000);
    trigger(&mut r, "CH1", "rise", Some(0.5));
    r.pretrigger = Some(100);
    let got = d.capture(&r, &Ctl::new()).unwrap();
    assert_eq!(edges(&got, 0, 1, 100), [-1.0, 2.0]);
    let s = last("MIXED");
    assert_eq!((s.edge, s.masks, s.ranges), ((0, 0.5, 0), None, [Some(50.0), None]));

    // no trigger: both at once
    let got = d
        .capture(&request(&["D0"], &["CH1"], 1_000_000, 1000), &Ctl::new())
        .unwrap();
    assert_eq!((bit(&got.channels[0], 0), volt(&got.channels[1], 0)), (1, 2.0));
    assert!(got.meta.get("trigger_tick").is_none());

    // voltages alone
    let mut r = request(&[], &["CH1"], 3_000_000, 999);
    trigger(&mut r, "CH1", "fall", Some(0.5));
    r.pretrigger = Some(100);
    let got = d.capture(&r, &Ctl::new()).unwrap();
    assert_eq!((got.samples, whole(&got.channels[0])), (Some(999), true));
    assert_eq!([volt(&got.channels[0], 99), volt(&got.channels[0], 100)], [2.0, -1.0]);
    drop(d);
    assert!(last("MIXED").closed);
}

#[test]
fn its_trigger_pin_starts_the_lines_and_the_voltages_at_one_edge() {
    let both = |how: &str| {
        let mut r = request(&["D0"], &["CH1"], 1_000_000, 1000);
        trigger(&mut r, "EXT", how, None);
        r.pretrigger = Some(100);
        r
    };
    let mut d = device("PIN");
    assert_eq!(d.caps().unwrap().external, Some(External { volts: None }));
    let got = d.capture(&both("fall"), &Ctl::new()).unwrap();
    assert_eq!(
        (got.samples, got.meta["trigger_tick"].as_i64()),
        (Some(1000), Some(100))
    );
    assert_eq!([bit(&got.channels[0], 99), bit(&got.channels[0], 100)], [0, 1]);
    assert_eq!([volt(&got.channels[1], 99), volt(&got.channels[1], 100)], [-1.0, 2.0]);
    let s = last("PIN");
    assert_eq!(
        (s.logic.source, s.analog.source, s.slope, s.edge.2, s.masks),
        (11, 11, 1, 1, None)
    );
    // digital lines alone; its level is its own
    let mut r = request(&["D0"], &[], 1_000_000, 1000);
    trigger(&mut r, "EXT", "rise", None);
    d.capture(&r, &Ctl::new()).unwrap();
    assert_eq!(last("PIN").slope, 0);
    r.trigger_volts = Some(1.5);
    let why = d.capture(&r, &Ctl::new()).err().unwrap().to_string();
    assert!(why.contains("a level of its own"), "{why}");

    // an edge that came between the two starts: both again, for the next one
    device("EARLY").capture(&both("rise"), &Ctl::new()).unwrap();
    assert_eq!(last("EARLY").early, 1);
    let why = device("OFTEN").capture(&both("rise"), &Ctl::new()).err().unwrap();
    assert!(why.to_string().contains("come too often"), "{why}");
    let s = last("OFTEN");
    assert!(!s.logic.on && !s.analog.on);

    let mut d = device("NOPIN");
    assert_eq!(d.caps().unwrap().external, None);
    let why = d.capture(&both("rise"), &Ctl::new()).err().unwrap().to_string();
    assert!(why.contains("no external trigger input"), "{why}");
}

#[test]
fn the_configuration_that_holds_the_samples_is_taken() {
    let mut d = device("LONG");
    let mut take = |logic: &[&str], analog: &[&str], n| {
        let got = d.capture(&request(logic, analog, 1_000_000, n), &Ctl::new());
        (
            got.map(|g| g.samples.unwrap()).map_err(|e| e.to_string()),
            last("LONG").config,
        )
    };
    assert_eq!(take(&["D0"], &[], 4096), (Ok(4096), 0));
    assert_eq!(take(&["D0"], &[], 16384), (Ok(16384), 2));
    assert_eq!(take(&["D0"], &["CH2"], 1000), (Ok(1000), 0));
    assert_eq!(take(&[], &["CH1"], 16000), (Ok(16000), 1));
    let (why, _) = take(&["D0"], &["CH1"], 9000);
    assert_eq!(
        why.unwrap_err(),
        "digilent: 9000 samples: the device holds 1024 of its digital lines"
    );
    let (why, _) = take(&["D0"], &[], 20000);
    assert!(why.unwrap_err().contains("16384"));
}

#[test]
fn an_inputs_range_is_the_addresss_or_the_requests() {
    let mut d = device("RANGE?range=25&CH2=2.5");
    let c = d.caps().unwrap();
    let of = |k: &str| c.options.iter().find(|o| o.key == k).unwrap().default.clone();
    assert_eq!([of("range_ch1"), of("range_ch2")], [json!("25"), json!("2.5")]);
    let mut r = request(&[], &["CH1", "CH2"], 1_000_000, 500);
    r.set_option("range_ch1", &json!("2.5")).unwrap();
    let got = d.capture(&r, &Ctl::new()).unwrap();
    assert_eq!(last("RANGE").ranges, [Some(5.0), Some(5.0)]);
    assert_eq!(got.meta["probe"]["range_v"], json!({"CH1": 2.5, "CH2": 2.5}));
    assert_eq!(
        got.meta["capture_notes"],
        json!(["CH2: reached ±2.5 V, the range of CH2: past it, it is cut there"])
    );
    let mut why = |r: &Request| d.capture(r, &Ctl::new()).err().unwrap().to_string();
    let mut r = request(&[], &["CH2"], 1_000_000, 500);
    trigger(&mut r, "CH2", "rise", Some(3.0));
    assert!(why(&r).contains("past the input's range (±2.5 V)"));
    let mut r = request(&[], &["CH1"], 1_000_000, 500);
    r.analog[0].2 = Some(3);
    assert!(why(&r).contains("digilent:?CH1=2.5"));
    drop(d);
    for bad in ["RANGE?CH1=3", "RANGE?CH3=25", "RANGE?coupling=ac"] {
        assert!(digilent().open(bad, &Open::new("test")).is_err(), "{bad}");
    }
}

#[test]
fn a_probe_that_divides_is_undone() {
    let mut d = device("PROBE?range=2.5&probe=10&probe_CH2=1");
    let c = d.caps().unwrap();
    let of = |k: &str| c.options.iter().find(|o| o.key == k).unwrap().default.clone();
    assert_eq!([of("probe_ch1"), of("probe_ch2")], [json!("10"), json!("1")]);
    // the volts are those at the tip, in the recording and in the trigger; the input's range is as asked
    let mut r = request(&[], &["CH1", "CH2"], 1_000_000, 500);
    trigger(&mut r, "CH1", "rise", Some(5.0));
    r.pretrigger = Some(100);
    let got = d.capture(&r, &Ctl::new()).unwrap();
    let s = last("PROBE");
    assert_eq!((s.ranges, s.edge.1), ([Some(5.0), Some(5.0)], 0.5));
    assert_eq!([volt(&got.channels[0], 99), volt(&got.channels[0], 100)], [-10.0, 20.0]);
    assert_eq!(got.meta["probe"]["range_v"], json!({"CH1": 25.0, "CH2": 2.5}));
    assert_eq!(got.meta["probe"]["divided_by"], json!({"CH1": 10.0, "CH2": 1.0}));
    let mut why = |r: &Request| d.capture(r, &Ctl::new()).err().unwrap().to_string();
    trigger(&mut r, "CH1", "rise", Some(26.0));
    assert!(why(&r).contains("past the input's range (±25 V)"));
    // on the input that is cut
    let mut r = request(&[], &["CH2"], 1_000_000, 500);
    r.set_option("probe_ch2", &json!("100")).unwrap();
    let got = d.capture(&r, &Ctl::new()).unwrap();
    assert_eq!(
        got.meta["capture_notes"],
        json!(["CH2: reached ±250 V, the range of CH2 with its 100x probe: past it, it is cut there"])
    );
    drop(d);
    for bad in ["PROBE?probe=3", "PROBE?probe_CH3=10", "PROBE?probe_=10"] {
        assert!(digilent().open(bad, &Open::new("test")).is_err(), "{bad}");
    }
}

#[test]
fn a_digital_discovery_goes_faster_with_fewer_lines() {
    let mut d = device("DIGITAL");
    let c = d.caps().unwrap();
    assert_eq!((c.lines.len(), &*c.lines[31].id), (32, "D31"));
    let limits = c.memory.unwrap().limits;
    assert_eq!(
        limits.iter().map(|l| (l.lines, l.max_hz)).collect::<Vec<_>>(),
        [(8, 800_000_000), (16, 400_000_000), (32, 200_000_000)]
    );
    let got = d
        .capture(&request(&["D0"], &[], 800_000_000, 1 << 20), &Ctl::new())
        .unwrap();
    assert_eq!((got.tick_hz, last("DIGITAL").bits), ((800_000_000, 1), 8));
    let got = d
        .capture(&request(&["D9", "D0"], &[], 30_000_000, 1000), &Ctl::new())
        .unwrap();
    // (800 MHz / 27)
    assert_eq!((got.tick_hz, last("DIGITAL").bits), ((800_000_000, 27), 16));
    assert_eq!([bit(&got.channels[0], 60), bit(&got.channels[1], 60)], [1, 0]);
    let why = d.capture(&request(&["D9"], &[], 800_000_000, 1000), &Ctl::new());
    assert!(why.err().unwrap().to_string().contains("400000000 Hz at most"));
}

fn streamed(of: &str, n: u64, stop: bool) -> Result<Acquired> {
    let all: Vec<String> = (0..16).map(|k| format!("D{k}")).collect();
    let ids: Vec<&str> = all.iter().map(String::as_str).collect();
    let mut r = request(&ids, &[], 1_000_000, n);
    r.mode = Mode::Stream;
    r.duration_s = Some(r.samples as f64 * 1e-6);
    r.on_loss_stop = stop;
    device(of).capture(&r, &Ctl::new())
}
/// The counts of a part of a stream.
fn counts(p: &wireskein_capture::parts::Part) -> Vec<u16> {
    let bits: Vec<Vec<u8>> = p
        .channels
        .iter()
        .map(|c| match c {
            Chan::Bits { data, .. } => data.bytes().unwrap(),
            _ => panic!("bits"),
        })
        .collect();
    let n = match &p.channels[0] {
        Chan::Bits { n, .. } => *n as usize,
        _ => 0,
    };
    let at = |k: usize| {
        bits.iter()
            .enumerate()
            .map(|(b, d)| ((d[k / 8] >> (k % 8) & 1) as u16) << b)
            .sum()
    };
    (0..n).map(at).collect()
}

#[test]
fn a_stream_is_every_sample_and_what_was_lost_is_said() {
    let got = streamed("WHOLE", 50_500, true).unwrap();
    let parts = got.parts.as_ref().unwrap();
    assert_eq!((parts.len(), got.lost.len(), got.tick_hz), (1, 0, (1_000_000, 1)));
    assert!(counts(&parts[0]).into_iter().eq(0..50_500));
    let s = last("WHOLE");
    assert_eq!(
        (s.logic.mode, s.logic.position, s.logic.on, s.config),
        (3, 50_500.0, false, 2)
    );
    std::fs::remove_dir_all(got.temp_dir.unwrap()).unwrap();

    // 500 not kept by the device, and the 20 after them not to be relied on
    let got = streamed("LATE", 10_000, false).unwrap();
    let parts = got.parts.as_ref().unwrap();
    assert_eq!((parts.len(), got.lost.len()), (2, 1));
    assert!(counts(&parts[0]).into_iter().eq(0..1000));
    assert!(counts(&parts[1]).into_iter().eq(1520..10_000));
    std::fs::remove_dir_all(got.temp_dir.unwrap()).unwrap();

    let got = streamed("BROKEN", 10_000, true).unwrap();
    assert_eq!((got.lost.len(), &got.meta["ended_by"]), (1, &json!("link")));
    assert!(counts(&got.parts.as_ref().unwrap()[0]).into_iter().eq(0..2000));
    assert!(
        got.lost[0].reason.contains("Device communication failed"),
        "{}",
        got.lost[0].reason
    );
    std::fs::remove_dir_all(got.temp_dir.unwrap()).unwrap();
}

#[test]
fn what_it_does_not_do_is_refused_and_a_trigger_that_does_not_come_ends_it() {
    let mut d = device("NEVER");
    let mut why = |r: &Request| d.capture(r, &Ctl::new()).err().unwrap().to_string();
    let mut r = request(&["D0"], &["CH1"], 1_000_000, 1000);
    trigger(&mut r, "D0", "rise", None);
    r.timeout_s = 0.05;
    assert!(why(&r).contains("no trigger came in 0.05 s"));
    let s = last("NEVER");
    assert!(!s.logic.on && !s.analog.on);
    let mut r = request(&["D0"], &["CH1"], 1_000_000, 1000);
    r.mode = Mode::Stream;
    r.duration_s = Some(r.samples as f64 * 1e-6);
    assert!(why(&r).contains("a stream is of digital lines only"));
    assert!(why(&request(&["D16"], &[], 1_000_000, 1000)).contains("D16"));
    assert!(why(&request(&[], &["CH1"], 1_000_000_000, 1000)).contains("100000000 Hz at most"));
}
