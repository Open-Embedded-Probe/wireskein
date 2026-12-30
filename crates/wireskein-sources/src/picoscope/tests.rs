//! The driver against a stand-in for PicoSDK: its functions, of the types the programmer's guides give them, of
//! scopes whose serial numbers say what they are. Every input has a square wave of 1000 samples a period, its edge at
//! the trigger; D9 is steady high, B steady at 2.5 V.

use super::api::{Of, SERIES};
use super::*;
use std::ffi::{CStr, c_char, c_void};
use std::sync::Mutex;

#[derive(Default, Clone)]
struct Stand {
    serial: String,
    variant: &'static str,
    analog: [Option<(i32, i32)>; INPUTS],
    ports: [Option<i16>; 2],
    resolution: i32,
    /// SetSimpleTrigger's: its input, its level, its direction
    simple: Option<(i32, i16, i32)>,
    digital: Option<(i32, i32)>,
    /// the digital lines are among the conditions
    condition: bool,
    rooms: HashMap<i32, (usize, i32)>,
    block: Option<(i32, i32, u32)>,
    polls: u32,
    stops: u32,
    powered: Option<u32>,
    closed: bool,
}

static STANDS: Mutex<Vec<Stand>> = Mutex::new(vec![]);
const FULL: i16 = 32512;
const MEMORY: i32 = 4_000_000;

/// (serial, series, variant): the first of a series is what a scope of no name is
const THERE: [(&str, u8, &str); 11] = [
    ("T2/mso", 2, "2206BMSO"),
    ("T3/first", 3, "3206DMSO"),
    ("T3/never", 3, "3206DMSO"),
    ("T3/power", 3, "3406DMSO"),
    ("T3/over", 3, "3206DMSO"),
    ("T3/plain", 3, "3206B"),
    ("T3/long", 3, "3206DMSO"),
    ("T4/eight", 4, "4824A"),
    ("T4/probes", 4, "4444"),
    ("T5/mso", 5, "5444DMSO"),
    ("T5/bits", 5, "5444DMSO"),
];

fn with<T>(h: i16, f: impl FnOnce(&mut Stand) -> T) -> T {
    let mut all = STANDS.lock().unwrap_or_else(|e| e.into_inner());
    let s = &mut all[h as usize - 1];
    assert!(!s.closed, "a call after CloseUnit");
    f(s)
}
fn last(serial: &str) -> Stand {
    let all = STANDS.lock().unwrap_or_else(|e| e.into_inner());
    all.iter().rev().find(|s| s.serial == serial).expect("opened").clone()
}

impl Stand {
    fn on(&self) -> usize {
        self.analog.iter().flatten().count() + self.ports.iter().flatten().count()
    }
    fn ns(&self, series: u8, n: u32) -> Option<f64> {
        if series == 4 {
            return Some(12.5 * (n as f64 + 1.0));
        }
        let first = if self.resolution >= 2 {
            3
        } else {
            [0, 1, 2, 2][self.on().clamp(1, 4) - 1]
        };
        let by = if series == 2 { 2.0 } else { 1.0 };
        (n >= first).then(|| {
            by * if n < 3 {
                (1u32 << n) as f64
            } else {
                (n - 2) as f64 * 8.0
            }
        })
    }
    /// 1 or 0 at sample `k` of what the square wave is
    fn square(&self, k: i64) -> bool {
        let before = self.block.unwrap().0 as i64;
        let falls = self.simple.is_some_and(|s| s.2 == 3) || self.digital.is_some_and(|d| d.1 == 4);
        ((k - before).div_euclid(500) % 2 == 0) != falls
    }
    fn sample(&self, source: i32, k: i64) -> i16 {
        let volts = |v: f64, ch: usize| {
            let range = RANGES[self.analog[ch].expect("on").1 as usize].1;
            (v / range).clamp(-1.0, 1.0) * FULL as f64
        };
        match source {
            1 => volts(2.5, 1).round() as i16,
            0 | 2..=7 => volts(if self.square(k) { 2.0 } else { -1.0 }, source as usize).round() as i16,
            // (the upper eight bits are no one's)
            0x80 => 0x5500 | if self.square(k) { 0x01 } else { 0 },
            0x81 => 0x5500 | 0x02 | if self.square(k) { 0x01 } else { 0 },
            _ => panic!("{source}"),
        }
    }
}

unsafe extern "system" fn enumerate<const S: u8>(count: *mut i16, to: *mut c_char, len: *mut i16) -> u32 {
    let all: Vec<&str> = THERE.iter().filter(|t| t.1 == S).map(|t| t.0).collect();
    let s = all.join(",") + "\0";
    unsafe {
        assert!(s.len() <= *len as usize);
        std::ptr::copy_nonoverlapping(s.as_ptr().cast(), to, s.len());
        (*count, *len) = (all.len() as i16, s.len() as i16);
    }
    0
}
fn opened(series: u8, h: *mut i16, serial: *const c_char) -> u32 {
    let name = (!serial.is_null()).then(|| unsafe { CStr::from_ptr(serial) }.to_str().unwrap());
    let Some(t) = THERE.iter().find(|t| t.1 == series && name.is_none_or(|n| n == t.0)) else {
        unsafe { *h = 0 };
        return 3;
    };
    let mut all = STANDS.lock().unwrap_or_else(|e| e.into_inner());
    all.push(Stand {
        serial: t.0.into(),
        variant: t.2,
        // (those there are, on as they are when it is opened)
        analog: std::array::from_fn(|ch| (ch < inputs(t.2).0).then_some((1, 8))),
        ..Stand::default()
    });
    unsafe { *h = all.len() as i16 };
    if t.0 == "T3/power" { 0x11A } else { 0 }
}
unsafe extern "system" fn open<const S: u8>(h: *mut i16, serial: *const c_char) -> u32 {
    opened(S, h, serial)
}
unsafe extern "system" fn open5(h: *mut i16, serial: *const c_char, resolution: i32) -> u32 {
    assert_eq!(resolution, 0);
    opened(5, h, serial)
}
unsafe extern "system" fn power(h: i16, status: u32) -> u32 {
    with(h, |s| s.powered = Some(status));
    0
}
unsafe extern "system" fn close(h: i16) -> u32 {
    with(h, |s| s.closed = true);
    0
}
unsafe extern "system" fn info(h: i16, to: *mut c_char, len: i16, need: *mut i16, which: u32) -> u32 {
    let s = with(h, |s| match which {
        0 => "2.1.0.0".to_string(),
        3 => s.variant.to_string(),
        4 => s.serial.clone(),
        _ => panic!("{which}"),
    }) + "\0";
    unsafe {
        assert!(s.len() <= len as usize);
        std::ptr::copy_nonoverlapping(s.as_ptr().cast(), to, s.len());
        *need = s.len() as i16;
    }
    0
}
unsafe extern "system" fn resolution(h: i16, which: i32) -> u32 {
    with(h, |s| s.resolution = which);
    0
}
unsafe extern "system" fn channel(h: i16, ch: i32, on: i16, coupling: i32, range: i32, offset: f32) -> u32 {
    assert_eq!(offset, 0.0);
    with(h, |s| s.analog[ch as usize] = (on != 0).then_some((coupling, range)));
    0
}
unsafe extern "system" fn port(h: i16, port: i32, on: i16, level: i16) -> u32 {
    with(h, |s| s.ports[port as usize - 0x80] = (on != 0).then_some(level));
    0
}
unsafe extern "system" fn full(h: i16, to: *mut i16) -> u32 {
    with(h, |_| unsafe { *to = FULL });
    0
}
fn timebase(series: u8, h: i16, n: u32, samples: i32, ns: *mut f32, most: *mut i32) -> u32 {
    with(h, |s| {
        let Some(t) = s.ns(series, n) else { return 0x0E };
        let holds = MEMORY / s.on().next_power_of_two() as i32;
        unsafe { (*ns, *most) = (t as f32, holds) };
        if samples > holds { 0x1D } else { 0 }
    })
}
unsafe extern "system" fn timebase2<const S: u8>(
    h: i16,
    n: u32,
    samples: i32,
    ns: *mut f32,
    oversample: i16,
    most: *mut i32,
    segment: u32,
) -> u32 {
    assert_eq!((oversample, segment), (0, 0));
    timebase(S, h, n, samples, ns, most)
}
unsafe extern "system" fn timebase5<const S: u8>(
    h: i16,
    n: u32,
    samples: i32,
    ns: *mut f32,
    most: *mut i32,
    segment: u32,
) -> u32 {
    assert_eq!(segment, 0);
    timebase(S, h, n, samples, ns, most)
}
unsafe extern "system" fn simple(h: i16, on: i16, source: i32, level: i16, how: i32, delay: u32, auto: i16) -> u32 {
    assert_eq!((delay, auto), (0, 0));
    with(h, |s| {
        s.simple = (on != 0).then_some((source, level, how));
        s.condition = false;
    });
    0
}
unsafe extern "system" fn directions(h: i16, of: *const [i32; 2], n: i16) -> u32 {
    // (byte aligned, as the guides say)
    let d = (n > 0).then(|| unsafe { of.read_unaligned() }).map(|d| (d[0], d[1]));
    with(h, |s| s.digital = d);
    0
}
unsafe extern "system" fn conditions(h: i16, of: *const [i32; 8], n: i16) -> u32 {
    assert_eq!((n, unsafe { of.read_unaligned() }), (1, [0, 0, 0, 0, 0, 0, 0, 1]));
    with(h, |s| s.condition = true);
    0
}
unsafe extern "system" fn conditions5(h: i16, of: *const [i32; 2], n: i16, how: i32) -> u32 {
    let of = unsafe { of.read_unaligned() };
    with(h, |s| {
        assert_eq!((n, how, of), (1, 3, [0x80 + s.digital.unwrap().0 / 8, 1]));
        s.condition = true;
    });
    0
}
fn ran(h: i16, before: i32, after: i32, n: u32) -> u32 {
    with(h, |s| {
        // (a trigger's input is to be on)
        if let Some((d, _)) = s.digital {
            assert!(s.condition && s.ports[d as usize / 8].is_some());
        }
        if let Some((a, _, _)) = s.simple {
            assert!(s.analog[a as usize].is_some());
        }
        (s.block, s.polls) = (Some((before, after, n)), 0);
    });
    0
}
#[allow(clippy::too_many_arguments)]
unsafe extern "system" fn run(
    h: i16,
    before: i32,
    after: i32,
    n: u32,
    oversample: i16,
    ms: *mut i32,
    segment: u32,
    call: *mut c_void,
    with: *mut c_void,
) -> u32 {
    assert!(oversample == 0 && segment == 0 && call.is_null() && with.is_null());
    unsafe { *ms = 1 };
    ran(h, before, after, n)
}
#[allow(clippy::too_many_arguments)]
unsafe extern "system" fn run5(
    h: i16,
    before: i32,
    after: i32,
    n: u32,
    ms: *mut i32,
    segment: u32,
    call: *mut c_void,
    with: *mut c_void,
) -> u32 {
    assert!(segment == 0 && call.is_null() && with.is_null());
    unsafe { *ms = 1 };
    ran(h, before, after, n)
}
unsafe extern "system" fn ready(h: i16, to: *mut i16) -> u32 {
    let r = with(h, |s| {
        s.polls += 1;
        s.polls > 2 && s.serial != "T3/never"
    });
    unsafe { *to = r as i16 };
    0
}
unsafe extern "system" fn stop(h: i16) -> u32 {
    with(h, |s| s.stops += 1);
    0
}
unsafe extern "system" fn room(h: i16, source: i32, to: *mut i16, len: i32, segment: u32, mode: i32) -> u32 {
    assert_eq!((segment, mode, to.is_null()), (0, 0, len == 0));
    with(h, |s| {
        s.rooms.insert(source, (to as usize, len));
        s.rooms.retain(|_, r| r.1 > 0);
    });
    0
}
unsafe extern "system" fn values(
    h: i16,
    from: u32,
    n: *mut u32,
    ratio: u32,
    mode: i32,
    segment: u32,
    over: *mut i16,
) -> u32 {
    assert_eq!((ratio, mode, segment), (1, 0, 0));
    let s = with(h, |s| s.clone());
    let (before, after, _) = s.block.unwrap();
    let there = (before + after) as u32 - from;
    let give = unsafe { *n }.min(there).min(if s.serial == "T3/long" {
        1_500_000 - from
    } else {
        u32::MAX
    });
    let mut past = 0;
    for (source, (to, len)) in &s.rooms {
        let to = unsafe { std::slice::from_raw_parts_mut(*to as *mut i16, *len as usize) };
        for (k, v) in to[..give as usize].iter_mut().enumerate() {
            *v = s.sample(*source, from as i64 + k as i64);
        }
        if *source < 8 && to[..give as usize].iter().any(|v| v.abs() == FULL) {
            past |= 1 << source;
        }
    }
    unsafe { (*n, *over) = (give, past) };
    0
}

macro_rules! at {
    ($f:expr, $($t:ty),+) => { $f as unsafe extern "system" fn($($t),+) -> u32 as *const c_void };
}
fn find(name: &str) -> Option<*const c_void> {
    let (series, f) = name.split_at("ps3000a".len());
    type Ns = *mut f32;
    type I = *mut i16;
    type C = *mut c_char;
    type V = *mut c_void;
    Some(match (series, f) {
        ("ps2000a", "EnumerateUnits") => at!(enumerate::<2>, I, C, I),
        ("ps3000a", "EnumerateUnits") => at!(enumerate::<3>, I, C, I),
        ("ps4000a", "EnumerateUnits") => at!(enumerate::<4>, I, C, I),
        ("ps4000a", "OpenUnit") => at!(open::<4>, I, *const c_char),
        ("ps5000a", "EnumerateUnits") => at!(enumerate::<5>, I, C, I),
        ("ps2000a", "OpenUnit") => at!(open::<2>, I, *const c_char),
        ("ps3000a", "OpenUnit") => at!(open::<3>, I, *const c_char),
        ("ps5000a", "OpenUnit") => at!(open5, I, *const c_char, i32),
        ("ps3000a" | "ps4000a" | "ps5000a", "ChangePowerSource") => at!(power, i16, u32),
        ("ps5000a", "SetDeviceResolution") => at!(resolution, i16, i32),
        (_, "CloseUnit") => at!(close, i16),
        (_, "GetUnitInfo") => at!(info, i16, C, i16, I, u32),
        (_, "SetChannel") => at!(channel, i16, i32, i16, i32, i32, f32),
        (_, "SetDigitalPort") => at!(port, i16, i32, i16, i16),
        (_, "MaximumValue") => at!(full, i16, I),
        ("ps2000a", "GetTimebase2") => at!(timebase2::<2>, i16, u32, i32, Ns, i16, *mut i32, u32),
        ("ps3000a", "GetTimebase2") => at!(timebase2::<3>, i16, u32, i32, Ns, i16, *mut i32, u32),
        ("ps5000a", "GetTimebase2") => at!(timebase5::<5>, i16, u32, i32, Ns, *mut i32, u32),
        ("ps4000a", "GetTimebase2") => at!(timebase5::<4>, i16, u32, i32, Ns, *mut i32, u32),
        (_, "SetSimpleTrigger") => at!(simple, i16, i16, i32, i16, i32, u32, i16),
        (_, "SetTriggerDigitalPortProperties") => at!(directions, i16, *const [i32; 2], i16),
        ("ps2000a", "SetTriggerChannelConditions") => at!(conditions, i16, *const [i32; 8], i16),
        ("ps3000a", "SetTriggerChannelConditionsV2") => at!(conditions, i16, *const [i32; 8], i16),
        ("ps5000a", "SetTriggerChannelConditionsV2") => at!(conditions5, i16, *const [i32; 2], i16, i32),
        ("ps2000a" | "ps3000a", "RunBlock") => at!(run, i16, i32, i32, u32, i16, *mut i32, u32, V, V),
        ("ps4000a" | "ps5000a", "RunBlock") => at!(run5, i16, i32, i32, u32, *mut i32, u32, V, V),
        (_, "IsReady") => at!(ready, i16, I),
        (_, "Stop") => at!(stop, i16),
        (_, "SetDataBuffer") => at!(room, i16, i32, I, i32, u32, i32),
        (_, "GetValues") => at!(values, i16, u32, *mut u32, u32, i32, u32, I),
        _ => return None,
    })
}

fn stands() -> Vec<Arc<Api>> {
    let api = |series| {
        Arc::new(Api {
            series,
            of: Of::StandIn(find),
        })
    };
    SERIES.iter().map(api).collect()
}
fn pico() -> Pico {
    Pico { libraries: stands }
}
fn device(address: &str) -> Box<dyn Device> {
    pico().open(address, &Open::new("test")).unwrap()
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
    let w = a.width as usize / 8;
    let raw = a.data[k * w..(k + 1) * w]
        .iter()
        .rev()
        .fold(0i64, |x, b| x << 8 | *b as i64);
    (raw - a.zero.unwrap()) as f64 * a.scale_nv.unwrap() as f64 * 1e-9
}

#[test]
fn those_connected_are_listed_by_their_serial_numbers() {
    let all = pico().list().unwrap();
    assert_eq!(all.len(), THERE.len());
    assert_eq!(
        (&*all[0].source, &*all[0].label),
        ("picoscope:T2/mso", "PicoScope 2000 series T2/mso")
    );
    let none = Pico { libraries: Vec::new };
    assert!(none.list().unwrap().is_empty());
    let why = none.open("", &Open::new("test")).err().unwrap().to_string();
    assert!(why.contains("PicoSDK is not installed"), "{why}");
    let why = pico().open("X/1", &Open::new("test")).err().unwrap().to_string();
    assert!(
        why.contains("no PicoScope X/1 of the 2000 / 3000 / 4000A / 5000 series"),
        "{why}"
    );
}

#[test]
fn lines_and_voltages_come_by_one_clock_with_the_trigger_where_it_was() {
    let mut d = device("picoscope:T3/first".strip_prefix("picoscope:").unwrap());
    let c = d.caps().unwrap();
    assert_eq!(c.lines.len(), 18);
    // (one port: 1 GS/s and all of the memory; both: half of each)
    let m = c.memory.as_ref().unwrap();
    assert_eq!(
        m.limits.iter().map(|l| (l.lines, l.max_hz)).collect::<Vec<_>>(),
        [(8, 1_000_000_000), (16, 500_000_000)]
    );
    assert_eq!(
        m.held.iter().map(|h| h.samples).collect::<Vec<_>>(),
        [4_000_000, 4_000_000, 2_000_000, 2_000_000]
    );

    let mut r = request(&["D0", "D9"], &["A", "B"], 10_000_000, 5000);
    trigger(&mut r, "D0", "rise", None);
    r.pretrigger = Some(1200);
    r.threshold_v = Some(2.5);
    let got = d.capture(&r, &Ctl::new()).unwrap();
    // 96 or 104 ns: by its ratio the slower is nearer to 100
    assert_eq!(got.tick_hz, (9_615_380, 1));
    assert_eq!(
        (got.samples, got.meta["trigger_tick"].as_i64()),
        (Some(5000), Some(1200))
    );
    let c = &got.channels;
    assert_eq!(
        [bit(&c[0], 1199), bit(&c[0], 1200), bit(&c[0], 1699), bit(&c[0], 1700)],
        [0, 1, 1, 0]
    );
    assert_eq!([bit(&c[1], 0), bit(&c[1], 4999)], [1, 1]);
    assert!((volt(&c[2], 1199) + 1.0).abs() < 2e-4 && (volt(&c[2], 1200) - 2.0).abs() < 2e-4);
    assert!((volt(&c[3], 7) - 2.5).abs() < 2e-4);
    let s = last("T3/first");
    assert_eq!((s.digital, s.condition, s.simple), (Some((0, 3)), true, None));
    assert_eq!(s.ports, [Some(16384), Some(16384)]);
    assert_eq!(s.stops, 1);
    assert_eq!(got.meta["probe"]["range_v"], json!({"A": 5.0, "B": 5.0}));

    // the same scope again: D0 no trigger any more, B off, and no room of it left with the library
    let mut r = request(&[], &["A"], 10_000_000, 3000);
    trigger(&mut r, "A", "fall", Some(0.5));
    r.pretrigger = Some(10);
    let got = d.capture(&r, &Ctl::new()).unwrap();
    assert!(volt(&got.channels[0], 9) > 1.9 && volt(&got.channels[0], 10) < -0.9);
    let s = last("T3/first");
    assert_eq!((s.digital, s.simple), (None, Some((0, 3251, 3))));
    assert_eq!((s.ports, s.analog[1]), ([None, None], None));
    assert_eq!(s.rooms.keys().copied().collect::<Vec<_>>(), [0]);
    drop(d);
    assert!(last("T3/first").closed);
}

#[test]
fn a_block_longer_than_is_read_at_once_is_whole_and_one_that_ends_early_said() {
    let mut d = device("T2/mso");
    let r = request(&["D0"], &["A"], 1_000_000, 1_500_003);
    let got = d.capture(&r, &Ctl::new()).unwrap();
    assert_eq!(
        (got.samples, got.lost.len(), got.meta.get("trigger_tick")),
        (Some(1_500_003), 0, None)
    );
    for k in [0, 499, 500, AT_ONCE - 1, AT_ONCE, AT_ONCE + 1, 1_500_002] {
        let high = k / 500 % 2 == 0;
        assert_eq!(bit(&got.channels[0], k), high as u8, "{k}");
        assert_eq!(volt(&got.channels[1], k) > 0.0, high, "{k}");
    }
    let got = device("T3/long")
        .capture(&request(&["D0"], &[], 1_000_000, 1_600_000), &Ctl::new())
        .unwrap();
    assert_eq!((got.samples, got.lost.len()), (Some(1_500_000), 1));
}

#[test]
fn each_series_is_called_by_its_own_functions() {
    for (of, how, line) in [
        ("T2/mso", "both", "D9"),
        ("T5/mso", "fall", "D8"),
        ("T3/power", "high", "D3"),
    ] {
        let mut d = device(of);
        let mut r = request(&[line], &[], 50_000_000, 2000);
        trigger(&mut r, line, how, None);
        let got = d.capture(&r, &Ctl::new()).unwrap();
        assert_eq!(got.meta["trigger_tick"], json!(0));
        let s = last(of);
        let dir = ["low", "high", "rise", "fall", "both"]
            .iter()
            .position(|k| *k == how)
            .unwrap() as i32
            + 1;
        assert_eq!(s.digital, Some((line[1..].parse().unwrap(), dir)));
        assert!(s.condition);
        assert_eq!(s.powered, (of == "T3/power").then_some(0x11A));
    }
}

#[test]
fn an_inputs_range_its_coupling_and_its_bits_are_the_addresss_or_the_requests() {
    let mut d = device("T5/bits?range=10&A=0.05&coupling=ac&bits=14");
    let o = |c: &Caps, k: &str| c.options.iter().find(|o| o.key == k).unwrap().default.clone();
    let c = d.caps().unwrap();
    assert_eq!(
        [o(&c, "range_a"), o(&c, "range_d"), o(&c, "bits")],
        [json!("0.05"), json!("10"), json!("14")]
    );
    let mut r = request(&[], &["A", "B"], 125_000_000, 1000);
    r.set_option("range_b", &json!("2")).unwrap();
    let got = d.capture(&r, &Ctl::new()).unwrap();
    let s = last("T5/bits");
    assert_eq!(
        (s.resolution, s.analog),
        (2, [Some((0, 2)), Some((0, 7)), None, None, None, None, None, None])
    );
    // both went past what they take: cut there, and said
    let volts = [volt(&got.channels[0], 0), volt(&got.channels[1], 0)];
    assert!(
        (volts[0] - 0.05).abs() < 1e-6 && (volts[1] - 2.0).abs() < 1e-4,
        "{volts:?}"
    );
    let notes: Vec<&str> = got.meta["capture_notes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|n| n.as_str())
        .collect();
    assert_eq!(
        notes,
        [
            "A: went past ±0.05 V, the range of A, and is cut there",
            "B: went past ±2 V, the range of B, and is cut there"
        ]
    );
    for bad in ["T5/bits?A=3", "T5/bits?bits=9", "T5/bits?I=5", "T5/bits?coupling=50"] {
        assert!(pico().open(bad, &Open::new("test")).is_err(), "{bad}");
    }
    let why = |r: &Request| device("T3/over").capture(r, &Ctl::new()).err().unwrap().to_string();
    let mut r = request(&[], &["A"], 1_000_000, 1000);
    trigger(&mut r, "A", "rise", Some(6.0));
    assert!(why(&r).contains("past the input's range (±5 V)"));
    let mut r = request(&[], &["A"], 1_000_000, 1000);
    r.analog[0].2 = Some(3);
    assert!(why(&r).contains("picoscope:?A=2"));
}

#[test]
fn what_it_cannot_take_is_refused_and_a_trigger_that_does_not_come_ends_it() {
    let why = |of: &str, r: &Request| device(of).capture(r, &Ctl::new()).err().unwrap().to_string();
    // more than it takes with both ports on, though the lines are few
    let r = request(&["D0", "D8"], &[], 1_000_000_000, 1000);
    assert_eq!(
        why("T3/over", &r),
        "1000000000 Hz: the PicoScope takes 500000000 Hz at most with these lines"
    );
    let r = request(&["D0", "D8"], &[], 1_000_000, 3_000_000);
    assert_eq!(
        why("T3/over", &r),
        "3000000 samples: the PicoScope keeps 2000000 with these lines"
    );
    let r = request(&["D0"], &[], 1_000_000, 1000);
    assert!(why("T3/plain", &r).contains("D0"));
    let mut r = request(&["D0"], &[], 1_000_000, 1000);
    trigger(&mut r, "D0", "rise", None);
    r.timeout_s = 0.05;
    assert!(why("T3/never", &r).contains("no trigger came in 0.05 s"));
    assert_eq!(last("T3/never").stops, 1);
}

#[test]
fn the_clocks_nearest_setting_is_found_at_any_rate() {
    let unit = stands()[1].open("T3/plain").unwrap().unwrap();
    let s = Scope::of(unit, Map::new()).unwrap();
    assert_eq!((s.analog, s.logic), (2, 0));
    s.turn(
        &On {
            analog: vec![(0, 8)],
            ports: vec![],
        },
        1,
        LEVEL,
    )
    .unwrap();
    for (hz, ns) in [
        (1_000_000_000, 1.0),
        (995_000_000, 1.0),
        (600_000_000, 2.0),
        (500_000_000, 2.0),
        (125_000_000, 8.0),
        (1_000_000, 1000.0),
        (999_000, 1000.0),
        (115_200, 8680.0),
        (1, 1e9),
    ] {
        assert_eq!(s.nearest(hz, 1000).unwrap().ns, ns, "{hz} Hz");
    }
    assert_eq!(inputs("2205AMSO"), (2, 16));
    assert_eq!(inputs("5444D"), (4, 0));
}

#[test]
fn one_of_eight_inputs_takes_its_last_and_its_widest_range() {
    let mut d = device("T4/eight?H=200");
    let c = d.caps().unwrap();
    assert_eq!((c.lines.len(), &*c.lines[7].id), (8, "H"));
    assert_eq!(c.memory.unwrap().limits[0].max_hz, 80_000_000);
    let mut r = request(&[], &["H"], 20_000_000, 2000);
    trigger(&mut r, "H", "rise", Some(1.0));
    r.pretrigger = Some(500);
    let got = d.capture(&r, &Ctl::new()).unwrap();
    assert_eq!(got.tick_hz, (20_000_000, 1));
    // (a count is 6 mV there)
    let v = |k| volt(&got.channels[0], k);
    assert!(
        (v(499) + 1.0).abs() < 4e-3 && (v(500) - 2.0).abs() < 4e-3,
        "{} {}",
        v(499),
        v(500)
    );
    assert_eq!(last("T4/eight").analog[7], Some((1, 13)));
    let why = pico().open("T4/probes", &Open::new("test")).err().unwrap().to_string();
    assert!(why.contains("4444"), "{why}");
}
