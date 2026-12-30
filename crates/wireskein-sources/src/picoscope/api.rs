//! The functions of PicoSDK, the maker's library, which the user installs: one library a series, all of the same
//! functions under their own prefix (`ps3000aRunBlock`), some with an argument more or less. Written from the
//! programmer's guides of each series' A API; nothing of the library is in WireSkein.

use libloading::Library;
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
    /// OpenUnit has the resolution, which is a setting (8 to 16 bits)
    pub(super) resolution: bool,
    /// ChangePowerSource is there: a scope that runs on USB alone asks for it
    power: bool,
}

pub(super) const SERIES: [Series; 4] = [
    Series {
        prefix: "ps2000a",
        name: "2000",
        oversample: true,
        resolution: false,
        power: false,
    },
    Series {
        prefix: "ps3000a",
        name: "3000",
        oversample: true,
        resolution: false,
        power: true,
    },
    Series {
        prefix: "ps4000a",
        name: "4000A",
        oversample: false,
        resolution: false,
        power: true,
    },
    Series {
        prefix: "ps5000a",
        name: "5000",
        oversample: false,
        resolution: true,
        power: true,
    },
];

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

/// Where the functions are found: the library, or (tests) a stand-in's.
pub(super) enum Of {
    Library(Library),
    #[cfg(test)]
    StandIn(fn(&str) -> Option<*const c_void>),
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

/// A digital line's part in the trigger, and an input's: as the library reads them, packed.
#[repr(C, packed)]
struct Pair(i32, i32);

const CLEAR_AND_ADD: i32 = 3;
const DIGITAL_PORT: i32 = 0x80;
/// The parts of a trigger's conditions, in the 2000's and 3000's form: A, B, C, D, external, aux, pulse width, digital.
const CONDITIONS: usize = 8;

impl Api {
    fn function(&self, name: &str) -> Result<*const c_void> {
        let name = format!("{}{name}", self.series.prefix);
        let at = match &self.of {
            // SAFETY: only the address is taken
            Of::Library(l) => unsafe { l.get::<*const c_void>(name.as_bytes()) }.ok().map(|s| *s),
            #[cfg(test)]
            Of::StandIn(find) => find(&name),
        };
        at.filter(|p| !p.is_null()).ok_or_else(|| {
            Error::Runtime(format!(
                "picoscope: the PicoSDK installed here has no {name}: a newer one is needed"
            ))
        })
    }

    /// The serial numbers of those connected and not open in any program.
    pub(super) fn connected(&self) -> Result<Vec<String>> {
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
        let name = std::ffi::CString::new(serial).map_err(|_| Error::Value("picoscope: a serial number".into()))?;
        let name = if serial.is_empty() {
            std::ptr::null()
        } else {
            name.as_ptr()
        };
        let mut h = 0i16;
        let got = if self.series.resolution {
            call!(self, "OpenUnit", &mut h => *mut i16, name => *const c_char, 0 => i32)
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
        let unit = Unit { api: self.clone(), h };
        // (one on USB power, or not on USB 3: open once that is said to be all right)
        if self.series.power && matches!(got, NO_POWER_SUPPLY | NOT_USB3) {
            let got = call!(self, "ChangePowerSource", h => i16, got => u32);
            self.done("starting it on USB power", got)?;
        } else {
            self.done("opening it", got)?;
        }
        Ok(Some(unit))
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
    fn close(&self) -> Result<()> {
        let got = call!(self.api, "CloseUnit", self.h => i16);
        self.api.done("closing it", got)
    }
    /// What it says of itself: its variant (`3206DMSO`: 3), its serial number (4), the library's version (0).
    pub(super) fn info(&self, which: u32) -> Result<String> {
        let (mut b, mut need) = (vec![0u8; 256], 0i16);
        let got = call!(self.api, "GetUnitInfo", self.h => i16, b.as_mut_ptr().cast() => *mut c_char,
            b.len() as i16 => i16, &mut need => *mut i16, which => u32);
        self.api.done("asking what it is", got)?;
        Ok(text(&b))
    }
    /// 0: 8 bits, 1: 12, 2: 14, 3: 15, 4: 16.
    pub(super) fn resolution(&self, which: i32) -> Result<()> {
        let got = call!(self.api, "SetDeviceResolution", self.h => i16, which => i32);
        self.api.done("setting its resolution", got)
    }
    /// An analog input on (its coupling 0: AC, 1: DC, and its range by number) or off.
    pub(super) fn channel(&self, ch: i32, on: Option<(i32, i32)>) -> Result<()> {
        let (coupling, range) = on.unwrap_or((1, 8));
        let got = call!(self.api, "SetChannel", self.h => i16, ch => i32, on.is_some() as i16 => i16,
            coupling => i32, range => i32, 0.0 => f32);
        if on.is_none() {
            // (C and D of one on USB power alone cannot even be turned off)
            return Ok(());
        }
        self.api.done(&format!("turning {} on", (b'A' + ch as u8) as char), got)
    }
    /// Eight digital lines on (the volts between 0 and 1) or off.
    pub(super) fn port(&self, port: i32, on: Option<f64>) -> Result<()> {
        let level = (on.unwrap_or(0.0) / 5.0 * 32767.0).round().clamp(-32767.0, 32767.0) as i16;
        let got = call!(self.api, "SetDigitalPort", self.h => i16, DIGITAL_PORT + port => i32,
            on.is_some() as i16 => i16, level => i16);
        let lines = format!("D{}-D{}", port * 8, port * 8 + 7);
        self.api.done(
            &format!("turning {lines} {}", if on.is_some() { "on" } else { "off" }),
            got,
        )
    }
    /// The count its range's volts are.
    pub(super) fn full(&self) -> Result<i16> {
        let mut v = 0i16;
        let got = call!(self.api, "MaximumValue", self.h => i16, &mut v => *mut i16);
        self.api.done("asking its full scale", got)?;
        if v <= 0 {
            return Err(Error::Protocol(format!("the PicoScope says its full scale is {v}")));
        }
        Ok(v)
    }
    /// A setting of its clock (None: not one it takes with the inputs that are on).
    pub(super) fn timebase(&self, n: u32, samples: u64) -> Result<Option<Timebase>> {
        let ask = |samples: i32| -> Result<(u32, f32, i32)> {
            let (mut ns, mut most) = (0f32, 0i32);
            let got = if self.api.series.oversample {
                call!(self.api, "GetTimebase2", self.h => i16, n => u32, samples => i32, &mut ns => *mut f32,
                    0 => i16, &mut most => *mut i32, 0 => u32)
            } else {
                call!(self.api, "GetTimebase2", self.h => i16, n => u32, samples => i32, &mut ns => *mut f32,
                    &mut most => *mut i32, 0 => u32)
            };
            Ok((got, ns, most))
        };
        let mut got = ask(samples.min(i32::MAX as u64) as i32)?;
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
            ns: got.1 as f64,
            most: got.2.max(0) as u64,
        }))
    }
    pub(super) fn trigger(&self, t: Trigger, digital: bool) -> Result<()> {
        let (on, source, level, how) = match t {
            Trigger::Analog(source, level, how) => (1, source, level, how),
            _ => (0, 0, 0, 0),
        };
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
        let got = if self.api.series.resolution {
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
        let mut ms = 0i32;
        let (before, after) = (before as i32, after as i32);
        let got = if self.api.series.oversample {
            call!(self.api, "RunBlock", self.h => i16, before => i32, after => i32, timebase => u32, 0 => i16,
                &mut ms => *mut i32, 0 => u32, null_mut() => *mut c_void, null_mut() => *mut c_void)
        } else {
            call!(self.api, "RunBlock", self.h => i16, before => i32, after => i32, timebase => u32,
                &mut ms => *mut i32, 0 => u32, null_mut() => *mut c_void, null_mut() => *mut c_void)
        };
        self.api.done("starting it", got)
    }
    pub(super) fn ready(&self) -> Result<bool> {
        let mut r = 0i16;
        let got = call!(self.api, "IsReady", self.h => i16, &mut r => *mut i16);
        self.api.done("waiting for it", got)?;
        Ok(r != 0)
    }
    pub(super) fn stop(&self) -> Result<()> {
        let got = call!(self.api, "Stop", self.h => i16);
        self.api.done("stopping it", got)
    }
    /// Where an input's samples are to go (`source`: 0 on: A on, 0x80 on: the digital lines by eights).
    ///
    /// # Safety
    /// `to` stays where it is, of its length, until it is taken back (an empty one given) or the scope is closed.
    pub(super) unsafe fn buffer(&self, source: i32, to: &mut [i16]) -> Result<()> {
        let at = if to.is_empty() { null_mut() } else { to.as_mut_ptr() };
        let got = call!(self.api, "SetDataBuffer", self.h => i16, source => i32, at => *mut i16,
            to.len() as i32 => i32, 0 => u32, 0 => i32);
        self.api.done("giving it room for its samples", got)
    }
    /// Samples from `from` on into the buffers: how many, and which analog inputs went past their range (a bit each).
    pub(super) fn values(&self, from: u64, n: usize) -> Result<(usize, i16)> {
        let (mut n, mut over) = (n as u32, 0i16);
        let got = call!(self.api, "GetValues", self.h => i16, from as u32 => u32, &mut n => *mut u32, 1 => u32,
            0 => i32, 0 => u32, &mut over => *mut i16);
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

fn load(prefix: &str) -> Option<Library> {
    places(prefix).into_iter().find_map(|p| {
        if p.is_absolute() && !p.exists() {
            return None;
        }
        // SAFETY: the maker's library, as the user installed it
        #[cfg(windows)]
        let got = unsafe {
            use libloading::os::windows as w;
            // (with those it needs beside it)
            let beside = if p.is_absolute() {
                w::LOAD_WITH_ALTERED_SEARCH_PATH
            } else {
                0
            };
            w::Library::load_with_flags(&p, beside).map(Library::from)
        };
        #[cfg(not(windows))]
        let got = unsafe {
            // (one it needs, from beside it: found by its name once it is loaded, and kept so)
            if p.is_absolute()
                && let Ok(l) = Library::new(p.with_file_name(libloading::library_filename("picoipp")))
            {
                std::mem::forget(l);
            }
            Library::new(&p)
        };
        got.ok()
    })
}

/// The libraries installed here, each loaded once and kept.
pub(super) fn installed() -> Vec<Arc<Api>> {
    static KEPT: Mutex<Vec<Arc<Api>>> = Mutex::new(vec![]);
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    for series in &SERIES {
        if !kept.iter().any(|a| a.series == series)
            && let Some(l) = load(series.prefix)
        {
            kept.push(Arc::new(Api {
                series,
                of: Of::Library(l),
            }));
        }
    }
    kept.clone()
}
