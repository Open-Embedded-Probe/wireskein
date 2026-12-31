//! The functions of PicoSDK, the maker's library, which the user installs: one library a series, all of the same
//! functions under their own prefix (`ps3000aRunBlock`), some with an argument more or less. Written from the
//! programmer's guides of each series, and for the 3000E, whose guide is not to be had, from the maker's open
//! Python wrappers (pyPicoSDK); nothing of the library is in WireSkein.

use crate::library::{Args, Of, Shown, given, load, wrote};
use std::cell::Cell;
use std::collections::HashMap;
use std::ffi::{c_char, c_void};
use std::path::PathBuf;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use wireskein_capture::{Error, Result};

/// The kind these are in a report.
pub(super) const OF: &str = "picoscope";

/// A series of scopes with a library of its own.
#[derive(Debug, PartialEq)]
pub(super) struct Series {
    pub(super) prefix: &'static str,
    pub(super) name: &'static str,
    /// GetTimebase2 and RunBlock have an `oversample` argument (not used)
    oversample: bool,
    /// The bits a value has, where they are a setting, each with its number (the first: as it is opened)
    pub(super) bits: &'static [(&'static str, i32)],
    /// ChangePowerSource is there: a scope that runs on USB alone asks for it
    power: bool,
    /// The volts of its widest range
    pub(super) widest: f64,
    /// Of the later form (`PicoDeviceEnums.h`): inputs turned on and off by functions of their own, 64-bit counts
    pub(super) later: bool,
    /// The most samples a second it streams of one input (or eight digital lines) on its fastest link, by its guide:
    /// a scope may take less, and says so
    stream: u64,
}

const FIVE: [(&str, i32); 5] = [("8", 0), ("12", 1), ("14", 2), ("15", 3), ("16", 4)];

pub(super) const SERIES: [Series; 10] = [
    Series {
        prefix: "ps2000a",
        name: "2000",
        oversample: true,
        bits: &[],
        power: false,
        widest: 20.0,
        later: false,
        stream: 31_250_000,
    },
    Series {
        prefix: "ps3000a",
        name: "3000",
        oversample: true,
        bits: &[],
        power: true,
        widest: 20.0,
        later: false,
        stream: 125_000_000,
    },
    Series {
        prefix: "ps4000a",
        name: "4000A",
        oversample: false,
        bits: &[],
        power: true,
        widest: 200.0,
        later: false,
        stream: 160_000_000,
    },
    Series {
        prefix: "ps5000a",
        name: "5000",
        oversample: false,
        bits: &FIVE,
        power: true,
        widest: 20.0,
        later: false,
        stream: 125_000_000,
    },
    Series {
        prefix: "ps6000a",
        name: "6000E",
        oversample: false,
        bits: &[("8", 0), ("10", 10), ("12", 1)],
        power: false,
        widest: 20.0,
        later: true,
        stream: 312_500_000,
    },
    Series {
        prefix: "psospa",
        name: "3000E",
        oversample: false,
        bits: &[("8", 0), ("10", 10)],
        power: false,
        widest: 20.0,
        later: true,
        stream: 312_500_000,
    },
    Series {
        prefix: FIRST,
        name: "2200",
        oversample: true,
        bits: &[],
        power: false,
        widest: 20.0,
        later: false,
        stream: 1_000_000,
    },
    Series {
        prefix: FIRST_3000,
        name: "3000 (first)",
        oversample: true,
        bits: &[],
        power: false,
        widest: 200.0,
        later: false,
        stream: 1_000_000,
    },
    Series {
        prefix: OLD_4000,
        name: "4000",
        oversample: true,
        bits: &[],
        power: false,
        widest: 100.0,
        later: false,
        stream: 6_666_667,
    },
    Series {
        prefix: OLD_6000,
        name: "6000",
        oversample: true,
        bits: &[],
        power: false,
        widest: 20.0,
        later: false,
        stream: 156_250_000,
    },
];

/// The library of the 2204A and 2205A (and the 2104 to 2205 before them), older than the A API: functions of its own
/// (`first`), without the numbers of what went wrong.
const FIRST: &str = "ps2000";
/// The same functions, for the first of the 3000: 3204 to 3206, 3224, 3424 and 3425.
const FIRST_3000: &str = "ps3000";
/// The forms between those and the A API's: 4223 to 4227, 4262, 4423 and 4424; 6402 to 6404 and 6407, of any letter.
const OLD_4000: &str = "ps4000";
const OLD_6000: &str = "ps6000";

impl Series {
    /// Of the first form.
    pub(super) fn first(&self) -> bool {
        matches!(self.prefix, FIRST | FIRST_3000)
    }
    /// Its inputs can be of 50 ohms.
    pub(super) fn fifty(&self) -> bool {
        self.later || self.prefix == OLD_6000
    }
    /// The middle of its inputs' ranges can be another voltage than 0.
    pub(super) fn offsets(&self) -> bool {
        !self.first() && self.prefix != OLD_4000
    }
    /// This one has the 20 MHz limit of its inputs' bandwidth (as the guides say: the 3400 and the 3000D, every 5000).
    pub(super) fn limits(&self, variant: &str) -> bool {
        match self.prefix {
            "ps3000a" => variant.starts_with("34") || variant.get(4..5) == Some("D"),
            "ps5000a" => true,
            _ => self.later,
        }
    }
    /// This one has an input for a trigger alone (as the guides say: the 2206 to 2208 but the B, the 3000D, the 5000
    /// without digital lines).
    pub(super) fn external(&self, variant: &str) -> bool {
        match self.prefix {
            "ps2000a" => {
                ["2206", "2207", "2208"].iter().any(|v| variant.starts_with(v)) && variant.get(4..5) != Some("B")
            }
            "ps3000a" => variant.get(4..5) == Some("D"),
            "ps5000a" => !variant.contains("MSO"),
            _ => false,
        }
    }
    /// The most samples a second it streams with so many inputs on (eight digital lines are one).
    pub(super) fn streams(&self, inputs: usize) -> u64 {
        if self.first() {
            return self.stream;
        }
        self.stream / inputs.max(1).next_power_of_two() as u64
    }
}

/// The trigger's own input as a source, and the volts its counts (15 bits and a sign) go to.
pub(super) const EXTERNAL_INPUT: i32 = 4;
pub(super) const EXTERNAL_VOLTS: f64 = 5.0;

/// What the calls answer with (PicoStatus.h).
const OK: u32 = 0;
const NOT_FOUND: u32 = 0x03;
const INVALID_TIMEBASE: u32 = 0x0E;
const TOO_MANY_SAMPLES: u32 = 0x1D;
const BUSY: u32 = 0x27;
const INVALID_INTERVAL: u32 = 0x2B;
/// (of the later form's stream: the room it was given is used up)
const WAITING_FOR_ROOM: u32 = 0x197;
const NO_POWER_SUPPLY: u32 = 0x11A;
const NOT_USB3: u32 = 0x11E;

fn status(code: u32) -> String {
    let what = match code {
        0x01 => "as many scopes open as it can have",
        0x02 => "not enough memory",
        NOT_FOUND => "no such scope found",
        0x04 => "its firmware could not be loaded",
        0x05 => "a call was interrupted by another",
        0x07 => "it does not answer",
        0x0C => "it is not open any more",
        0x0D => "a setting it does not take",
        INVALID_TIMEBASE => "a sampling rate it does not take with these lines",
        0x0F => "a voltage range it does not have",
        0x10 => "a channel it does not have",
        0x50 => "a middle of the range it does not take (offset)",
        0x10D | 0x10E => "it has no such bandwidth limit",
        0x14 => "its stream failed",
        0x1C => "its stream's buffer is full",
        TOO_MANY_SAMPLES => "more samples than its memory holds",
        0x1E => "more parts than its memory is divided into",
        0x25 => "it holds no samples",
        BUSY => "it is busy with a call",
        INVALID_INTERVAL => "a sampling rate it does not stream at with these lines",
        NO_POWER_SUPPLY => "its power supply is not connected",
        0x11C => "the USB port gives it too little power",
        0x120 => "bits a value it does not have",
        0x121 | 0x18C => "more inputs than it takes at so many bits a value (a 5000: 2 at 15, 1 at 16)",
        0x122 => "an input it has only with its power supply connected (C and D of one with four)",
        0x129 => "more inputs on than it takes at once",
        _ => "see its number in PicoStatus.h",
    };
    format!("status 0x{code:X}: {what}")
}

/// A series' functions.
pub(super) struct Api {
    pub(super) series: &'static Series,
    pub(super) of: Of,
}

/// A function of the library called with what it takes, named with the types it has: the status it answers.
macro_rules! call {
    ($api:expr, $name:literal, $($arg:expr => $ty:ty),+ $(,)?) => {{
        let at = $api.function($name)?;
        // SAFETY: the function's own signature, as the programmer's guide has it; the pointers are to what lives
        // through the call (SetDataBuffer's to buffers the device keeps as long as it is open)
        unsafe {
            let f: unsafe extern "system" fn($($ty),+) -> u32 = std::mem::transmute(at);
            let args = Args::default();
            args.called(OF, &format!("{}{}", $api.series.prefix, $name), f($(args.put::<$ty, _>($arg)),+))
        }
    }};
}

/// A function of the first library's.
macro_rules! first {
    ($api:expr, $name:literal, $($arg:expr => $ty:ty),* $(,)?) => {{
        let at = $api.function($name)?;
        // SAFETY: as `call!`'s
        unsafe {
            let f: unsafe extern "system" fn($($ty),*) -> i16 = std::mem::transmute(at);
            let args = Args::default();
            args.called(OF, &format!("{}{}", $api.series.prefix, $name), f($(args.put::<$ty, _>($arg)),*))
        }
    }};
}

/// A digital line's part in the trigger, and an input's: as the library reads them, packed.
#[repr(C, packed)]
struct Pair(i32, i32);

const CLEAR_AND_ADD: i32 = 3;
const DIGITAL_PORT: i32 = 0x80;
/// The later form's: samples as they are, of 16 bits, at 1 to 1.
const RAW: u32 = 0x8000_0000;
const INT16: i32 = 1;
/// A range given in nanovolts, at the input itself.
const X1_NV: i32 = 1;
/// The volts a 6000E's digital threshold goes to.
const PORT_VOLTS: f64 = 8.0;
const HYSTERESIS_100MV: i32 = 2;
/// The parts of a trigger's conditions, in the 2000's and 3000's form: A, B, C, D, external, aux, pulse width, digital.
const CONDITIONS: usize = 8;

/// The time units of a sampling interval.
const PS: i32 = 1;
const NS: i32 = 2;

/// What the libraries call as samples have come: the first form's, and the others'.
type Overviewed = unsafe extern "system" fn(*const *const i16, i16, u32, i16, i16, u32);
type Streamed = unsafe extern "system" fn(i16, i32, u32, i16, u32, i16, i16, *mut c_void);
given!(Overviewed);
given!(Streamed);

/// Stretches of a stream's samples in the room given for them, as the library tells of them (`streaming`).
type Told = Mutex<Vec<(u32, i32, i16)>>;

/// What a scope says of itself, kept for a report: its serial number (4) as one.
fn told(which: u32, b: &[u8]) -> String {
    let said = text(b);
    if which == 4 {
        wireskein_capture::talk::secret(&said);
    }
    wrote(OF, &said);
    said
}

/// The library's call as samples have come (`GetStreamingLatestValues`): where they are, kept for `Unit::latest`.
#[allow(clippy::too_many_arguments)]
unsafe extern "system" fn streaming(
    _h: i16,
    n: i32,
    start: u32,
    over: i16,
    _at: u32,
    _triggered: i16,
    _stopped: i16,
    to: *mut c_void,
) {
    // SAFETY: `Unit::told`, which lives as long as the scope is open
    let told = unsafe { &*(to as *const Told) };
    told.lock().unwrap_or_else(|e| e.into_inner()).push((start, n, over));
}

/// What a value of the first form is where samples were lost.
pub(super) const LOST: i16 = i16::MIN;
/// The first form's inputs that stream, their samples since `Unit::latest` was last asked, and which went past their
/// range: its call has nowhere to say whose they are, so one scope of that form streams at a time.
struct Overview {
    on: [bool; 4],
    came: [Vec<i16>; 4],
    over: i16,
}
static OVERVIEW: Mutex<Overview> = Mutex::new(Overview {
    on: [false; 4],
    came: [const { vec![] }; 4],
    over: 0,
});
static STREAMS: AtomicBool = AtomicBool::new(false);

/// The first form's one stream: another may start once this is dropped.
struct Alone;
impl Alone {
    fn new() -> Result<Alone> {
        if STREAMS.swap(true, Ordering::AcqRel) {
            return Err(Error::Value(
                "picoscope: one scope of the first libraries streams at a time".into(),
            ));
        }
        Ok(Alone)
    }
}
impl Drop for Alone {
    fn drop(&mut self) {
        STREAMS.store(false, Ordering::Release);
    }
}

unsafe extern "system" fn overview(of: *const *const i16, over: i16, _at: u32, _triggered: i16, _stopped: i16, n: u32) {
    let mut o = OVERVIEW.lock().unwrap_or_else(|e| e.into_inner());
    o.over |= over;
    for ch in 0..4 {
        if !o.on[ch] {
            continue;
        }
        // SAFETY: a pointer to the most and one to the least of each input (the same, at 1 to 1), of `n` values
        // through this call; none of an input that is off
        unsafe {
            let from = *of.add(2 * ch);
            if !from.is_null() {
                o.came[ch].extend_from_slice(std::slice::from_raw_parts(from, n as usize));
            }
        }
    }
}

/// What the later form tells of an input's samples, and of the trigger.
#[repr(C, packed)]
#[derive(Clone, Copy)]
struct Latest {
    source: i32,
    mode: u32,
    kind: i32,
    n: i32,
    room: u64,
    start: i32,
    over: i16,
}
#[repr(C, packed)]
#[derive(Clone, Copy)]
struct LatestTrigger {
    at: u64,
    triggered: i16,
    stopped: i16,
}
impl Shown for LatestTrigger {
    fn shown(self) -> String {
        let (at, triggered, stopped) = (self.at, self.triggered, self.stopped);
        format!("{{at {at}, triggered {triggered}, stopped {stopped}}}")
    }
}

/// What came of a stream since it was last asked (`Unit::latest`).
#[derive(Debug, Default)]
pub(super) struct Came {
    /// the analog inputs that went past their range, a bit each
    pub(super) over: i16,
    /// the library had no room for all of them
    pub(super) overrun: bool,
    /// samples that were lost have a value of their own (`LOST`)
    pub(super) marks: bool,
}

impl Api {
    fn function(&self, name: &str) -> Result<*const c_void> {
        let name = format!("{}{name}", self.series.prefix);
        self.of.at(&name).ok_or_else(|| {
            Error::Runtime(format!(
                "picoscope: the PicoSDK installed here has no {name}: a newer one is needed"
            ))
        })
    }

    /// The serial numbers of those connected and not open in any program.
    pub(super) fn connected(self: &Arc<Api>) -> Result<Vec<String>> {
        if self.series.first() {
            // (they are not told of without opening them)
            return self.each_first()?.iter().map(|u| u.info(4)).collect();
        }
        let (mut count, mut b) = (0i16, vec![0u8; 4096]);
        let mut len = b.len() as i16;
        let got = call!(self, "EnumerateUnits",
            &mut count => *mut i16, b.as_mut_ptr().cast() => *mut c_char, &mut len => *mut i16);
        if got == NOT_FOUND || got == OK && count <= 0 {
            return Ok(vec![]);
        }
        self.done("looking for scopes", got)?;
        let all = text(&b);
        all.split(',').for_each(wireskein_capture::talk::secret);
        wrote(OF, &all);
        let serials = all.split(',').map(|s| s.trim().to_string());
        Ok(serials.filter(|s| !s.is_empty()).collect())
    }

    /// The scope of this serial number, or the first there is (None: none).
    pub(super) fn open(self: &Arc<Api>, serial: &str) -> Result<Option<Unit>> {
        if self.series.first() {
            for unit in self.each_first()? {
                if serial.is_empty() || unit.info(4)? == serial {
                    return Ok(Some(unit));
                }
            }
            return Ok(None);
        }
        let name = std::ffi::CString::new(serial).map_err(|_| Error::Value("picoscope: a serial number".into()))?;
        let name = if serial.is_empty() {
            std::ptr::null()
        } else {
            name.as_ptr()
        };
        let mut h = 0i16;
        let got = if self.series.prefix == "psospa" {
            // (what it says of its power is not asked for)
            call!(self, "OpenUnit", &mut h => *mut i16, name => *const c_char, 0 => i32, null_mut() => *mut c_void)
        } else if !self.series.bits.is_empty() {
            call!(self, "OpenUnit", &mut h => *mut i16, name => *const c_char, 0 => i32)
        } else if self.series.prefix == OLD_4000 {
            // (its OpenUnit takes the first there is)
            call!(self, "OpenUnitEx", &mut h => *mut i16, name => *const c_char)
        } else {
            call!(self, "OpenUnit", &mut h => *mut i16, name => *const c_char)
        };
        if got == NOT_FOUND || got == OK && h == 0 {
            return Ok(None);
        }
        if h <= 0 {
            self.done("opening it", got)?;
            return Err(Error::Connection("picoscope: it could not be opened".into()));
        }
        let unit = self.unit(h);
        // (one on USB power, or not on USB 3: open once that is said to be all right)
        if self.series.power && matches!(got, NO_POWER_SUPPLY | NOT_USB3) {
            let mut got = call!(self, "ChangePowerSource", h => i16, got => u32);
            // (both: the other is told once the one is said to be all right)
            if matches!(got, NO_POWER_SUPPLY | NOT_USB3) {
                got = call!(self, "ChangePowerSource", h => i16, got => u32);
            }
            self.done("starting it on USB power", got)?;
        } else if !(self.series.later && got == NOT_USB3) {
            self.done("opening it", got)?;
        }
        Ok(Some(unit))
    }

    fn unit(self: &Arc<Api>, h: i16) -> Unit {
        Unit {
            api: self.clone(),
            h,
            to: Cell::new([0; 4]),
            told: Box::default(),
            overran: Cell::new(false),
            alone: None,
        }
    }
    /// The first library's, all that are there: opened one after the other.
    fn each_first(self: &Arc<Api>) -> Result<Vec<Unit>> {
        let mut all = vec![];
        while all.len() < 64 {
            let h = first!(self, "_open_unit",);
            if h <= 0 {
                break;
            }
            all.push(self.unit(h));
        }
        Ok(all)
    }

    fn done(&self, what: &str, code: u32) -> Result<()> {
        if code == OK {
            return Ok(());
        }
        Err(Error::Runtime(format!("the PicoScope: {what}: {}", status(code))))
    }
}

fn text(b: &[u8]) -> String {
    let end = b.iter().position(|c| *c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).trim().to_string()
}

/// An open scope, closed when it is dropped.
pub(super) struct Unit {
    pub(super) api: Arc<Api>,
    h: i16,
    /// Where the first form's inputs go (`buffer`), which it is told as they are read
    to: Cell<[usize; 4]>,
    /// What the library tells of a stream (`streaming`)
    told: Box<Told>,
    /// The first form's stream was short of room, when last asked
    overran: Cell<bool>,
    /// The first form's stream runs: the one there is
    alone: Option<Alone>,
}

impl Drop for Unit {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

/// How an analog input is turned on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Input {
    /// 0: AC, 1: DC, 50: DC into 50 ohms
    pub(super) coupling: i32,
    /// its range by number and by its volts
    pub(super) range: i32,
    pub(super) volts: f64,
    /// the volts added to it before it is sampled
    pub(super) add: f64,
    /// limited to 20 MHz (None: it has no such limit)
    pub(super) limited: Option<bool>,
}

/// What `RunBlock` waits for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Trigger {
    None,
    /// an analog input (or `EXTERNAL_INPUT`), the level in its own counts, and the direction
    Analog(i32, i16, i32),
    /// a digital line and its direction
    Digital(i32, i32),
}

/// The time between samples of a setting, and how many the memory holds at it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Timebase {
    pub(super) n: u32,
    pub(super) ns: f64,
    pub(super) most: u64,
}

impl Unit {
    fn first(&self) -> bool {
        self.api.series.first()
    }
    /// The first library's answer: 0 is no.
    fn well(&self, what: &str, got: i16) -> Result<()> {
        if got != 0 {
            return Ok(());
        }
        let code = self.info(6).unwrap_or_default();
        Err(Error::Runtime(format!(
            "the PicoScope: {what}: it says no (its error code: {code})"
        )))
    }
    fn close(&self) -> Result<()> {
        if self.first() {
            return self.well("closing it", first!(self.api, "_close_unit", self.h => i16));
        }
        let got = call!(self.api, "CloseUnit", self.h => i16);
        self.api.done("closing it", got)
    }
    /// What it says of itself: its variant (`3206DMSO`: 3), its serial number (4), the library's version (0).
    pub(super) fn info(&self, which: u32) -> Result<String> {
        let (mut b, mut need) = (vec![0u8; 256], 0i16);
        if self.first() {
            first!(self.api, "_get_unit_info", self.h => i16, b.as_mut_ptr().cast() => *mut c_char,
                b.len() as i16 => i16, which as i16 => i16);
            return Ok(told(which, &b));
        }
        let got = call!(self.api, "GetUnitInfo", self.h => i16, b.as_mut_ptr().cast() => *mut c_char,
            b.len() as i16 => i16, &mut need => *mut i16, which => u32);
        self.api.done("asking what it is", got)?;
        Ok(told(which, &b))
    }
    /// The bits a value has, by their number (`Series::bits`).
    pub(super) fn resolution(&self, which: i32) -> Result<()> {
        let got = call!(self.api, "SetDeviceResolution", self.h => i16, which => i32);
        self.api.done("setting its resolution", got)
    }
    /// The least and the most volts that can be added to an input so turned on (None: it does not say).
    pub(super) fn adds(&self, i: &Input) -> Result<Option<(f64, f64)>> {
        if self.api.series.prefix == "psospa" {
            return Ok(None);
        }
        let what = "asking the middles a range can have";
        if self.api.series.later {
            let (mut most, mut least) = (0f64, 0f64);
            let got = call!(self.api, "GetAnalogueOffsetLimits", self.h => i16, i.range => i32, i.coupling => i32,
                &mut most => *mut f64, &mut least => *mut f64);
            self.api.done(what, got)?;
            return Ok(Some((least, most)));
        }
        let coupling = if self.api.series.prefix == OLD_6000 {
            i.coupling.min(2)
        } else {
            i.coupling
        };
        let (mut most, mut least) = (0f32, 0f32);
        let got = call!(self.api, "GetAnalogueOffset", self.h => i16, i.range => i32, coupling => i32,
            &mut most => *mut f32, &mut least => *mut f32);
        self.api.done(what, got)?;
        Ok(Some((least as f64, most as f64)))
    }
    /// An analog input on or off.
    pub(super) fn channel(&self, ch: i32, on: Option<Input>) -> Result<()> {
        let what = || {
            format!(
                "turning {} {}",
                (b'A' + ch as u8) as char,
                if on.is_some() { "on" } else { "off" }
            )
        };
        let off = Input {
            coupling: 1,
            range: 8,
            volts: 5.0,
            add: 0.0,
            limited: None,
        };
        let Input {
            coupling,
            range,
            volts,
            add,
            limited,
        } = on.unwrap_or(off);
        if self.first() {
            let got = first!(self.api, "_set_channel", self.h => i16, ch as i16 => i16, on.is_some() as i16 => i16,
                coupling as i16 => i16, range as i16 => i16);
            return self.well(&what(), got);
        }
        if self.api.series.later {
            // (0: its whole bandwidth)
            let band = if limited == Some(true) { 20_000_000 } else { 0 };
            let got = if on.is_none() {
                call!(self.api, "SetChannelOff", self.h => i16, ch => i32)
            } else if self.api.series.prefix == "psospa" {
                let nv = (volts * 1e9).round() as i64;
                call!(self.api, "SetChannelOn", self.h => i16, ch => i32, coupling => i32, -nv => i64, nv => i64,
                    X1_NV => i32, add => f64, band => i32)
            } else {
                call!(self.api, "SetChannelOn", self.h => i16, ch => i32, coupling => i32, range => i32,
                    add => f64, band => i32)
            };
            return self.api.done(&what(), got);
        }
        let on16 = on.is_some() as i16;
        let got = match self.api.series.prefix {
            OLD_4000 => call!(self.api, "SetChannel", self.h => i16, ch => i32, on16 => i16, coupling as i16 => i16,
                range => i32),
            // (its number of 50 ohms: 2; its whole bandwidth)
            OLD_6000 => call!(self.api, "SetChannel", self.h => i16, ch => i32, on16 => i16, coupling.min(2) => i32,
                range => i32, add as f32 => f32, 0 => i32),
            _ => call!(self.api, "SetChannel", self.h => i16, ch => i32, on16 => i16, coupling => i32, range => i32,
                add as f32 => f32),
        };
        if on.is_none() {
            // (C and D of one on USB power alone cannot even be turned off)
            return Ok(());
        }
        self.api.done(&what(), got)?;
        let Some(limited) = limited else { return Ok(()) };
        let got = call!(self.api, "SetBandwidthFilter", self.h => i16, ch => i32, limited as i32 => i32);
        if limited {
            self.api.done("limiting its bandwidth", got)?;
        }
        Ok(())
    }
    /// Eight digital lines on (the volts between 0 and 1) or off.
    pub(super) fn port(&self, port: i32, on: Option<f64>) -> Result<()> {
        let (at, count) = (DIGITAL_PORT + port, |most: f64| {
            (on.unwrap_or(0.0) / most * 32767.0).round().clamp(-32767.0, 32767.0) as i16
        });
        let got = match on {
            _ if !self.api.series.later => call!(self.api, "SetDigitalPort", self.h => i16, at => i32,
                on.is_some() as i16 => i16, count(5.0) => i16),
            None => call!(self.api, "SetDigitalPortOff", self.h => i16, at => i32),
            // (a 3000E takes the volts, one for the eight; a 6000E each line's own, in counts)
            Some(volts) if self.api.series.prefix == "psospa" => {
                call!(self.api, "SetDigitalPortOn", self.h => i16, at => i32, volts => f64)
            }
            Some(_) => {
                let each = [count(PORT_VOLTS); 8];
                call!(self.api, "SetDigitalPortOn", self.h => i16, at => i32, each.as_ptr() => *const i16, 8 => i16,
                    HYSTERESIS_100MV => i32)
            }
        };
        let lines = format!("D{}-D{}", port * 8, port * 8 + 7);
        self.api.done(
            &format!("turning {lines} {}", if on.is_some() { "on" } else { "off" }),
            got,
        )
    }
    /// The count its range's volts are, with values of these bits (their number).
    pub(super) fn full(&self, bits: i32) -> Result<i16> {
        if self.first() {
            return Ok(i16::MAX);
        }
        // (constants of theirs: no function tells them)
        match self.api.series.prefix {
            OLD_4000 if self.info(3)?.starts_with("4262") => return Ok(32767),
            OLD_4000 => return Ok(32764),
            OLD_6000 => return Ok(32512),
            _ => {}
        }
        let (mut least, mut v) = (0i16, 0i16);
        let got = if self.api.series.later {
            call!(self.api, "GetAdcLimits", self.h => i16, bits => i32, &mut least => *mut i16, &mut v => *mut i16)
        } else {
            call!(self.api, "MaximumValue", self.h => i16, &mut v => *mut i16)
        };
        self.api.done("asking its full scale", got)?;
        if v <= 0 {
            return Err(Error::Protocol(format!("the PicoScope says its full scale is {v}")));
        }
        Ok(v)
    }
    /// A setting of its clock (None: not one it takes with the inputs that are on).
    pub(super) fn timebase(&self, n: u32, samples: u64) -> Result<Option<Timebase>> {
        if self.first() {
            let Ok(n16) = i16::try_from(n) else { return Ok(None) };
            let (mut ns, mut units, mut most) = (0i32, 0i16, 0i32);
            // (as many as asked for, or what it holds: a count past that is no)
            for samples in [samples.min(i32::MAX as u64) as i32, 1] {
                let got = first!(self.api, "_get_timebase", self.h => i16, n16 => i16, samples => i32,
                    &mut ns => *mut i32, &mut units => *mut i16, 1 => i16, &mut most => *mut i32);
                if got != 0 && ns > 0 {
                    return Ok(Some(Timebase {
                        n,
                        ns: ns as f64,
                        most: most.max(0) as u64,
                    }));
                }
            }
            return Ok(None);
        }
        let ask = |samples: u64| -> Result<(u32, f64, u64)> {
            if self.api.series.later {
                let (mut ns, mut most) = (0f64, 0u64);
                let got = call!(self.api, "GetTimebase", self.h => i16, n => u32, samples => u64,
                    &mut ns => *mut f64, &mut most => *mut u64, 0 => u64);
                return Ok((got, ns, most));
            }
            if self.api.series.prefix == OLD_6000 {
                let (mut ns, mut most) = (0f32, 0u32);
                let got = call!(self.api, "GetTimebase2", self.h => i16, n => u32,
                    samples.min(u32::MAX as u64) as u32 => u32, &mut ns => *mut f32, 0 => i16,
                    &mut most => *mut u32, 0 => u32);
                return Ok((got, ns as f64, most as u64));
            }
            let samples = samples.min(i32::MAX as u64) as i32;
            let (mut ns, mut most) = (0f32, 0i32);
            let got = if self.api.series.prefix == OLD_4000 {
                call!(self.api, "GetTimebase2", self.h => i16, n => u32, samples => i32, &mut ns => *mut f32,
                    0 => i16, &mut most => *mut i32, 0 => u16)
            } else if self.api.series.oversample {
                call!(self.api, "GetTimebase2", self.h => i16, n => u32, samples => i32, &mut ns => *mut f32,
                    0 => i16, &mut most => *mut i32, 0 => u32)
            } else {
                call!(self.api, "GetTimebase2", self.h => i16, n => u32, samples => i32, &mut ns => *mut f32,
                    &mut most => *mut i32, 0 => u32)
            };
            Ok((got, ns as f64, most.max(0) as u64))
        };
        let mut got = ask(samples)?;
        if got.0 == TOO_MANY_SAMPLES {
            // (what it does hold)
            got = ask(1)?;
        }
        if got.0 == INVALID_TIMEBASE {
            return Ok(None);
        }
        self.api.done("asking for a sampling rate", got.0)?;
        if !(got.1.is_finite() && got.1 > 0.0) {
            return Err(Error::Protocol(format!(
                "the PicoScope gives {} ns between its samples",
                got.1
            )));
        }
        Ok(Some(Timebase {
            n,
            ns: got.1,
            most: got.2,
        }))
    }
    /// The later form's: a port is among the trigger's conditions, and has its lines' directions.
    fn later_trigger(&self, t: Trigger, simple: (i16, i32, i16, i32), digital: bool) -> Result<()> {
        if digital {
            for port in 0..2 {
                // (no line of it but where one is; a port without its pod does not know the call)
                call!(self.api, "SetTriggerDigitalPortProperties", self.h => i16, DIGITAL_PORT + port => i32,
                    std::ptr::null() => *const Pair, 0 => i16);
            }
        }
        let (on, source, level, how) = simple;
        // (0 us: it waits for its trigger without an end)
        let got = call!(self.api, "SetSimpleTrigger", self.h => i16, on => i16, source => i32, level => i16,
            how => i32, 0 => u64, 0 => u32);
        self.api.done("setting its trigger", got)?;
        let Trigger::Digital(line, how) = t else { return Ok(()) };
        let port = DIGITAL_PORT + line / 8;
        let got = call!(self.api, "SetTriggerChannelConditions", self.h => i16, &Pair(port, 1) => *const Pair,
            1 => i16, CLEAR_AND_ADD => i32);
        self.api.done("a trigger on a digital line", got)?;
        let got = call!(self.api, "SetTriggerDigitalPortProperties", self.h => i16, port => i32,
            &Pair(line % 8, how) => *const Pair, 1 => i16);
        self.api.done("a trigger on a digital line", got)
    }
    /// `at`: the samples before the trigger, and all of them.
    pub(super) fn trigger(&self, t: Trigger, digital: bool, at: (u64, u64)) -> Result<()> {
        let (on, source, level, how) = match t {
            Trigger::Analog(source, level, how) => (1, source, level, how),
            _ => (0, 0, 0, 0),
        };
        if self.first() {
            // (its two directions; 5: no input)
            let (source, how) = if on == 1 {
                (source as i16, (how == 3) as i16)
            } else {
                (5, 0)
            };
            // where the block starts from the trigger, in percent of it (a hair before a sample, that none be missed
            // by its rounding)
            let before = if at.0 == 0 { 0.0 } else { at.0 as f64 + 0.01 };
            let delay = (-100.0 * before / at.1.max(1) as f64) as f32;
            let got = first!(self.api, "_set_trigger2", self.h => i16, source => i16, level => i16, how => i16,
                delay => f32, 0 => i16);
            return self.well("setting its trigger", got);
        }
        if self.api.series.later {
            return self.later_trigger(t, (on, source, level, how), digital);
        }
        // (0 ms: it waits for its trigger without an end)
        let got = call!(self.api, "SetSimpleTrigger", self.h => i16, on => i16, source => i32, level => i16,
            how => i32, 0 => u32, 0 => i16);
        self.api.done("setting its trigger", got)?;
        // the digital lines' part, on one that has them: none of them but where it is one
        let line = match t {
            Trigger::Digital(line, how) => Some(Pair(line, how)),
            _ if !digital => return Ok(()),
            _ => None,
        };
        let (at, n) = line.as_ref().map_or((std::ptr::null(), 0), |l| (l as *const Pair, 1));
        let got = call!(self.api, "SetTriggerDigitalPortProperties", self.h => i16, at => *const Pair, n => i16);
        if line.is_none() {
            // (an MSO whose digital lines are no trigger says that it does not know the call)
            return Ok(());
        }
        self.api.done("a trigger on a digital line", got)?;
        let got = if !self.api.series.bits.is_empty() {
            // (a port is the source: line 8 is the first of the second)
            let Trigger::Digital(line, _) = t else { unreachable!() };
            let of = Pair(DIGITAL_PORT + line / 8, 1);
            call!(self.api, "SetTriggerChannelConditionsV2", self.h => i16, &of => *const Pair, 1 => i16,
                CLEAR_AND_ADD => i32)
        } else {
            let mut of = [0i32; CONDITIONS];
            of[CONDITIONS - 1] = 1;
            if self.api.series.prefix == "ps3000a" {
                call!(self.api, "SetTriggerChannelConditionsV2", self.h => i16, of.as_ptr() => *const i32, 1 => i16)
            } else {
                call!(self.api, "SetTriggerChannelConditions", self.h => i16, of.as_ptr() => *const i32, 1 => i16)
            }
        };
        self.api.done("a trigger on a digital line", got)
    }
    pub(super) fn run(&self, before: u64, after: u64, timebase: u32) -> Result<()> {
        if self.first() {
            let mut ms = 0i32;
            let got = first!(self.api, "_run_block", self.h => i16, (before + after) as i32 => i32,
                timebase as i16 => i16, 1 => i16, &mut ms => *mut i32);
            return self.well("starting it", got);
        }
        if self.api.series.later {
            let mut ms = 0f64;
            let got = call!(self.api, "RunBlock", self.h => i16, before => u64, after => u64, timebase => u32,
                &mut ms => *mut f64, 0 => u64, null_mut() => *mut c_void, null_mut() => *mut c_void);
            return self.api.done("starting it", got);
        }
        let mut ms = 0i32;
        if self.api.series.prefix == OLD_6000 {
            let got = call!(self.api, "RunBlock", self.h => i16, before as u32 => u32, after as u32 => u32,
                timebase => u32, 0 => i16, &mut ms => *mut i32, 0 => u32, null_mut() => *mut c_void,
                null_mut() => *mut c_void);
            return self.api.done("starting it", got);
        }
        let (before, after) = (before as i32, after as i32);
        let got = if self.api.series.prefix == OLD_4000 {
            call!(self.api, "RunBlock", self.h => i16, before => i32, after => i32, timebase => u32, 0 => i16,
                &mut ms => *mut i32, 0 => u16, null_mut() => *mut c_void, null_mut() => *mut c_void)
        } else if self.api.series.oversample {
            call!(self.api, "RunBlock", self.h => i16, before => i32, after => i32, timebase => u32, 0 => i16,
                &mut ms => *mut i32, 0 => u32, null_mut() => *mut c_void, null_mut() => *mut c_void)
        } else {
            call!(self.api, "RunBlock", self.h => i16, before => i32, after => i32, timebase => u32,
                &mut ms => *mut i32, 0 => u32, null_mut() => *mut c_void, null_mut() => *mut c_void)
        };
        self.api.done("starting it", got)
    }
    /// Its samples sent from now on, `ns` apart or as near as it can; `len`: how many of each input there is room for.
    /// How far apart they are.
    pub(super) fn stream(&mut self, ns: f64, len: usize, sources: &[i32]) -> Result<f64> {
        if self.first() {
            // (its own stream before this one is over)
            self.alone = None;
            self.alone = Some(Alone::new()?);
            self.overran.set(false);
            {
                let mut o = OVERVIEW.lock().unwrap_or_else(|e| e.into_inner());
                *o = Overview {
                    on: std::array::from_fn(|ch| sources.contains(&(ch as i32))),
                    came: Default::default(),
                    over: 0,
                };
            }
            // (it does not say what it makes of an interval: a whole number of nanoseconds, as asked)
            let (ns, len) = (ns.round().max(1.0) as u32, len.min(1_000_000) as u32);
            let got = first!(self.api, "_run_streaming_ns", self.h => i16, ns => u32, NS => i32, len => u32,
                0 => i16, 1 => u32, len => u32);
            self.well("starting its stream", got)?;
            return Ok(ns as f64);
        }
        self.told.lock().unwrap_or_else(|e| e.into_inner()).clear();
        let (what, len) = ("starting its stream", len as u32);
        if self.api.series.later {
            let mut ns = ns;
            let got = call!(self.api, "RunStreaming", self.h => i16, &mut ns => *mut f64, NS => i32, 0 => u64,
                len as u64 => u64, 0 => i16, 1 => u64, RAW => u32);
            self.api.done(what, got)?;
            return Ok(ns);
        }
        // (in picoseconds, where they are few enough to count: not every interval is of whole nanoseconds)
        let (unit, by) = if ns * 1000.0 < u32::MAX as f64 {
            (PS, 1000.0)
        } else {
            (NS, 1.0)
        };
        let mut every = (ns * by).round() as u32;
        let got = if self.api.series.prefix == OLD_4000 {
            call!(self.api, "RunStreaming", self.h => i16, &mut every => *mut u32, unit => i32, 0 => u32, len => u32,
                0 => i16, 1 => u32, len => u32)
        } else {
            call!(self.api, "RunStreaming", self.h => i16, &mut every => *mut u32, unit => i32, 0 => u32, len => u32,
                0 => i16, 1 => u32, 0 => i32, len => u32)
        };
        self.api.done(what, got)?;
        Ok(every as f64 / by)
    }
    /// What came of the stream since it was last asked, each source's put behind what is in its place of `to`: one may
    /// be ahead of another.
    pub(super) fn latest(
        &self,
        sources: &[i32],
        rooms: &mut HashMap<i32, Vec<i16>>,
        to: &mut [Vec<i16>],
    ) -> Result<Came> {
        if self.first() {
            // (it answers 0 where nothing came)
            first!(self.api, "_get_streaming_last_values", self.h => i16,
                overview as Overviewed => Overviewed);
            let mut short = 0i16;
            first!(self.api, "_overview_buffer_status", self.h => i16, &mut short => *mut i16);
            let mut o = OVERVIEW.lock().unwrap_or_else(|e| e.into_inner());
            for (source, to) in sources.iter().zip(to) {
                to.append(&mut o.came[*source as usize & 3]);
            }
            return Ok(Came {
                over: std::mem::take(&mut o.over),
                overrun: short != 0 && !self.overran.replace(short != 0),
                marks: true,
            });
        }
        let mut came = Came::default();
        let outside = || Error::Protocol("the PicoScope tells of samples outside of the room it was given".into());
        let part = |rooms: &HashMap<i32, Vec<i16>>, source: &i32, start: i64, n: i64, to: &mut Vec<i16>| {
            let at = usize::try_from(start).ok().zip(usize::try_from(n).ok());
            let part = at.and_then(|(a, n)| rooms.get(source)?.get(a..a.checked_add(n)?));
            to.extend_from_slice(part.ok_or_else(outside)?);
            Ok::<(), Error>(())
        };
        if !self.api.series.later {
            let got = call!(self.api, "GetStreamingLatestValues", self.h => i16,
                streaming as Streamed => Streamed,
                (&raw const *self.told).cast_mut().cast() => *mut c_void);
            if got != BUSY {
                self.api.done("reading its stream", got)?;
            }
            let told = std::mem::take(&mut *self.told.lock().unwrap_or_else(|e| e.into_inner()));
            for (start, n, over) in told {
                came.over |= over;
                for (source, to) in sources.iter().zip(&mut *to) {
                    part(rooms, source, start as i64, n as i64, to)?;
                }
            }
            return Ok(came);
        }
        let mut each: Vec<Latest> = (sources.iter())
            .map(|source| Latest {
                source: *source,
                mode: RAW,
                kind: INT16,
                n: 0,
                room: 0,
                start: 0,
                over: 0,
            })
            .collect();
        let mut trigger = LatestTrigger {
            at: 0,
            triggered: 0,
            stopped: 0,
        };
        let got = call!(self.api, "GetStreamingLatestValues", self.h => i16, each.as_mut_ptr() => *mut Latest,
            each.len() as u64 => u64, &mut trigger => *mut LatestTrigger);
        if !matches!(got, BUSY | WAITING_FOR_ROOM) {
            self.api.done("reading its stream", got)?;
        }
        for (one, to) in each.iter().zip(to) {
            let Latest {
                source, n, start, over, ..
            } = *one;
            if over != 0 && (0..16).contains(&source) {
                came.over |= 1 << source;
            }
            part(rooms, &source, start as i64, n as i64, to)?;
        }
        if got == WAITING_FOR_ROOM {
            // (what was in it is taken: the same again)
            for source in sources {
                if let Some(room) = rooms.get_mut(source) {
                    // SAFETY: as `Scope::rooms` gave it
                    unsafe { self.buffer(*source, room, false, 0) }?;
                }
            }
        }
        Ok(came)
    }
    pub(super) fn ready(&self) -> Result<bool> {
        if self.first() {
            let got = first!(self.api, "_ready", self.h => i16);
            if got < 0 {
                return Err(Error::Connection("the PicoScope: it is not there any more".into()));
            }
            return Ok(got > 0);
        }
        let mut r = 0i16;
        let got = call!(self.api, "IsReady", self.h => i16, &mut r => *mut i16);
        self.api.done("waiting for it", got)?;
        Ok(r != 0)
    }
    pub(super) fn stop(&mut self) -> Result<()> {
        if self.first() {
            let got = self.well("stopping it", first!(self.api, "_stop", self.h => i16));
            self.alone = None;
            return got;
        }
        let got = call!(self.api, "Stop", self.h => i16);
        self.api.done("stopping it", got)
    }
    /// Where an input's samples are to go (`source`: 0 on: A on, 0x80 on: the digital lines by eights; `first`: the
    /// first of a capture's, which on the later form takes back all there was before), those of a part of its memory
    /// (`parts`).
    ///
    /// # Safety
    /// `to` stays where it is, of its length, until it is taken back (an empty one given) or the scope is closed.
    pub(super) unsafe fn buffer(&self, source: i32, to: &mut [i16], first: bool, part: u64) -> Result<()> {
        let at = if to.is_empty() { null_mut() } else { to.as_mut_ptr() };
        if self.first() {
            let mut all = self.to.get();
            all[source as usize & 3] = at as usize;
            self.to.set(all);
            return Ok(());
        }
        if self.api.series.later {
            if to.is_empty() {
                return Ok(());
            }
            let action = if first { CLEAR_AND_ADD } else { 2 };
            let got = if self.api.series.prefix == "psospa" {
                call!(self.api, "SetDataBuffer", self.h => i16, source => i32, at.cast() => *mut c_void,
                    to.len() as i64 => i64, INT16 => i32, part => u64, RAW => u32, action => i32)
            } else {
                call!(self.api, "SetDataBuffer", self.h => i16, source => i32, at.cast() => *mut c_void,
                    to.len() as i32 => i32, INT16 => i32, part => u64, RAW => u32, action => i32)
            };
            return self.api.done("giving it room for its samples", got);
        }
        // (as they are; the older two have one place for every part's)
        let got = match self.api.series.prefix {
            OLD_4000 => call!(self.api, "SetDataBuffer", self.h => i16, source => i32, at => *mut i16,
                to.len() as i32 => i32),
            OLD_6000 => call!(self.api, "SetDataBuffer", self.h => i16, source => i32, at => *mut i16,
                to.len() as u32 => u32, 0 => i32),
            _ => call!(self.api, "SetDataBuffer", self.h => i16, source => i32, at => *mut i16,
                to.len() as i32 => i32, part as u32 => u32, 0 => i32),
        };
        self.api.done("giving it room for its samples", got)
    }
    /// Samples of a part from `from` on into the buffers: how many, and which analog inputs went past their range (a
    /// bit each).
    pub(super) fn values(&self, part: u64, from: u64, n: usize) -> Result<(usize, i16)> {
        if self.first() {
            // (its memory is read whole, at once)
            if from > 0 {
                return Ok((0, 0));
            }
            let ([a, b, c, d], mut over) = (self.to.get().map(|p| p as *mut i16), 0i16);
            // (the one that answers with 32 bits)
            let got = call!(self.api, "_get_values", self.h => i16, a => *mut i16, b => *mut i16, c => *mut i16,
                d => *mut i16, &mut over => *mut i16, n as i32 => i32) as i32;
            self.well("reading it", (got > 0) as i16)?;
            return Ok((got as usize, over));
        }
        if self.api.series.later {
            let (mut n, mut over) = (n as u64, 0i16);
            let got = call!(self.api, "GetValues", self.h => i16, from => u64, &mut n => *mut u64, 1 => u64,
                RAW => u32, part => u64, &mut over => *mut i16);
            self.api.done("reading it", got)?;
            return Ok((n as usize, over));
        }
        let (mut n, mut over) = (n as u32, 0i16);
        let got = if self.api.series.prefix == OLD_4000 {
            call!(self.api, "GetValues", self.h => i16, from as u32 => u32, &mut n => *mut u32, 1 => u32,
                0 => i16, part as u16 => u16, &mut over => *mut i16)
        } else {
            call!(self.api, "GetValues", self.h => i16, from as u32 => u32, &mut n => *mut u32, 1 => u32,
                0 => i32, part as u32 => u32, &mut over => *mut i16)
        };
        self.api.done("reading it", got)?;
        Ok((n as usize, over))
    }
    /// Whether it reads several parts with one call (`values_of`): the A API's libraries do.
    pub(super) fn reads_many(&self) -> bool {
        let of = self.api.series;
        let known = ["ps2000a", "ps3000a", "ps4000a", "ps5000a"].contains(&of.prefix) || of.later;
        known && self.api.function("GetValuesBulk").is_ok()
    }
    /// The first `n` samples of `many` parts from `part` on, into the buffers each was given: how many of each, and
    /// which analog inputs went past their range in each.
    pub(super) fn values_of(&self, part: u64, many: u64, n: usize) -> Result<(usize, Vec<i16>)> {
        let mut over = vec![0i16; many as usize];
        let end = part + many - 1;
        let (got, n) = if self.api.series.later {
            let mut n = n as u64;
            let got = call!(self.api, "GetValuesBulk", self.h => i16, 0 => u64, &mut n => *mut u64, part => u64,
                end => u64, 1 => u64, RAW => u32, over.as_mut_ptr() => *mut i16);
            (got, n as usize)
        } else {
            let mut n = n as u32;
            let got = call!(self.api, "GetValuesBulk", self.h => i16, &mut n => *mut u32, part as u32 => u32,
                end as u32 => u32, 1 => u32, 0 => i32, over.as_mut_ptr() => *mut i16);
            (got, n as usize)
        };
        self.api.done("reading its acquisitions", got)?;
        Ok((n, over))
    }
    /// Its memory in so many parts, each filled at a trigger of its own once it runs (1: whole, as it is opened).
    pub(super) fn parts(&self, n: u64) -> Result<()> {
        if self.first() {
            return Ok(());
        }
        // (the old 4000 counts them in 16 bits)
        let old = self.api.series.prefix == OLD_4000;
        let n32 = u32::try_from(n)
            .ok()
            .filter(|n| !old || *n <= u16::MAX as u32)
            .ok_or_else(|| Error::Value(format!("{n} acquisitions: more than the PicoScope takes in a row")))?;
        let (mut most, mut most32) = (0u64, 0u32);
        let got = if self.api.series.later {
            call!(self.api, "MemorySegments", self.h => i16, n => u64, &mut most => *mut u64)
        } else if old {
            call!(self.api, "MemorySegments", self.h => i16, n32 as u16 => u16, &mut most32 => *mut u32)
        } else {
            call!(self.api, "MemorySegments", self.h => i16, n32 => u32, &mut most32 => *mut u32)
        };
        self.api.done("dividing its memory", got)?;
        let got = if self.api.series.later {
            call!(self.api, "SetNoOfCaptures", self.h => i16, n => u64)
        } else if old {
            call!(self.api, "SetNoOfCaptures", self.h => i16, n32 as u16 => u16)
        } else {
            call!(self.api, "SetNoOfCaptures", self.h => i16, n32 => u32)
        };
        self.api.done("how many acquisitions it takes", got)
    }
    /// How many of its parts are taken.
    pub(super) fn filled(&self) -> Result<u64> {
        let (mut n, mut n32) = (0u64, 0u32);
        let got = if self.api.series.later {
            call!(self.api, "GetNoOfCaptures", self.h => i16, &mut n => *mut u64)
        } else {
            // (the old 4000 fills 16 bits of them)
            call!(self.api, "GetNoOfCaptures", self.h => i16, &mut n32 => *mut u32)
        };
        self.api.done("how many it took", got)?;
        Ok(n + n32 as u64)
    }
    /// Where the trigger of each of its first `n` parts was, in samples from the first's. `None`: it does not tell
    /// (of the 3000 only the 3207 does; the 2000, 4000 and first 6000 none).
    pub(super) fn trigger_times(&self, n: u64) -> Option<Vec<u64>> {
        let (later, name) = match self.api.series.prefix {
            "ps3000a" | "ps5000a" => (false, "GetTriggerInfoBulk"),
            _ if self.api.series.later => (true, "GetTriggerInfo"),
            _ => return None,
        };
        // the structures as they are declared, without room between their fields: how long one is, and where its
        // status (32 bits), its part's number and its count of samples are
        let (size, number, count, bits) = if later { (48, 4, 40, 56) } else { (32, 4, 24, 48) };
        // (a library that did leave room would need no more than this)
        let mut b = vec![0u8; n as usize * (size + 16)];
        let ask = |b: &mut [u8]| -> Result<u32> {
            Ok(if later {
                call!(self.api, "GetTriggerInfo", self.h => i16, b.as_mut_ptr().cast() => *mut c_void, 0 => u64,
                    n => u64)
            } else {
                call!(self.api, "GetTriggerInfoBulk", self.h => i16, b.as_mut_ptr().cast() => *mut c_void, 0 => u32,
                    n as u32 - 1 => u32)
            })
        };
        self.api.function(name).ok()?;
        // (each one's status says more than the whole's)
        ask(&mut b).ok()?;
        let u32_at = |at: usize| Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?));
        let u64_at = |at: usize| Some(u64::from_le_bytes(b.get(at..at + 8)?.try_into().ok()?));
        let mut all = vec![0u64];
        for k in 1..n as usize {
            let at = k * size;
            // (0x02000000 with a number under 0x100: where between two samples it was is not known, nor asked for;
            // 0x01000000: this one's time has no relation to the one's before it)
            let known = matches!(u32_at(at)?, OK | 0x0200_0000..0x0200_0100);
            if !known || u32_at(at + number)? as usize != k {
                return None;
            }
            let since = u64_at(at + count)?.wrapping_sub(u64_at(at - size + count)?) & ((1 << bits) - 1);
            all.push(all[k - 1].checked_add(since)?);
        }
        Some(all)
    }
}

pub(super) fn port_source(port: i32) -> i32 {
    DIGITAL_PORT + port
}

/// The directory of the library, where it is not one it installs itself in.
pub(super) const WHERE: &str = "WIRESKEIN_PICOSDK";

/// Where a series' library may be: the user's own directory alone where one is given, else where its installers put it,
/// else wherever the system looks.
fn places(prefix: &str) -> Vec<PathBuf> {
    let file = libloading::library_filename(prefix);
    if let Some(d) = std::env::var_os(WHERE).filter(|d| !d.is_empty()) {
        return vec![PathBuf::from(d).join(file)];
    }
    let mut dirs: Vec<PathBuf> = vec![];
    if cfg!(windows) {
        for base in ["ProgramFiles", "ProgramW6432", "ProgramFiles(x86)"] {
            let Some(base) = std::env::var_os(base) else { continue };
            dirs.push(PathBuf::from(base).join("Pico Technology").join("SDK").join("lib"));
        }
    } else if cfg!(target_os = "macos") {
        let all = PathBuf::from("/Library/Frameworks/PicoSDK.framework/Libraries");
        dirs.push(all.join(format!("lib{prefix}")));
        dirs.push(all);
    } else {
        dirs.push("/opt/picoscope/lib".into());
    }
    let mut out: Vec<PathBuf> = dirs.into_iter().map(|d| d.join(&file)).collect();
    out.push(file.into());
    out
}

/// The libraries installed here, each loaded once and kept.
pub(super) fn installed() -> Vec<Arc<Api>> {
    static KEPT: Mutex<Vec<Arc<Api>>> = Mutex::new(vec![]);
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    for series in &SERIES {
        if !kept.iter().any(|a| a.series == series)
            && let Some(l) = load(places(series.prefix), Some("picoipp"))
        {
            kept.push(Arc::new(Api {
                series,
                of: Of::Library(l),
            }));
        }
    }
    kept.clone()
}
