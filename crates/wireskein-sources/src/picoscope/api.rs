//! The functions of PicoSDK, the maker's library, which the user installs: one library a series, all of the same
//! functions under their own prefix (`ps3000aRunBlock`), some with an argument more or less. Written from the
//! programmer's guides of each series, and for the 3000E, whose guide is not to be had, from the maker's open
//! Python wrappers (pyPicoSDK); nothing of the library is in WireSkein.

use crate::library::{Of, load};
use std::cell::Cell;
use std::ffi::{c_char, c_void};
use std::path::PathBuf;
use std::ptr::null_mut;
use std::sync::{Arc, Mutex};
use wireskein_capture::{Error, Result};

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
}

const FIVE: [(&str, i32); 5] = [("8", 0), ("12", 1), ("14", 2), ("15", 3), ("16", 4)];

pub(super) const SERIES: [Series; 10] = [
    Series {
        prefix: "ps2000a",
        name: "2000",
        oversample: true,
        bits: &[],
        power: false,
        widest: 50.0,
        later: false,
    },
    Series {
        prefix: "ps3000a",
        name: "3000",
        oversample: true,
        bits: &[],
        power: true,
        widest: 50.0,
        later: false,
    },
    Series {
        prefix: "ps4000a",
        name: "4000A",
        oversample: false,
        bits: &[],
        power: true,
        widest: 200.0,
        later: false,
    },
    Series {
        prefix: "ps5000a",
        name: "5000",
        oversample: false,
        bits: &FIVE,
        power: true,
        widest: 50.0,
        later: false,
    },
    Series {
        prefix: "ps6000a",
        name: "6000E",
        oversample: false,
        bits: &[("8", 0), ("10", 10), ("12", 1)],
        power: false,
        widest: 20.0,
        later: true,
    },
    Series {
        prefix: "psospa",
        name: "3000E",
        oversample: false,
        bits: &[("8", 0), ("10", 10)],
        power: false,
        widest: 20.0,
        later: true,
    },
    Series {
        prefix: FIRST,
        name: "2200",
        oversample: true,
        bits: &[],
        power: false,
        widest: 20.0,
        later: false,
    },
    Series {
        prefix: FIRST_3000,
        name: "3000 (first)",
        oversample: true,
        bits: &[],
        power: false,
        widest: 200.0,
        later: false,
    },
    Series {
        prefix: OLD_4000,
        name: "4000",
        oversample: true,
        bits: &[],
        power: false,
        widest: 100.0,
        later: false,
    },
    Series {
        prefix: OLD_6000,
        name: "6000",
        oversample: true,
        bits: &[],
        power: false,
        widest: 20.0,
        later: false,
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
}

/// What the calls answer with (PicoStatus.h).
const OK: u32 = 0;
const NOT_FOUND: u32 = 0x03;
const INVALID_TIMEBASE: u32 = 0x0E;
const TOO_MANY_SAMPLES: u32 = 0x1D;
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
        TOO_MANY_SAMPLES => "more samples than its memory holds",
        0x25 => "it holds no samples",
        0x27 => "it is busy with a call",
        NO_POWER_SUPPLY => "its power supply is not connected",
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
            f($($arg),+)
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
            f($($arg),*)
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
            let got = call!(self, "ChangePowerSource", h => i16, got => u32);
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
}

impl Drop for Unit {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

/// What `RunBlock` waits for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Trigger {
    None,
    /// an analog input, the level in its own counts, and the direction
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
            return Ok(text(&b));
        }
        let got = call!(self.api, "GetUnitInfo", self.h => i16, b.as_mut_ptr().cast() => *mut c_char,
            b.len() as i16 => i16, &mut need => *mut i16, which => u32);
        self.api.done("asking what it is", got)?;
        Ok(text(&b))
    }
    /// The bits a value has, by their number (`Series::bits`).
    pub(super) fn resolution(&self, which: i32) -> Result<()> {
        let got = call!(self.api, "SetDeviceResolution", self.h => i16, which => i32);
        self.api.done("setting its resolution", got)
    }
    /// An analog input on (its coupling 0: AC, 1: DC, 50: DC into 50 ohms, its range by number and by its volts) or
    /// off.
    pub(super) fn channel(&self, ch: i32, on: Option<(i32, i32, f64)>) -> Result<()> {
        let what = || {
            format!(
                "turning {} {}",
                (b'A' + ch as u8) as char,
                if on.is_some() { "on" } else { "off" }
            )
        };
        if self.first() {
            let (coupling, range, _) = on.unwrap_or((1, 8, 5.0));
            let got = first!(self.api, "_set_channel", self.h => i16, ch as i16 => i16, on.is_some() as i16 => i16,
                coupling as i16 => i16, range as i16 => i16);
            return self.well(&what(), got);
        }
        if self.api.series.later {
            let got = match on {
                None => call!(self.api, "SetChannelOff", self.h => i16, ch => i32),
                // (0 V of offset, its whole bandwidth)
                Some((coupling, _, volts)) if self.api.series.prefix == "psospa" => {
                    let nv = (volts * 1e9).round() as i64;
                    call!(self.api, "SetChannelOn", self.h => i16, ch => i32, coupling => i32, -nv => i64, nv => i64,
                        X1_NV => i32, 0.0 => f64, 0 => i32)
                }
                Some((coupling, range, _)) => {
                    call!(self.api, "SetChannelOn", self.h => i16, ch => i32, coupling => i32, range => i32,
                        0.0 => f64, 0 => i32)
                }
            };
            return self.api.done(&what(), got);
        }
        let (coupling, range, _) = on.unwrap_or((1, 8, 5.0));
        let on16 = on.is_some() as i16;
        let got = match self.api.series.prefix {
            OLD_4000 => call!(self.api, "SetChannel", self.h => i16, ch => i32, on16 => i16, coupling as i16 => i16,
                range => i32),
            // (its number of 50 ohms: 2; its whole bandwidth)
            OLD_6000 => call!(self.api, "SetChannel", self.h => i16, ch => i32, on16 => i16, coupling.min(2) => i32,
                range => i32, 0.0 => f32, 0 => i32),
            _ => call!(self.api, "SetChannel", self.h => i16, ch => i32, on16 => i16, coupling => i32, range => i32,
                0.0 => f32),
        };
        if on.is_none() {
            // (C and D of one on USB power alone cannot even be turned off)
            return Ok(());
        }
        self.api.done(&what(), got)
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
    pub(super) fn stop(&self) -> Result<()> {
        if self.first() {
            return self.well("stopping it", first!(self.api, "_stop", self.h => i16));
        }
        let got = call!(self.api, "Stop", self.h => i16);
        self.api.done("stopping it", got)
    }
    /// Where an input's samples are to go (`source`: 0 on: A on, 0x80 on: the digital lines by eights; `first`: the
    /// first of a capture's, which on the later form takes back all there was before).
    ///
    /// # Safety
    /// `to` stays where it is, of its length, until it is taken back (an empty one given) or the scope is closed.
    pub(super) unsafe fn buffer(&self, source: i32, to: &mut [i16], first: bool) -> Result<()> {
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
                    to.len() as i64 => i64, INT16 => i32, 0 => u64, RAW => u32, action => i32)
            } else {
                call!(self.api, "SetDataBuffer", self.h => i16, source => i32, at.cast() => *mut c_void,
                    to.len() as i32 => i32, INT16 => i32, 0 => u64, RAW => u32, action => i32)
            };
            return self.api.done("giving it room for its samples", got);
        }
        // (as they are, of its one segment)
        let got = match self.api.series.prefix {
            OLD_4000 => call!(self.api, "SetDataBuffer", self.h => i16, source => i32, at => *mut i16,
                to.len() as i32 => i32),
            OLD_6000 => call!(self.api, "SetDataBuffer", self.h => i16, source => i32, at => *mut i16,
                to.len() as u32 => u32, 0 => i32),
            _ => call!(self.api, "SetDataBuffer", self.h => i16, source => i32, at => *mut i16,
                to.len() as i32 => i32, 0 => u32, 0 => i32),
        };
        self.api.done("giving it room for its samples", got)
    }
    /// Samples from `from` on into the buffers: how many, and which analog inputs went past their range (a bit each).
    pub(super) fn values(&self, from: u64, n: usize) -> Result<(usize, i16)> {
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
                RAW => u32, 0 => u64, &mut over => *mut i16);
            self.api.done("reading it", got)?;
            return Ok((n as usize, over));
        }
        let (mut n, mut over) = (n as u32, 0i16);
        let got = if self.api.series.prefix == OLD_4000 {
            call!(self.api, "GetValues", self.h => i16, from as u32 => u32, &mut n => *mut u32, 1 => u32,
                0 => i16, 0 => u16, &mut over => *mut i16)
        } else {
            call!(self.api, "GetValues", self.h => i16, from as u32 => u32, &mut n => *mut u32, 1 => u32,
                0 => i32, 0 => u32, &mut over => *mut i16)
        };
        self.api.done("reading it", got)?;
        Ok((n as usize, over))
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
