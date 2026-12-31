//! The driver against a stand-in for PicoSDK: its functions, of the types the programmer's guides give them, of
//! scopes whose serial numbers say what they are. Every input has a square wave of 1000 samples a period, its edge at
//! the trigger; D9 is steady high, B steady at 2.5 V.

use super::api::SERIES;
use super::*;
use crate::library::Of;
use std::ffi::{CStr, c_char, c_void};
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Default, Clone)]
struct Stand {
    serial: String,
    variant: &'static str,
    analog: [Option<(i32, i32)>; INPUTS],
    ports: [Option<i16>; 2],
    resolution: i32,
    /// the oldest library's: where the block starts, in percent of it
    delay: f32,
    /// SetSimpleTrigger's: its input, its level, its direction
    simple: Option<(i32, i16, i32)>,
    digital: Option<(i32, i32)>,
    /// the digital lines are among the conditions
    condition: bool,
    rooms: HashMap<i32, (usize, i32)>,
    /// the same by the part and the input, and how often several parts were read with one call
    each: HashMap<(u64, i32), (usize, i32)>,
    together: u32,
    block: Option<(i32, i32, u32)>,
    polls: u32,
    stops: u32,
    powered: Option<u32>,
    closed: bool,
    stream: Option<Stream>,
    /// how many parts its memory is in, how many it is to take, which one there is room for and which is read
    parts: u64,
    captures: u64,
    room_of: Option<u64>,
    part: u64,
    /// the volts added to each input, and what its bandwidth is limited to (0: it is not)
    adds: [f64; INPUTS],
    bands: [i32; INPUTS],
    /// the test that opened it, by its thread
    by: Option<std::thread::ThreadId>,
}

/// A stream that runs: as many samples as the time that went by makes.
#[derive(Clone, Copy)]
struct Stream {
    since: Instant,
    ns: f64,
    len: usize,
    /// samples told of, and those that went by
    told: u64,
    at: u64,
    /// when it was last asked, and the longest it was not
    asked: Instant,
    away: Duration,
}

static STANDS: Mutex<Vec<Stand>> = Mutex::new(vec![]);
/// The 3000E: a library of its own
const E3: u8 = 13;
/// The library before the A API
const OLD: u8 = 22;
/// The first 3000, and the 4000 and 6000 before the A API
const OLD3: u8 = 30;
const OLD4: u8 = 40;
const OLD6: u8 = 60;
const FULL: i16 = 32512;
const MEMORY: i32 = 4_000_000;

/// (serial, series, variant): the first of a series is what a scope of no name is
const THERE: [(&str, u8, &str); 32] = [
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
    ("T6/pods", 6, "6425E"),
    ("T6/bare", 6, "6824E"),
    ("E3/mso", E3, "3418E MSO"),
    ("OLD/1", OLD, "2204A"),
    ("OLD/2", OLD, "2205A"),
    ("OLD3/1", OLD3, "3424"),
    ("OLD4/four", OLD4, "4424"),
    ("OLD4/fine", OLD4, "4262"),
    ("OLD6/four", OLD6, "6404D"),
    ("OLD6/one", OLD6, "6407"),
    ("T3/late", 3, "3206DMSO"),
    ("T3/fails", 3, "3206DMSO"),
    ("T3/silent", 3, "3206DMSO"),
    ("T5/stream", 5, "5444DMSO"),
    ("T5/goes", 5, "5444DMSO"),
    ("T5/two", 5, "5243A"),
    ("T3/four", 3, "3405DMSO"),
    ("T3/few", 3, "3405D"),
    ("T6/parts", 6, "6425E"),
    ("OLD4/parts", OLD4, "4424"),
    ("OLD6/parts", OLD6, "6404D"),
];

fn with<T>(h: i16, f: impl FnOnce(&mut Stand) -> T) -> T {
    let mut all = STANDS.lock().unwrap_or_else(|e| e.into_inner());
    let s = &mut all[h as usize - 1];
    assert!(!s.closed, "a call after CloseUnit");
    f(s)
}
fn last(serial: &str) -> Stand {
    let all = STANDS.lock().unwrap_or_else(|e| e.into_inner());
    // (another test may have opened a scope of the same name since)
    let me = Some(std::thread::current().id());
    let mine = all.iter().rev().filter(|s| s.serial == serial);
    mine.clone()
        .find(|s| s.by == me)
        .or(mine.clone().next())
        .expect("opened")
        .clone()
}

impl Stand {
    fn on(&self) -> usize {
        self.analog.iter().flatten().count() + self.ports.iter().flatten().count()
    }
    fn ns(&self, series: u8, n: u32) -> Option<f64> {
        if series == 4 {
            return Some(12.5 * (n as f64 + 1.0));
        }
        if series == OLD4 {
            return Some(match n {
                _ if self.variant == "4262" => 100.0 * (n as f64 + 1.0),
                0..3 => 12.5 * (1u32 << n) as f64,
                _ => 50.0 * (n as f64 - 1.0),
            });
        }
        if matches!(series, 6 | E3 | OLD6) {
            let first = if self.resolution > 0 {
                2
            } else {
                self.on().clamp(1, 3) as u32 - 1
            };
            return (n >= first).then(|| {
                if n < 5 {
                    0.2 * (1u32 << n) as f64
                } else {
                    6.4 * (n - 4) as f64
                }
            });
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
    fn full(&self) -> i16 {
        match self.variant {
            "4262" => 32767,
            "4424" => 32764,
            _ => FULL,
        }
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
            ((v + self.adds[ch]) / range).clamp(-1.0, 1.0) * self.full() as f64
        };
        match source {
            1 => volts(2.5, 1).round() as i16,
            // (lower in each part than in the one before)
            0 | 2..=7 => {
                let high = 2.0 - 0.1 * self.part as f64;
                volts(if self.square(k) { high } else { -1.0 }, source as usize).round() as i16
            }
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
        by: Some(std::thread::current().id()),
        variant: t.2,
        // (those there are, on as they are when it is opened)
        analog: std::array::from_fn(|ch| (ch < inputs(t.2).0).then_some((1, 8))),
        parts: 1,
        captures: 1,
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
    // (no supply, and then not on USB 3: each said to be all right by itself)
    with(h, |s| match (s.powered.replace(status), status) {
        (None, 0x11A) => 0x11E,
        (Some(0x11A), 0x11E) => 0,
        x => panic!("{x:x?}"),
    })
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
    with(h, |s| {
        s.analog[ch as usize] = (on != 0).then_some((coupling, range));
        s.adds[ch as usize] = offset as f64;
    });
    0
}
/// (as far as 2.5 V with the ranges up to 2 V, 20 V with the others)
unsafe extern "system" fn adds(h: i16, range: i32, coupling: i32, most: *mut f32, least: *mut f32) -> u32 {
    assert!((0..14).contains(&range) && matches!(coupling, 0..=2));
    let far = match with(h, |s| s.variant) {
        "2206BMSO" => 0.0,
        _ if range < 8 => 2.5,
        _ => 20.0,
    };
    unsafe { (*most, *least) = (far, -far) };
    0
}
unsafe extern "system" fn adds6(h: i16, range: i32, coupling: i32, most: *mut f64, least: *mut f64) -> u32 {
    let (mut a, mut b) = (0.0, 0.0);
    let got = unsafe { adds(h, range, coupling.min(2), &mut a, &mut b) };
    unsafe { (*most, *least) = (a as f64, b as f64) };
    got
}
unsafe extern "system" fn band(h: i16, ch: i32, band: i32) -> u32 {
    with(h, |s| {
        // (the first 3000 of the A API but the 3400 have none)
        assert!(s.variant != "3206B" && s.analog[ch as usize].is_some());
        s.bands[ch as usize] = [0, 20_000_000][band as usize];
    });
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
        let holds = MEMORY / s.on().next_power_of_two() as i32 / s.parts as i32;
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
            // (4: its own input)
            assert!(s.analog[a as usize].is_some() || a == 4 && s.variant.len() == 5);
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
        assert!(s.captures <= s.parts);
        s.polls > 2 && s.serial != "T3/never" && !(s.serial == "T3/few" && s.captures > 2)
    });
    unsafe { *to = r as i16 };
    0
}
unsafe extern "system" fn stop(h: i16) -> u32 {
    with(h, |s| s.stops += 1);
    0
}
unsafe extern "system" fn room(h: i16, source: i32, to: *mut i16, len: i32, segment: u32, mode: i32) -> u32 {
    assert_eq!((mode, to.is_null()), (0, len == 0));
    with(h, |s| {
        assert!((segment as u64) < s.parts);
        s.room_of = Some(segment as u64);
        s.rooms.insert(source, (to as usize, len));
        s.rooms.retain(|_, r| r.1 > 0);
        s.each.insert((segment as u64, source), (to as usize, len));
        s.each.retain(|_, r| r.1 > 0);
    });
    0
}
/// (one scope does not do it)
unsafe extern "system" fn values_of(
    h: i16,
    n: *mut u32,
    from: u32,
    to: u32,
    ratio: u32,
    mode: i32,
    over: *mut i16,
) -> u32 {
    let one = with(h, |s| {
        s.together += 1;
        s.serial == "T3/four"
    });
    if one {
        return 0x0E;
    }
    for part in from..=to {
        with(h, |s| {
            let of = s.each.iter().filter(|e| e.0.0 == part as u64);
            s.rooms = of.map(|(k, v)| (k.1, *v)).collect();
            assert!(s.rooms.len() == s.on(), "{:?}", s.rooms);
            s.room_of = Some(part as u64);
        });
        let got = unsafe { values(h, 0, n, ratio, mode, part, over.add((part - from) as usize)) };
        assert_eq!(got, 0);
    }
    0
}
#[allow(clippy::too_many_arguments)]
unsafe extern "system" fn values_of6(
    h: i16,
    start: u64,
    n: *mut u64,
    from: u64,
    to: u64,
    ratio: u64,
    mode: u32,
    over: *mut i16,
) -> u32 {
    assert_eq!((start, mode), (0, 0x8000_0000));
    unsafe {
        let mut some = *n as u32;
        let got = values_of(h, &mut some, from as u32, to as u32, ratio as u32, 0, over);
        *n = some as u64;
        got
    }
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
    assert_eq!((ratio, mode), (1, 0));
    let s = with(h, |s| {
        s.part = segment as u64;
        assert!(s.part < s.captures && s.room_of.is_none_or(|r| r == s.part));
        s.clone()
    });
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
        if *source < 8 && to[..give as usize].iter().any(|v| v.abs() == s.full()) {
            past |= 1 << source;
        }
    }
    unsafe { (*n, *over) = (give, past) };
    0
}

/// Its memory in parts, one taken at each trigger.
unsafe extern "system" fn segments(h: i16, n: u32, most: *mut i32) -> u32 {
    with(h, |s| {
        if n > 1000 {
            return 0x1E;
        }
        (s.parts, s.room_of) = (n as u64, None);
        unsafe { *most = MEMORY / n as i32 };
        0
    })
}
unsafe extern "system" fn segments_40(h: i16, n: u16, most: *mut i32) -> u32 {
    unsafe { segments(h, n as u32, most) }
}
unsafe extern "system" fn segments6(h: i16, n: u64, most: *mut u64) -> u32 {
    let mut some = 0;
    let got = unsafe { segments(h, n as u32, &mut some) };
    unsafe { *most = (4 << 30) / n };
    got
}
unsafe extern "system" fn captures(h: i16, n: u32) -> u32 {
    with(h, |s| s.captures = n as u64);
    0
}
unsafe extern "system" fn captures_40(h: i16, n: u16) -> u32 {
    unsafe { captures(h, n as u32) }
}
unsafe extern "system" fn captures6(h: i16, n: u64) -> u32 {
    unsafe { captures(h, n as u32) }
}
/// (one that waits for a trigger that does not come has two)
fn count(h: i16) -> u64 {
    with(h, |s| {
        if s.serial == "T3/few" {
            s.captures.min(2)
        } else {
            s.captures
        }
    })
}
unsafe extern "system" fn filled(h: i16, n: *mut u32) -> u32 {
    unsafe { *n = count(h) as u32 };
    0
}
unsafe extern "system" fn filled_40(h: i16, n: *mut u16) -> u32 {
    unsafe { *n = count(h) as u16 };
    0
}
unsafe extern "system" fn filled6(h: i16, n: *mut u64) -> u32 {
    unsafe { *n = count(h) };
    0
}
/// Each trigger 777 samples later after the end of the part before it than the one before was, by a counter that
/// comes round after the first.
fn time_of(h: i16, k: u64, bits: u32) -> u64 {
    let n = with(h, |s| s.block.map_or(0, |b| b.0 + b.1)) as u64;
    ((1u64 << bits) - 100 + k * n + 777 * k * (k + 1) / 2) & ((1 << bits) - 1)
}
unsafe extern "system" fn infos(h: i16, to: *mut c_void, from: u32, last: u32) -> u32 {
    // (of the 3000 only the 3207 tells)
    if with(h, |s| s.variant.starts_with('3')) {
        return 0x15F;
    }
    assert_eq!(from, 0);
    let to = unsafe { std::slice::from_raw_parts_mut(to as *mut u8, 32 * (last as usize + 1)) };
    for (k, one) in to.chunks_mut(32).enumerate() {
        one[..4].copy_from_slice(&(if k == 0 { 0x0100_0000u32 } else { 0 }).to_le_bytes());
        one[4..8].copy_from_slice(&(k as u32).to_le_bytes());
        one[24..].copy_from_slice(&time_of(h, k as u64, 48).to_le_bytes());
    }
    0
}
unsafe extern "system" fn infos6(h: i16, to: *mut c_void, from: u64, n: u64) -> u32 {
    assert_eq!(from, 0);
    let to = unsafe { std::slice::from_raw_parts_mut(to as *mut u8, 48 * n as usize) };
    for (k, one) in to.chunks_mut(48).enumerate() {
        one[..4].copy_from_slice(&(if k == 0 { 0x0300_0001u32 } else { 0x0200_0001 }).to_le_bytes());
        one[4..12].copy_from_slice(&(k as u64).to_le_bytes());
        one[40..].copy_from_slice(&time_of(h, k as u64, 56).to_le_bytes());
    }
    0x0200_0001
}

/// The samples since it was last asked, in the rooms: where they start and how many. `None`: it failed.
fn streamed(h: i16) -> Option<(usize, usize)> {
    let late = with(h, |s| {
        s.polls += 1;
        s.serial == "T3/late" && s.polls == 5
    });
    let got = with(h, |s| {
        if s.serial == "T3/fails" && s.polls > 8 {
            return None;
        }
        let mut of = s.stream.expect("it runs");
        (of.away, of.asked) = (of.away.max(of.asked.elapsed()), Instant::now());
        let now = (of.since.elapsed().as_secs_f64() * 1e9 / of.ns) as u64;
        // (the oldest there is no room for are gone)
        of.at = of.at.max(now.saturating_sub(of.len as u64));
        let start = (of.told % of.len as u64) as usize;
        let n = match &*s.serial {
            "T3/silent" => 0,
            _ => ((now - of.at) as usize).min(of.len - start),
        };
        for (source, (to, len)) in &s.rooms {
            assert!(*len as usize >= of.len);
            let to = unsafe { std::slice::from_raw_parts_mut(*to as *mut i16, *len as usize) };
            for k in 0..n {
                to[start + k] = s.sample(*source, (of.at + k as u64) as i64);
            }
        }
        (of.told, of.at) = (of.told + n as u64, of.at + n as u64);
        s.stream = Some(of);
        Some((start, n))
    });
    if late {
        std::thread::sleep(Duration::from_millis(1300));
    }
    got
}
fn streams(h: i16, ns: f64, len: usize) {
    with(h, |s| {
        assert!(s.simple.is_none() && s.digital.is_none());
        assert_eq!(s.rooms.len(), s.on());
        (s.block, s.polls) = (Some((0, 0, 0)), 0);
        s.stream = Some(Stream {
            since: Instant::now(),
            ns,
            len,
            told: 0,
            at: 0,
            asked: Instant::now(),
            away: Duration::ZERO,
        });
    });
}
#[allow(clippy::too_many_arguments)]
unsafe extern "system" fn run_stream(
    h: i16,
    every: *mut u32,
    unit: i32,
    before: u32,
    after: u32,
    stop: i16,
    ratio: u32,
    mode: i32,
    len: u32,
) -> u32 {
    assert_eq!((before, after, stop, ratio, mode), (0, len, 0, 1, 0));
    let ns = unsafe { *every } as f64 * if unit == 1 { 1e-3 } else { 1.0 };
    assert!(matches!(unit, 1 | 2));
    // (by a clock of 4 ns)
    let ns = (ns / 4.0).round().max(1.0) * 4.0;
    unsafe { *every = (ns * if unit == 1 { 1e3 } else { 1.0 }) as u32 };
    streams(h, ns, len as usize);
    0
}
#[allow(clippy::too_many_arguments)]
unsafe extern "system" fn run_stream_40(
    h: i16,
    every: *mut u32,
    unit: i32,
    before: u32,
    after: u32,
    stop: i16,
    ratio: u32,
    len: u32,
) -> u32 {
    unsafe { run_stream(h, every, unit, before, after, stop, ratio, 0, len) }
}
type Call = unsafe extern "system" fn(i16, i32, u32, i16, u32, i16, i16, *mut c_void);
unsafe extern "system" fn latest(h: i16, call: Call, to: *mut c_void) -> u32 {
    match streamed(h) {
        None => 0x14,
        Some((_, 0)) => 0x27,
        Some((start, n)) => {
            unsafe { call(h, n as i32, start as u32, 1, 0, 0, 0, to) };
            0
        }
    }
}
#[allow(clippy::too_many_arguments)]
unsafe extern "system" fn run_stream6(
    h: i16,
    every: *mut f64,
    unit: i32,
    before: u64,
    after: u64,
    stop: i16,
    ratio: u64,
    mode: u32,
) -> u32 {
    assert_eq!((unit, before, stop, ratio, mode), (2, 0, 0, 1, 0x8000_0000));
    streams(h, unsafe { *every }, after as usize);
    0
}
/// (30 bytes an input, with nothing between: written as they are laid out in the guide)
unsafe extern "system" fn latest6(h: i16, of: *mut c_void, n: u64, trigger: *mut c_void) -> u32 {
    assert!(!trigger.is_null());
    let of = unsafe { std::slice::from_raw_parts_mut(of.cast::<u8>(), n as usize * 30) };
    let Some((start, n)) = streamed(h) else { return 0x14 };
    let full = with(h, |s| {
        let room = s.stream.unwrap().len;
        for one in of.chunks_mut(30) {
            let source = i32::from_le_bytes(one[..4].try_into().unwrap());
            assert!(s.rooms.contains_key(&source));
            assert_eq!(one[4..12], [0, 0, 0, 0x80, 1, 0, 0, 0]);
            one[12..16].copy_from_slice(&(n as i32).to_le_bytes());
            one[24..28].copy_from_slice(&(start as i32).to_le_bytes());
            one[28..30].copy_from_slice(&((source == 1) as i16).to_le_bytes());
        }
        let full = start + n == room;
        if full {
            s.rooms.clear();
        }
        full
    });
    if full { 0x197 } else { 0 }
}

macro_rules! at {
    ($f:expr, $($t:ty),+) => { $f as unsafe extern "system" fn($($t),+) -> u32 as *const c_void };
}

/// Those of the 4000 and the 6000 before the A API.
unsafe extern "system" fn channel_40(h: i16, ch: i32, on: i16, dc: i16, range: i32) -> u32 {
    assert!(matches!(dc, 0 | 1) && range <= 12);
    with(h, |s| s.analog[ch as usize] = (on != 0).then_some((dc as i32, range)));
    0
}
unsafe extern "system" fn channel_60(h: i16, ch: i32, on: i16, kind: i32, range: i32, offset: f32, band: i32) -> u32 {
    assert_eq!(band, 0);
    with(h, |s| {
        s.adds[ch as usize] = offset as f64;
        if on != 0 && s.variant == "6407" && (kind, range) != (2, 3) {
            return 0x0F;
        }
        if on != 0 && (!(2..=10).contains(&range) || kind == 2 && range > 8) {
            return 0x0F;
        }
        s.analog[ch as usize] = (on != 0).then_some((kind, range));
        0
    })
}
unsafe extern "system" fn timebase_40(
    h: i16,
    n: u32,
    samples: i32,
    ns: *mut f32,
    oversample: i16,
    most: *mut i32,
    segment: u16,
) -> u32 {
    assert_eq!((oversample, segment), (0, 0));
    timebase(OLD4, h, n, samples, ns, most)
}
unsafe extern "system" fn timebase_60(
    h: i16,
    n: u32,
    samples: u32,
    ns: *mut f32,
    oversample: i16,
    most: *mut u32,
    segment: u32,
) -> u32 {
    assert_eq!((oversample, segment), (0, 0));
    timebase(OLD6, h, n, samples as i32, ns, most.cast())
}
#[allow(clippy::too_many_arguments)]
unsafe extern "system" fn run_40(
    h: i16,
    before: i32,
    after: i32,
    n: u32,
    oversample: i16,
    ms: *mut i32,
    segment: u16,
    call: *mut c_void,
    with: *mut c_void,
) -> u32 {
    unsafe { run(h, before, after, n, oversample, ms, segment as u32, call, with) }
}
#[allow(clippy::too_many_arguments)]
unsafe extern "system" fn run_60(
    h: i16,
    before: u32,
    after: u32,
    n: u32,
    oversample: i16,
    ms: *mut i32,
    segment: u32,
    call: *mut c_void,
    with: *mut c_void,
) -> u32 {
    unsafe { run(h, before as i32, after as i32, n, oversample, ms, segment, call, with) }
}
unsafe extern "system" fn room_40(h: i16, source: i32, to: *mut i16, len: i32) -> u32 {
    let got = unsafe { room(h, source, to, len, 0, 0) };
    with(h, |s| s.room_of = None);
    got
}
unsafe extern "system" fn room_60(h: i16, source: i32, to: *mut i16, len: u32, mode: i32) -> u32 {
    let got = unsafe { room(h, source, to, len as i32, 0, mode) };
    with(h, |s| s.room_of = None);
    got
}
unsafe extern "system" fn values_40(
    h: i16,
    from: u32,
    n: *mut u32,
    ratio: u32,
    mode: i16,
    segment: u16,
    over: *mut i16,
) -> u32 {
    unsafe { values(h, from, n, ratio, mode as i32, segment as u32, over) }
}
fn find_older(series: &str, f: &str) -> Option<*const c_void> {
    type I = *mut i16;
    type C = *mut c_char;
    type V = *mut c_void;
    Some(match (series, f) {
        ("ps4000", "EnumerateUnits") => at!(enumerate::<OLD4>, I, C, I),
        ("ps4000", "OpenUnitEx") => at!(open::<OLD4>, I, *const c_char),
        ("ps4000", "SetChannel") => at!(channel_40, i16, i32, i16, i16, i32),
        ("ps4000", "GetTimebase2") => at!(timebase_40, i16, u32, i32, *mut f32, i16, *mut i32, u16),
        ("ps4000", "RunBlock") => at!(run_40, i16, i32, i32, u32, i16, *mut i32, u16, V, V),
        ("ps4000", "SetDataBuffer") => at!(room_40, i16, i32, I, i32),
        ("ps4000", "RunStreaming") => at!(run_stream_40, i16, *mut u32, i32, u32, u32, i16, u32, u32),
        ("ps6000", "RunStreaming") => at!(run_stream, i16, *mut u32, i32, u32, u32, i16, u32, i32, u32),
        (_, "GetStreamingLatestValues") => at!(latest, i16, Call, V),
        ("ps4000", "MemorySegments") => at!(segments_40, i16, u16, *mut i32),
        ("ps4000", "SetNoOfCaptures") => at!(captures_40, i16, u16),
        ("ps4000", "GetNoOfCaptures") => at!(filled_40, i16, *mut u16),
        ("ps6000", "MemorySegments") => at!(segments, i16, u32, *mut i32),
        ("ps6000", "SetNoOfCaptures") => at!(captures, i16, u32),
        ("ps6000", "GetNoOfCaptures") => at!(filled, i16, *mut u32),
        ("ps4000", "GetValues") => at!(values_40, i16, u32, *mut u32, u32, i16, u16, I),
        ("ps6000", "EnumerateUnits") => at!(enumerate::<OLD6>, I, C, I),
        ("ps6000", "OpenUnit") => at!(open::<OLD6>, I, *const c_char),
        ("ps6000", "SetChannel") => at!(channel_60, i16, i32, i16, i32, i32, f32, i32),
        ("ps6000", "GetAnalogueOffset") => at!(adds, i16, i32, i32, *mut f32, *mut f32),
        ("ps6000", "GetTimebase2") => at!(timebase_60, i16, u32, u32, *mut f32, i16, *mut u32, u32),
        ("ps6000", "RunBlock") => at!(run_60, i16, u32, u32, u32, i16, *mut i32, u32, V, V),
        ("ps6000", "SetDataBuffer") => at!(room_60, i16, i32, I, u32, i32),
        ("ps6000", "GetValues") => at!(values, i16, u32, *mut u32, u32, i32, u32, I),
        (_, "CloseUnit") => at!(close, i16),
        (_, "GetUnitInfo") => at!(info, i16, C, i16, I, u32),
        (_, "SetSimpleTrigger") => at!(simple, i16, i16, i32, i16, i32, u32, i16),
        (_, "IsReady") => at!(ready, i16, I),
        (_, "Stop") => at!(stop, i16),
        _ => return None,
    })
}

/// The later form's functions.
unsafe extern "system" fn open_e3(h: *mut i16, serial: *const c_char, resolution: i32, power: *mut c_void) -> u32 {
    assert!(resolution == 0 && power.is_null());
    opened(E3, h, serial)
}
unsafe extern "system" fn open6(h: *mut i16, serial: *const c_char, resolution: i32) -> u32 {
    assert_eq!(resolution, 0);
    opened(6, h, serial)
}
unsafe extern "system" fn channel6(h: i16, ch: i32, coupling: i32, range: i32, offset: f64, band: i32) -> u32 {
    with(h, |s| {
        s.analog[ch as usize] = Some((coupling, range));
        (s.adds[ch as usize], s.bands[ch as usize]) = (offset, band);
    });
    0
}
unsafe extern "system" fn channel_e3(
    h: i16,
    ch: i32,
    coupling: i32,
    least: i64,
    most: i64,
    kind: i32,
    offset: f64,
    band: i32,
) -> u32 {
    assert_eq!((kind, least), (1, -most));
    let range = RANGES.iter().position(|r| (r.1 * 1e9).round() as i64 == most).unwrap();
    with(h, |s| {
        s.analog[ch as usize] = Some((coupling, range as i32));
        (s.adds[ch as usize], s.bands[ch as usize]) = (offset, band);
    });
    0
}
unsafe extern "system" fn channel_off(h: i16, ch: i32) -> u32 {
    with(h, |s| s.analog[ch as usize] = None);
    0
}
unsafe extern "system" fn port6(h: i16, port: i32, each: *const i16, n: i16, hysteresis: i32) -> u32 {
    let each = unsafe { std::slice::from_raw_parts(each, n as usize) };
    assert!(n == 8 && hysteresis == 2 && each.iter().all(|e| *e == each[0]));
    with(h, |s| {
        if s.serial == "T6/bare" {
            return 0x10;
        }
        s.ports[port as usize - 0x80] = Some(each[0]);
        0
    })
}
unsafe extern "system" fn port_e3(h: i16, port: i32, volts: f64) -> u32 {
    with(h, |s| {
        s.ports[port as usize - 0x80] = Some((volts * 1000.0).round() as i16)
    });
    0
}
unsafe extern "system" fn port_off(h: i16, port: i32) -> u32 {
    with(h, |s| s.ports[port as usize - 0x80] = None);
    0
}
unsafe extern "system" fn limits(h: i16, bits: i32, least: *mut i16, most: *mut i16) -> u32 {
    with(h, |s| assert_eq!(bits, s.resolution));
    unsafe { (*least, *most) = (-FULL, FULL) };
    0
}
unsafe extern "system" fn timebase6(h: i16, n: u32, samples: u64, ns: *mut f64, most: *mut u64, segment: u64) -> u32 {
    assert_eq!(segment, 0);
    with(h, |s| {
        let Some(t) = s.ns(6, n) else { return 0x0E };
        // (past what 31 bits count)
        let holds = (4u64 << 30) / s.on().next_power_of_two() as u64 / s.parts;
        unsafe { (*ns, *most) = (t, holds) };
        if samples > holds { 0x1D } else { 0 }
    })
}
unsafe extern "system" fn simple6(h: i16, on: i16, source: i32, level: i16, how: i32, delay: u64, auto: u32) -> u32 {
    unsafe { simple(h, on, source, level, how, delay as u32, auto as i16) }
}
unsafe extern "system" fn conditions6(h: i16, of: *const [i32; 2], n: i16, how: i32) -> u32 {
    let of = unsafe { of.read_unaligned() };
    with(h, |s| {
        assert_eq!((n, how, of[1]), (1, 3, 1));
        // (which port: its line comes next)
        s.digital = Some(((of[0] - 0x80) * 8, 0));
        s.condition = true;
    });
    0
}
unsafe extern "system" fn directions6(h: i16, port: i32, of: *const [i32; 2], n: i16) -> u32 {
    let d = (n > 0).then(|| unsafe { of.read_unaligned() });
    with(h, |s| match d {
        None => s.digital = None,
        Some(d) => {
            assert_eq!(s.digital.unwrap().0, (port - 0x80) * 8);
            s.digital = Some(((port - 0x80) * 8 + d[0], d[1]));
        }
    });
    0
}
#[allow(clippy::too_many_arguments)]
unsafe extern "system" fn run6(
    h: i16,
    before: u64,
    after: u64,
    n: u32,
    ms: *mut f64,
    segment: u64,
    call: *mut c_void,
    with: *mut c_void,
) -> u32 {
    assert!(segment == 0 && call.is_null() && with.is_null());
    unsafe { *ms = 1.0 };
    ran(h, before as i32, after as i32, n)
}
// (the library's own arguments)
#[allow(clippy::too_many_arguments)]
fn room6(h: i16, source: i32, to: *mut c_void, len: i64, kind: i32, segment: u64, mode: u32, action: i32) -> u32 {
    assert_eq!((kind, mode), (1, 0x8000_0000));
    with(h, |s| {
        assert!(segment < s.parts);
        s.room_of = Some(segment);
        if action & 1 == 1 {
            s.rooms.clear();
            s.each.clear();
        }
        assert_eq!(action & 2, 2);
        s.rooms.insert(source, (to as usize, len as i32));
        s.each.insert((segment, source), (to as usize, len as i32));
    });
    0
}
#[allow(clippy::too_many_arguments)]
unsafe extern "system" fn room_6000(
    h: i16,
    source: i32,
    to: *mut c_void,
    len: i32,
    kind: i32,
    segment: u64,
    mode: u32,
    action: i32,
) -> u32 {
    room6(h, source, to, len as i64, kind, segment, mode, action)
}
#[allow(clippy::too_many_arguments)]
unsafe extern "system" fn room_e3(
    h: i16,
    source: i32,
    to: *mut c_void,
    len: i64,
    kind: i32,
    segment: u64,
    mode: u32,
    action: i32,
) -> u32 {
    room6(h, source, to, len, kind, segment, mode, action)
}
unsafe extern "system" fn values6(
    h: i16,
    from: u64,
    n: *mut u64,
    ratio: u64,
    mode: u32,
    segment: u64,
    over: *mut i16,
) -> u32 {
    assert_eq!((ratio, mode), (1, 0x8000_0000));
    unsafe {
        let mut some = *n as u32;
        let got = values(h, from as u32, &mut some, 1, 0, segment as u32, over);
        *n = some as u64;
        got
    }
}
fn find_later(series: &str, f: &str) -> Option<*const c_void> {
    type I = *mut i16;
    type C = *mut c_char;
    type V = *mut c_void;
    Some(match (series, f) {
        ("psospa", "EnumerateUnits") => at!(enumerate::<E3>, I, C, I),
        ("psospa", "OpenUnit") => at!(open_e3, I, *const c_char, i32, V),
        ("ps6000a", "GetAnalogueOffsetLimits") => at!(adds6, i16, i32, i32, *mut f64, *mut f64),
        ("psospa", "SetChannelOn") => at!(channel_e3, i16, i32, i32, i64, i64, i32, f64, i32),
        ("psospa", "SetDigitalPortOn") => at!(port_e3, i16, i32, f64),
        ("psospa", "SetDataBuffer") => at!(room_e3, i16, i32, V, i64, i32, u64, u32, i32),
        (_, "EnumerateUnits") => at!(enumerate::<6>, I, C, I),
        (_, "OpenUnit") => at!(open6, I, *const c_char, i32),
        (_, "SetChannelOn") => at!(channel6, i16, i32, i32, i32, f64, i32),
        (_, "SetDigitalPortOn") => at!(port6, i16, i32, *const i16, i16, i32),
        (_, "SetDataBuffer") => at!(room_6000, i16, i32, V, i32, i32, u64, u32, i32),
        (_, "CloseUnit") => at!(close, i16),
        (_, "GetUnitInfo") => at!(info, i16, C, i16, I, u32),
        (_, "SetDeviceResolution") => at!(resolution, i16, i32),
        (_, "SetChannelOff") => at!(channel_off, i16, i32),
        (_, "SetDigitalPortOff") => at!(port_off, i16, i32),
        (_, "GetAdcLimits") => at!(limits, i16, i32, I, I),
        (_, "GetTimebase") => at!(timebase6, i16, u32, u64, *mut f64, *mut u64, u64),
        (_, "SetSimpleTrigger") => at!(simple6, i16, i16, i32, i16, i32, u64, u32),
        (_, "SetTriggerChannelConditions") => at!(conditions6, i16, *const [i32; 2], i16, i32),
        (_, "SetTriggerDigitalPortProperties") => at!(directions6, i16, i32, *const [i32; 2], i16),
        (_, "RunBlock") => at!(run6, i16, u64, u64, u32, *mut f64, u64, V, V),
        (_, "IsReady") => at!(ready, i16, I),
        (_, "Stop") => at!(stop, i16),
        (_, "RunStreaming") => at!(run_stream6, i16, *mut f64, i32, u64, u64, i16, u64, u32),
        (_, "GetStreamingLatestValues") => at!(latest6, i16, V, u64, V),
        (_, "MemorySegments") => at!(segments6, i16, u64, *mut u64),
        (_, "SetNoOfCaptures") => at!(captures6, i16, u64),
        (_, "GetNoOfCaptures") => at!(filled6, i16, *mut u64),
        (_, "GetTriggerInfo") => at!(infos6, i16, V, u64, u64),
        (_, "GetValuesBulk") => at!(values_of6, i16, u64, *mut u64, u64, u64, u64, u32, I),
        (_, "GetValues") => at!(values6, i16, u64, *mut u64, u64, u32, u64, I),
        _ => return None,
    })
}

/// The oldest library's functions: 0 is no.
unsafe extern "system" fn old_open<const S: u8>() -> i16 {
    // (the next that is not open)
    let next = {
        let all = STANDS.lock().unwrap_or_else(|e| e.into_inner());
        let open = |s: &str| all.iter().any(|o| o.serial == s && !o.closed);
        THERE.iter().find(|t| t.1 == S && !open(t.0)).map(|t| t.0)
    };
    let Some(serial) = next else { return 0 };
    let (mut h, name) = (0i16, std::ffi::CString::new(serial).unwrap());
    opened(S, &mut h, name.as_ptr());
    h
}
unsafe extern "system" fn old_close(h: i16) -> i16 {
    unsafe { close(h) };
    1
}
unsafe extern "system" fn old_info(h: i16, to: *mut c_char, len: i16, line: i16) -> i16 {
    let mut need = 0;
    unsafe { info(h, to, len, &mut need, line as u32) };
    need
}
unsafe extern "system" fn old_channel(h: i16, ch: i16, on: i16, dc: i16, range: i16) -> i16 {
    let there = with(h, |s| inputs(s.variant).0) as i16;
    unsafe { channel(h, ch as i32, on, dc as i32, range as i32, 0.0) };
    (ch < there && (1..=10).contains(&range)) as i16
}
unsafe extern "system" fn old_timebase(
    h: i16,
    n: i16,
    samples: i32,
    ns: *mut i32,
    units: *mut i16,
    oversample: i16,
    most: *mut i32,
) -> i16 {
    assert_eq!(oversample, 1);
    with(h, |s| {
        let holds = 8000 / s.on() as i32;
        if n > 22 || n == 0 && s.on() > 1 || samples > holds {
            return 0;
        }
        unsafe { (*ns, *units, *most) = (10 << n, 2, holds) };
        1
    })
}
unsafe extern "system" fn old_trigger(h: i16, source: i16, level: i16, how: i16, delay: f32, auto: i16) -> i16 {
    assert_eq!(auto, 0);
    with(h, |s| {
        s.simple = (source != 5).then_some((source as i32, level, how as i32 + 2));
        s.delay = delay;
    });
    1
}
unsafe extern "system" fn old_run(h: i16, n: i32, timebase: i16, oversample: i16, ms: *mut i32) -> i16 {
    assert_eq!(oversample, 1);
    unsafe { *ms = 1 };
    let before = with(h, |s| (-s.delay * n as f32 / 100.0) as i32);
    ran(h, before, n - before, timebase as u32);
    1
}
unsafe extern "system" fn old_ready(h: i16) -> i16 {
    let mut r = 0;
    unsafe { ready(h, &mut r) };
    r
}
unsafe extern "system" fn old_stop(h: i16) -> i16 {
    unsafe { stop(h) };
    1
}
unsafe extern "system" fn old_values(
    h: i16,
    a: *mut i16,
    b: *mut i16,
    c: *mut i16,
    d: *mut i16,
    over: *mut i16,
    n: i32,
) -> i32 {
    with(h, |s| {
        s.rooms.clear();
        assert!(c.is_null() == s.analog[2].is_none() && d.is_null() == s.analog[3].is_none());
        for (ch, to) in [a, b, c, d]
            .into_iter()
            .enumerate()
            .filter(|(ch, _)| s.analog[*ch].is_some())
        {
            s.rooms.insert(ch as i32, (to as usize, n));
        }
    });
    let mut some = n as u32;
    unsafe { values(h, 0, &mut some, 1, 0, 0, over) };
    some as i32
}

unsafe extern "system" fn old_stream(h: i16, every: u32, unit: i32, most: u32, stop: i16, ratio: u32, len: u32) -> i16 {
    assert_eq!((unit, stop, ratio, most), (2, 0, 1, len));
    // (rooms of its own)
    with(h, |s| {
        s.rooms.clear();
        for ch in (0..INPUTS).filter(|ch| s.analog[*ch].is_some()) {
            let room = Box::leak(vec![0i16; len as usize].into_boxed_slice());
            s.rooms.insert(ch as i32, (room.as_mut_ptr() as usize, len as i32));
        }
    });
    streams(h, every as f64, len as usize);
    1
}
type Overviews = unsafe extern "system" fn(*const *const i16, i16, u32, i16, i16, u32);
unsafe extern "system" fn old_latest(h: i16, call: Overviews) -> i16 {
    let (start, n) = streamed(h).unwrap();
    if n == 0 {
        return 0;
    }
    let of: Vec<*const i16> = with(h, |s| {
        // (a hundred lost, once)
        if s.polls == 2 && n > 300 {
            for (to, _) in s.rooms.values() {
                unsafe { std::slice::from_raw_parts_mut((*to as *mut i16).add(start + 100), 100) }.fill(i16::MIN);
            }
        }
        let of = |ch: i32| {
            s.rooms
                .get(&ch)
                .map_or(std::ptr::null(), |r| unsafe { (r.0 as *const i16).add(start) })
        };
        (0..2).flat_map(|ch| [of(ch); 2]).collect()
    });
    unsafe { call(of.as_ptr(), 0, 0, 0, 0, n as u32) };
    1
}
unsafe extern "system" fn old_short(_: i16, to: *mut i16) -> i16 {
    unsafe { *to = 0 };
    1
}

fn find(name: &str) -> Option<*const c_void> {
    let three = name.starts_with("ps3000_");
    if let Some(f) = name.strip_prefix("ps2000_").or(name.strip_prefix("ps3000_")) {
        type I = *mut i16;
        macro_rules! old {
            ($f:expr, ($($t:ty),*) -> $r:ty) => { $f as unsafe extern "system" fn($($t),*) -> $r as *const c_void };
        }
        return Some(match f {
            "open_unit" if three => old!(old_open::<OLD3>, () -> i16),
            "open_unit" => old!(old_open::<OLD>, () -> i16),
            "close_unit" => old!(old_close, (i16) -> i16),
            "get_unit_info" => old!(old_info, (i16, *mut c_char, i16, i16) -> i16),
            "set_channel" => old!(old_channel, (i16, i16, i16, i16, i16) -> i16),
            "get_timebase" => old!(old_timebase, (i16, i16, i32, *mut i32, I, i16, *mut i32) -> i16),
            "set_trigger2" => old!(old_trigger, (i16, i16, i16, i16, f32, i16) -> i16),
            "run_block" => old!(old_run, (i16, i32, i16, i16, *mut i32) -> i16),
            "ready" => old!(old_ready, (i16) -> i16),
            "stop" => old!(old_stop, (i16) -> i16),
            "run_streaming_ns" => old!(old_stream, (i16, u32, i32, u32, i16, u32, u32) -> i16),
            "get_streaming_last_values" => old!(old_latest, (i16, Overviews) -> i16),
            "overview_buffer_status" => old!(old_short, (i16, I) -> i16),
            "get_values" => old!(old_values, (i16, I, I, I, I, I, i32) -> i32),
            _ => return None,
        });
    }
    for later in ["psospa", "ps6000a"] {
        if let Some(f) = name.strip_prefix(later) {
            return find_later(later, f);
        }
    }
    for older in ["ps4000", "ps6000"] {
        if let Some(f) = name.strip_prefix(older).filter(|f| !f.starts_with('a')) {
            return find_older(older, f);
        }
    }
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
        (_, "GetAnalogueOffset") => at!(adds, i16, i32, i32, Ns, Ns),
        ("ps3000a" | "ps5000a", "SetBandwidthFilter") => at!(band, i16, i32, i32),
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
        (_, "MemorySegments") => at!(segments, i16, u32, *mut i32),
        (_, "SetNoOfCaptures") => at!(captures, i16, u32),
        (_, "GetNoOfCaptures") => at!(filled, i16, *mut u32),
        ("ps3000a" | "ps5000a", "GetTriggerInfoBulk") => at!(infos, i16, V, u32, u32),
        (_, "GetValuesBulk") => at!(values_of, i16, *mut u32, u32, u32, u32, i32, I),
        (_, "GetValues") => at!(values, i16, u32, *mut u32, u32, i32, u32, I),
        (_, "RunStreaming") => at!(run_stream, i16, *mut u32, i32, u32, u32, i16, u32, i32, u32),
        (_, "GetStreamingLatestValues") => at!(latest, i16, Call, V),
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
    // (the oldest are told of only by opening them: only their own test does)
    SERIES.iter().filter(|s| !s.first()).map(api).collect()
}
fn one_stand(name: &str) -> Vec<Arc<Api>> {
    let series = SERIES.iter().find(|s| s.name == name).unwrap();
    vec![Arc::new(Api {
        series,
        of: Of::StandIn(find),
    })]
}
fn old_stands() -> Vec<Arc<Api>> {
    one_stand("2200")
}
fn first_3000_stands() -> Vec<Arc<Api>> {
    one_stand("3000 (first)")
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
    assert_eq!(all.len(), THERE.iter().filter(|t| !matches!(t.1, OLD | OLD3)).count());
    assert_eq!(
        (&*all[0].source, &*all[0].label),
        ("picoscope:T2/mso", "PicoScope 2000 series T2/mso")
    );
    let none = Pico { libraries: Vec::new };
    assert!(none.list().unwrap().is_empty());
    assert!(none.none().unwrap().starts_with("PicoSDK is not installed"));
    let why = none.open("", &Open::new("test")).err().unwrap().to_string();
    assert!(why.contains("PicoSDK is not installed"), "{why}");
    let why = pico().open("X/1", &Open::new("test")).err().unwrap().to_string();
    assert!(
        why.contains("no PicoScope X/1 of the 2000 / 3000 / 4000A / 5000 / 6000E / 3000E / 4000 / 6000 series"),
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
        // (one block, or several; with a trigger, or without)
        [
            4_000_000, 4_000_000, 4_000_000, 4_000_000, 2_000_000, 2_000_000, 2_000_000, 2_000_000
        ]
    );

    let mut r = request(&["D0", "D9"], &["A", "B"], 10_000_000, 5000);
    trigger(&mut r, "D0", "rise", None);
    r.pretrigger = Some(1200);
    r.threshold_v = Some(2.5);
    let got = d.capture(&r, &Ctl::new()).unwrap();
    // 96 or 104 ns: by its ratio the slower is nearer to 100
    assert_eq!(got.tick_hz, (9_615_384_615, 1000));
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

    // each call with what it took and gave, and the samples, are there for a report; its serial number is not to be
    let said = wireskein_capture::talk::said();
    let there = |from: &str, of: &str| {
        let mut all = said.first.iter().chain(&said.last).filter(|e| e.of == api::OF);
        assert!(
            all.any(|e| e.text.starts_with(from) && e.text.contains(of)),
            "{from} {of}"
        );
    };
    there("ps3000aOpenUnit(->", ", ptr) = 0");
    there("ps3000aGetValues(", ", 0, ->5000, 1, 0, 0, ->0) = 0");
    there("samples of 0: 5000", "2 bytes");
    assert!(said.secrets.iter().any(|s| s == "T3/first"));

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
        assert_eq!(s.powered, (of == "T3/power").then_some(0x11E));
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
    for bad in [
        "T5/bits?A=3",
        "T5/bits?bits=9",
        "T5/bits?I=5",
        "T5/bits?coupling=50",
        "T5/bits?probe=3",
    ] {
        assert!(pico().open(bad, &Open::new("test")).is_err(), "{bad}");
    }
    // through a 10x probe on B: what is at its tip, the trigger's volts too
    let mut d = device("T5/bits?B=1&probe_B=10&probe=1");
    let mut r = request(&[], &["A", "B"], 1_000_000, 1000);
    trigger(&mut r, "B", "rise", Some(5.0));
    let got = d.capture(&r, &Ctl::new()).unwrap();
    // (the input itself has 2.5 V, more than its range of 1 V)
    assert!((volt(&got.channels[1], 0) - 10.0).abs() < 1e-3 && (volt(&got.channels[0], 0) - 2.0).abs() < 1e-3);
    assert_eq!(last("T5/bits").simple, Some((1, FULL / 2, 2)));
    let probe = &got.meta["probe"];
    assert_eq!(probe["range_v"], json!({"A": 5.0, "B": 10.0}));
    assert_eq!(probe["divided_by"], json!({"A": 1.0, "B": 10.0}));
    let note = got.meta["capture_notes"][0].as_str().unwrap();
    assert_eq!(
        note,
        "B: went past ±10 V, the range of B with its 10x probe, and is cut there"
    );
    let why = |r: &Request| device("T3/over").capture(r, &Ctl::new()).err().unwrap().to_string();
    let mut r = request(&[], &["A"], 1_000_000, 1000);
    trigger(&mut r, "A", "rise", Some(6.0));
    assert!(why(&r).contains("past the input's range (±5 V)"));
    let mut r = request(&[], &["A"], 1_000_000, 1000);
    r.analog[0].2 = Some(3);
    assert!(why(&r).contains("picoscope:?A=2"));
}

#[test]
fn the_middle_of_a_range_is_a_voltage_of_its_own_and_the_bandwidth_is_limited() {
    // -1 V and 2 V in a range of ±2 V around 0.5 V (B: 2.5 V steady, around 0 V)
    let mut d = device("T5/two?range=2&offset_A=0.5&B=5&bandwidth_limit");
    let mut r = request(&[], &["A", "B"], 1_000_000, 1000);
    trigger(&mut r, "A", "rise", Some(1.5));
    r.pretrigger = Some(100);
    let got = d.capture(&r, &Ctl::new()).unwrap();
    let s = last("T5/two");
    assert_eq!((s.adds[0], s.adds[1]), (-0.5, 0.0));
    assert_eq!(s.bands[..2], [20_000_000; 2]);
    // (1 V above the middle: half way to the top of the range)
    assert_eq!(s.simple, Some((0, FULL / 2, 2)));
    let at = |c: usize, k| volt(&got.channels[c], k);
    for (is, v) in [(at(0, 0), -1.0), (at(0, 200), 2.0), (at(1, 0), 2.5)] {
        assert!((is - v).abs() < 2e-4, "{is} {v}");
    }
    let probe = &got.meta["probe"];
    assert_eq!(probe["range_v"], json!({"A": 2.0, "B": 5.0}));
    assert_eq!(probe["offset_v"], json!({"A": 0.5, "B": 0.0}));
    assert_eq!(probe["bandwidth_limit_hz"], json!(20_000_000));
    assert!(got.meta.get("capture_notes").is_none());

    // through a 10x probe it is at the tip, as the range is; past it, said as it is there; a small range's too
    let mut d = device("T3/four?probe=10");
    let mut r = request(&[], &["A"], 1_000_000, 1000);
    r.set_option("range_a", &json!("0.2")).unwrap();
    r.set_option("offset_a", &json!(1.0)).unwrap();
    let got = d.capture(&r, &Ctl::new()).unwrap();
    let s = last("T3/four");
    assert!((s.adds[0] + 0.1).abs() < 1e-6 && s.bands[0] == 0);
    assert!((volt(&got.channels[0], 0) - 3.0).abs() < 1e-3);
    let note = got.meta["capture_notes"][0].as_str().unwrap();
    assert!(
        note.starts_with("A: went past -1 to 3 V, the range of A with its 10x probe"),
        "{note}"
    );

    // the later form's take both with the input
    for (of, volts) in [
        ("T6/bare?A=2&offset=0.5&bandwidth_limit", 2.0),
        ("E3/mso?A=2&offset=0.5&bandwidth_limit=true", 2.0),
    ] {
        let r = request(&[], &["A"], 1_000_000, 1000);
        let got = device(of).capture(&r, &Ctl::new()).unwrap();
        let s = last(of.split_once('?').unwrap().0);
        assert_eq!((s.adds[0], s.bands[0]), (-0.5, 20_000_000), "{of}");
        assert!((volt(&got.channels[0], 0) - volts).abs() < 2e-4, "{of}");
    }

    // one past what the range allows, one without it, one without the limit
    let why = |of: &str, set: &[(&str, Value)]| {
        let mut r = request(&[], &["A"], 1_000_000, 1000);
        for (k, v) in set {
            r.set_option(k, v).unwrap();
        }
        trigger(&mut r, "A", "rise", Some(9.0));
        device(of).capture(&r, &Ctl::new()).err().unwrap().to_string()
    };
    assert_eq!(
        why("T5/two?A=2&offset=5", &[]),
        "picoscope: offset_A=5: with a range of ±2 V its middle can be -2.5 to 2.5 V"
    );
    assert!(why("T2/mso?offset=1", &[]).contains("around 0 V"));
    assert!(why("T5/two?A=2&offset=2", &[]).contains("past the input's range (0 to 4 V)"));
    let has = |of: &str, k: &str| device(of).caps().unwrap().options.iter().any(|o| o.key == k);
    assert!(has("T3/four", LIMIT) && has("T5/two", LIMIT) && !has("T3/plain", LIMIT) && !has("T2/mso", LIMIT));
    assert!(has("T3/plain", "offset_a") && !has("OLD4/four", "offset_a"));
    for bad in [
        "T5/two?offset=",
        "T5/two?offset=x",
        "T5/two?offset_I=1",
        "T5/two?bandwidth_limit=5",
    ] {
        assert!(pico().open(bad, &Open::new("test")).is_err(), "{bad}");
    }
}

#[test]
fn a_trigger_on_the_scopes_own_input_takes_no_channel() {
    let mut d = device("T5/two");
    let mut r = request(&[], &["A"], 1_000_000, 1000);
    trigger(&mut r, "EXT", "fall", Some(2.5));
    r.pretrigger = Some(100);
    let got = d.capture(&r, &Ctl::new()).unwrap();
    // (half of its 5 V, whatever the inputs' ranges are)
    assert_eq!(last("T5/two").simple, Some((4, 16384, 3)));
    assert_eq!((got.channels.len(), &got.meta["trigger_tick"]), (1, &json!(100)));
    let why = |of: &str, kind: &str, volts| {
        let mut r = request(&[], &["A"], 1_000_000, 1000);
        trigger(&mut r, "EXT", kind, volts);
        let e = r.check().and_then(|()| device(of).capture(&r, &Ctl::new()));
        e.err().unwrap().to_string()
    };
    assert!(why("T5/two", "rise", None).contains("give the volts it crosses (EXT:rise:1.5)"));
    assert!(why("T5/two", "rise", Some(6.0)).contains("this input takes -5 to 5 V"));
    assert!(why("T5/two", "high", Some(1.0)).contains("takes rise/fall"));
    assert!(why("T3/plain", "rise", Some(1.0)).contains("no external trigger input"));
    assert!(why("T5/bits", "rise", Some(1.0)).contains("no external trigger input"));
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
    assert_eq!((s.analog, s.ports.len()), (2, 0));
    s.turn(
        &On {
            analog: vec![(
                0,
                Input {
                    coupling: 1,
                    range: 8,
                    volts: 5.0,
                    add: 0.0,
                    limited: None,
                },
            )],
            ports: vec![],
        },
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

#[test]
fn the_later_series_are_called_in_their_own_form() {
    for (of, volts, model) in [
        ("T6/pods", 6144, "PicoScope 6425E"),
        ("E3/mso", 1500, "PicoScope 3418E MSO"),
    ] {
        let mut d = device(of);
        assert_eq!(d.facts()["model"], json!(model));
        let c = d.caps().unwrap();
        assert_eq!(c.lines.len(), 20, "{of}");
        assert_eq!(c.memory.as_ref().unwrap().limits[0].max_hz, 5_000_000_000);
        // (more than 31 bits count)
        assert_eq!(c.memory.as_ref().unwrap().held[0].samples, 4 << 30);
        let mut r = request(&["D0", "D9"], &["A", "B"], 156_250_000, 3000);
        trigger(&mut r, "D9", "fall", None);
        r.pretrigger = Some(700);
        r.set_option("coupling", &json!("dc50")).unwrap();
        r.set_option("range_b", &json!("20")).unwrap();
        r.set_option("bits", &json!("10")).unwrap();
        let got = d.capture(&r, &Ctl::new()).unwrap();
        assert_eq!(
            (got.tick_hz, got.meta["trigger_tick"].as_i64()),
            ((156_250_000, 1), Some(700))
        );
        let c = &got.channels;
        assert_eq!([bit(&c[0], 699), bit(&c[0], 700), bit(&c[1], 5)], [1, 0, 1]);
        assert!((volt(&c[2], 699) - 2.0).abs() < 2e-4 && (volt(&c[3], 9) - 2.5).abs() < 1e-3);
        let s = last(of);
        assert_eq!((s.digital, s.condition, s.simple), (Some((9, 4)), true, None));
        assert_eq!((s.ports, s.resolution), ([Some(volts); 2], 10));
        assert_eq!(
            (s.analog[0], s.analog[1], s.analog[2]),
            (Some((50, 8)), Some((50, 10)), None)
        );

        // on a voltage, of fewer lines: nothing of the last is left
        let mut r = request(&[], &["C"], 1_000_000, 1000);
        trigger(&mut r, "C", "rise", Some(1.0));
        r.pretrigger = Some(10);
        let got = d.capture(&r, &Ctl::new()).unwrap();
        assert!(volt(&got.channels[0], 9) < -0.9 && volt(&got.channels[0], 10) > 1.9);
        let s = last(of);
        assert_eq!((s.digital, s.simple), (None, Some((2, 6502, 2))));
        assert_eq!(
            (s.rooms.keys().copied().collect::<Vec<_>>(), s.ports),
            (vec![2], [None; 2])
        );
    }
    // one of eight inputs, without its pods
    let c = device("T6/bare").caps().unwrap();
    assert_eq!((c.lines.len(), c.thresholds), (8, Thresholds::Fixed));
    let why = |a: &str| pico().open(a, &Open::new("test")).err().unwrap().to_string();
    assert!(why("E3/mso?bits=12").contains("takes one of 8, 10"));
    assert!(why("T3/plain?bits=12").contains("no such setting"));
}

#[test]
fn a_2204a_is_called_by_the_library_before_the_a_api() {
    // (the second of two: the first is opened to see which it is, and closed again)
    let old = Pico { libraries: old_stands };
    let all: Vec<String> = old.list().unwrap().into_iter().map(|f| f.label).collect();
    assert_eq!(all, ["PicoScope 2200 series OLD/1", "PicoScope 2200 series OLD/2"]);
    let mut d = old.open("OLD/2?range=2", &Open::new("test")).unwrap();
    let c = d.caps().unwrap();
    assert_eq!((c.lines.len(), c.options.len()), (2, 6));
    assert_eq!(c.memory.as_ref().unwrap().limits[0].max_hz, 100_000_000);
    let mut r = request(&[], &["A", "B"], 1_000_000, 3000);
    trigger(&mut r, "A", "fall", Some(1.0));
    r.pretrigger = Some(777);
    let got = d.capture(&r, &Ctl::new()).unwrap();
    // (of 10 ns doubled again and again, 1.28 us nearer than 0.64)
    assert_eq!((got.tick_hz, got.samples), ((781_250, 1), Some(3000)));
    let v = |k| volt(&got.channels[0], k);
    assert!(v(776) > 1.9 && v(777) < -0.9, "{} {}", v(776), v(777));
    assert_eq!(got.meta["capture_notes"].as_array().unwrap().len(), 2);
    let s = last("OLD/2");
    assert_eq!((s.simple, s.analog[1]), (Some((0, 16384, 3)), Some((1, 7))));
    let mut why = |r: &Request| d.capture(r, &Ctl::new()).err().unwrap().to_string();
    assert!(why(&request(&[], &["A", "B"], 1_000_000, 5000)).contains("keeps 4000 with these lines"));
    assert!(why(&request(&[], &["A"], 1, 100)).contains("slower than the PicoScope's clock goes"));
    let mut r = request(&[], &["A"], 1_000_000, 100);
    trigger(&mut r, "A", "high", Some(1.0));
    assert!(why(&r).contains("a 2205A triggers as the voltage rises or falls"));
    // (its memory is not divided)
    assert!(why(&repeat(&[], &["A"], 100, 2)).contains("mode repeat"));

    // a stream of it: where samples are marked as lost it is cut, and the voltages after are where they were
    let mut r = stream(&[], &["A", "B"], 1_000_000, 0.4);
    r.set_option("range_b", &json!("5")).unwrap();
    let got = streamed_well("OLD/2", &mut *d, &r);
    let parts = got.parts.as_ref().unwrap();
    assert!(parts.len() > 1 && got.lost.len() + 1 == parts.len(), "{:?}", got.lost);
    whole(&got);
    let why = d
        .capture(&stream(&[], &["A"], 2_000_000, 0.1), &Ctl::new())
        .err()
        .unwrap();
    assert!(why.to_string().contains("1000000 Hz at most"), "{why}");
}

#[test]
fn those_before_the_a_api_are_called_by_libraries_of_their_own() {
    // (4262: 16 bits, its full scale and its clock its own)
    for (of, lines, hz, ns) in [
        ("OLD4/four", 4, 80_000_000, 50.0),
        ("OLD4/fine", 2, 10_000_000, 100.0),
        ("OLD6/four", 4, 5_000_000_000, 51.2),
    ] {
        let mut d = device(of);
        let c = d.caps().unwrap();
        assert_eq!(
            (c.lines.len(), c.memory.as_ref().unwrap().limits[0].max_hz),
            (lines, hz),
            "{of}"
        );
        let mut r = request(&[], &["A", "B"], (1e9 / ns) as u64, 3000);
        trigger(&mut r, "A", "fall", Some(1.0));
        r.pretrigger = Some(600);
        r.set_option("range_b", &json!("10")).unwrap();
        let got = d.capture(&r, &Ctl::new()).unwrap();
        assert_eq!(got.tick_hz.0, (1e9 / ns) as u64, "{of}");
        let v = |c: usize, k| volt(&got.channels[c], k);
        assert!((v(0, 599) - 2.0).abs() < 2e-4 && (v(0, 600) + 1.0).abs() < 2e-4, "{of}");
        assert!((v(1, 5) - 2.5).abs() < 4e-4, "{of}");
        let s = last(of);
        let level = (s.full() as f64 / 5.0).round() as i16;
        assert_eq!((s.simple, s.stops), (Some((0, level, 3)), 1), "{of}");
        assert_eq!(
            (s.analog[0], s.analog[1], s.analog[2]),
            (Some((1, 8)), Some((1, 9)), None)
        );
    }
    // into 50 ohms, where it can: by its own number
    let mut d = device("OLD6/four?coupling=dc50&range=2");
    d.capture(&request(&[], &["C"], 1_000_000, 100), &Ctl::new()).unwrap();
    assert_eq!(last("OLD6/four").analog[2], Some((2, 7)));
}

#[test]
fn a_6407_has_one_range_into_50_ohms() {
    let mut d = device("OLD6/one");
    let c = d.caps().unwrap();
    let o = |k: &str| c.options.iter().find(|o| o.key == k).unwrap().default.clone();
    assert_eq!((o("range_a"), o("coupling")), (json!("0.1"), json!("dc50")));
    let got = d.capture(&request(&[], &["D"], 1_000_000, 100), &Ctl::new()).unwrap();
    assert_eq!(last("OLD6/one").analog[3], Some((2, 3)));
    assert_eq!(got.meta["probe"]["range_v"], json!({"D": 0.1}));
    let why = pico().open("OLD6/one?A=5", &Open::new("test")).err().unwrap();
    assert!(why.to_string().contains("a 6407 has 0.1 alone"), "{why}");
}

#[test]
fn the_first_3000_is_called_as_a_2204a_is_with_all_four_inputs() {
    let old = Pico {
        libraries: first_3000_stands,
    };
    let mut d = old.open("OLD3/1", &Open::new("test")).unwrap();
    assert_eq!(d.caps().unwrap().lines.len(), 4);
    let mut r = request(&[], &["A", "C", "D"], 1_000_000, 1000);
    trigger(&mut r, "D", "rise", Some(1.0));
    r.pretrigger = Some(100);
    let got = d.capture(&r, &Ctl::new()).unwrap();
    for c in &got.channels {
        assert!(volt(c, 99) < -0.9 && volt(c, 100) > 1.9);
    }
    assert_eq!(last("OLD3/1").simple.map(|s| (s.0, s.2)), Some((3, 2)));
}

fn repeat(logic: &[&str], analog: &[&str], n: u64, parts: u64) -> Request {
    let mut r = request(logic, analog, 1_000_000, n);
    (r.mode, r.segments) = (Mode::Repeat, Some(parts));
    r
}

#[test]
fn a_repeat_takes_lines_and_voltages_at_each_trigger() {
    // (the scope, the lines it has, and whether it tells when its triggers came)
    let of: [(&str, &[&str], bool); 5] = [
        ("T5/two", &[], true),
        ("T3/four", &["D0", "D9"], false),
        ("T6/parts", &["D0"], true),
        ("OLD4/parts", &[], false),
        ("OLD6/parts", &[], false),
    ];
    for (of, logic, tells) in of {
        let mut d = device(of);
        assert!(d.caps().unwrap().modes.contains(&Mode::Repeat));
        let mut r = repeat(logic, &["A"], 2000, 5);
        trigger(&mut r, "A", "rise", Some(0.5));
        r.pretrigger = Some(300);
        let got = d.capture(&r, &Ctl::new()).unwrap();
        assert!(got.lost.is_empty() && got.layout == "segments", "{of}");
        let parts = got.parts.unwrap();
        assert_eq!(parts.len(), 5, "{of}");
        for (k, p) in parts.iter().enumerate() {
            assert_eq!((p.samples, p.meta["trigger_tick"].as_i64()), (Some(2000), Some(300)));
            let a = p.channels.last().unwrap();
            let high = 2.0 - 0.1 * k as f64;
            assert!(volt(a, 299) < -0.99 && (volt(a, 300) - high).abs() < 1e-3, "{of} {k}");
            if !logic.is_empty() {
                assert_eq!([bit(&p.channels[0], 299), bit(&p.channels[0], 300)], [0, 1], "{of} {k}");
            }
            let k = k as i64;
            assert_eq!(p.tick0, tells.then_some(2000 * k + 777 * k * (k + 1) / 2), "{of}");
        }
        let said = got.meta.get("capture_notes").map_or(String::new(), |n| n.to_string());
        assert_eq!(said.contains("this scope does not tell"), !tells, "{of}: {said}");
        // its memory is whole again
        let s = last(of);
        assert_eq!((s.parts, s.captures), (1, 1), "{of}");
        // all five with one call, where the library has it (one that then fails: each by itself)
        assert_eq!(s.together, !of.starts_with("OLD") as u32, "{of}");
        let got = d.capture(&request(&[], &["A"], 1_000_000, 100), &Ctl::new()).unwrap();
        assert_eq!((got.samples, got.parts.is_none()), (Some(100), true));
    }
}

#[test]
fn a_repeat_keeps_what_it_took_before_its_triggers_ended() {
    let mut d = device("T3/few");
    let mut r = repeat(&[], &["A"], 1000, 6);
    trigger(&mut r, "A", "rise", Some(0.5));
    r.timeout_s = 0.3;
    let got = d.capture(&r, &Ctl::new()).unwrap();
    assert_eq!(got.parts.as_ref().unwrap().len(), 2);
    let l = &got.lost[0];
    assert!(
        l.stopped && l.after_part == 1 && l.reason.ends_with("2 of 6 acquisitions"),
        "{l:?}"
    );
    // stopped by the user: no loss
    r.timeout_s = 100.0;
    let ctl = Ctl::new();
    let c = ctl.clone();
    let t = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        c.stop();
    });
    let got = d.capture(&r, &ctl).unwrap();
    t.join().unwrap();
    assert!(got.lost.is_empty() && got.parts.as_ref().unwrap().len() == 2);
    assert!(got.meta["capture_notes"].to_string().contains("stopped after 2 of 6"));
    // without a trigger, one after another
    let got = d.capture(&repeat(&[], &["A", "B"], 100, 2), &Ctl::new()).unwrap();
    assert!(
        got.parts
            .unwrap()
            .iter()
            .all(|p| p.meta.is_empty() && p.tick0.is_none())
    );
    // more than it holds, and more than it takes in a row
    let why = |r: Request, d: &mut Box<dyn Device>| d.capture(&r, &Ctl::new()).unwrap_err().to_string();
    let e = why(repeat(&[], &["A"], 1_000_000, 8), &mut d);
    assert!(
        e.contains("keeps 500000 with these lines in each of 8 acquisitions"),
        "{e}"
    );
    let e = why(repeat(&[], &["A"], 10, 2000), &mut d);
    assert!(e.contains("more parts than its memory is divided into"), "{e}");
    assert_eq!(last("T3/few").parts, 1);
}

fn stream(logic: &[&str], analog: &[&str], hz: u64, s: f64) -> Request {
    let mut r = request(logic, analog, hz, 0);
    r.mode = Mode::Stream;
    r.duration_s = Some(s);
    r.on_loss_stop = false;
    r
}
/// A stream of scope `of`, again where the computer the test runs on was too busy to read it in time (samples are then
/// lost in truth).
fn streamed_well(of: &str, d: &mut dyn Device, r: &Request) -> Acquired {
    let mut got = d.capture(r, &Ctl::new()).unwrap();
    for _ in 0..8 {
        if last(of).stream.is_some_and(|s| s.away < Duration::from_millis(400)) {
            break;
        }
        got = d.capture(r, &Ctl::new()).unwrap();
    }
    got
}
/// Every sample of a stream is where it was, in each of its parts: D0, A and C the square wave, D9 high, B at 2.5 V.
fn whole(got: &Acquired) -> u64 {
    let mut all = 0;
    for p in got.parts.as_ref().unwrap() {
        let (from, n) = (p.tick0.unwrap_or(0) as usize, p.samples.unwrap());
        all += n;
        for c in &p.channels {
            let long = if let Chan::Analog(a) = c { a.n } else { c.end() };
            assert_eq!(long, n, "{}", c.name());
            let bits = match c {
                Chan::Bits { data, .. } => data.bytes().unwrap(),
                _ => vec![],
            };
            let bit = |k: usize| bits[k / 8] >> (k % 8) & 1 == 1;
            for k in (0..n as usize).step_by(7) {
                let high = (from + k) / 500 % 2 == 0;
                let ok = match c.name() {
                    "D0" => bit(k) == high,
                    "D9" => bit(k),
                    "B" => (volt(c, k) - 2.5).abs() < 0.05,
                    _ => (volt(c, k) - if high { 2.0 } else { -1.0 }).abs() < 0.05,
                };
                assert!(ok, "{} {from}+{k}", c.name());
            }
        }
    }
    all
}

#[test]
fn a_stream_brings_lines_and_voltages_together_in_each_form_of_the_call() {
    for (of, logic, analog, hz) in [
        ("T5/goes", &["D0", "D9"][..], &["A", "B"][..], 2_000_000u64),
        ("T5/goes", &["D0"], &[], 1_000_000),
        ("T3/plain", &[], &["A", "B"], 500_000),
        ("T6/pods", &["D9", "D0"], &["B", "A"], 1_000_000),
        ("E3/mso", &["D0"], &["C"], 400_000),
        ("OLD4/four", &[], &["A"], 1_000_000),
        ("OLD6/four", &[], &["A", "C"], 1_000_000),
    ] {
        let mut d = device(of);
        let got = streamed_well(of, &mut *d, &stream(logic, analog, hz, 0.3));
        assert_eq!(got.tick_hz, (hz, 1), "{of}");
        assert!(got.lost.is_empty(), "{of}: {:?}", got.lost);
        let parts = got.parts.as_ref().unwrap();
        assert_eq!((parts.len(), whole(&got)), (1, hz * 3 / 10), "{of}");
        let names: Vec<&str> = parts[0].channels.iter().map(|c| c.name()).collect();
        assert_eq!(names, [logic, analog].concat(), "{of}");
        assert_eq!(got.meta["stream"]["stopped"], json!(false));
        assert!(last(of).stops >= 1, "{of}");
        // a block after it, by the same scope
        let ids: Vec<&str> = analog.iter().take(1).copied().collect();
        let got = d.capture(&request(&logic[..logic.len().min(1)], &ids, hz, 1000), &Ctl::new());
        assert_eq!(got.unwrap().samples, Some(1000), "{of}");
    }
}

#[test]
fn a_stream_with_no_end_is_stopped_and_one_with_losses_says_where() {
    // (stopped by what has come, not by the time: a busy computer starts late)
    let flag = Arc::new(std::sync::OnceLock::<Arc<std::sync::atomic::AtomicBool>>::new());
    let stop = flag.clone();
    let ctl = Ctl::new().hearing(move |p| {
        if p.bytes >= 600_000 {
            stop.get().unwrap().store(true, std::sync::atomic::Ordering::SeqCst);
        }
    });
    flag.set(ctl.stop_flag()).unwrap();
    let mut r = stream(&["D0"], &["A"], 1_000_000, 0.0);
    r.duration_s = Some(wireskein_capture::soft::UNTIL_STOPPED_S);
    let got = device("T5/stream").capture(&r, &ctl).unwrap();
    // (one that was read late has lost some)
    let late = last("T5/stream").stream.unwrap().away > Duration::from_millis(400);
    assert!(late || got.lost.is_empty() && whole(&got) > 100_000);
    assert!(!got.lost.is_empty() || got.meta["stream"]["stopped"] == json!(true));

    // this computer was away for longer than there is room for: what is before it is whole, and a loss is there
    let mut r = stream(&["D0"], &["A"], 1_000_000, 2.0);
    let got = device("T3/late").capture(&r, &Ctl::new()).unwrap();
    let parts = got.parts.as_ref().unwrap().len();
    assert!(parts >= 2 && got.lost.len() + 1 >= parts, "{:?}", got.lost);
    let mut first = got;
    first.parts.as_mut().unwrap().truncate(1);
    assert!(whole(&first) > 1000);

    // it fails on the way: what came is kept
    let got = device("T3/fails").capture(&r, &Ctl::new()).unwrap();
    assert!(whole(&got) > 1000);
    assert_eq!(got.meta["ended_by"], json!("link"));
    assert!(got.lost[0].reason.contains("its stream failed"), "{:?}", got.lost);

    let mut why = |of: &str, f: &dyn Fn(&mut Request)| {
        r = stream(&["D0"], &["A"], 1_000_000, 1.0);
        f(&mut r);
        device(of).capture(&r, &Ctl::new()).err().unwrap().to_string()
    };
    assert!(why("T3/silent", &|_| {}).contains("sent nothing"));
    assert!(why("T3/over", &|r| r.duration_s = Some(1000.0)).contains("at most in one recording"));
    assert!(why("T3/over", &|r| r.rate_hz = 100_000_000).contains("streams 62500000 Hz at most"));
}
