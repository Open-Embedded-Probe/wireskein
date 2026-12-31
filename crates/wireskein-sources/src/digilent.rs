//! `digilent:[SERIAL][?CH1=2.5&probe=10]` - an Analog Discovery, a Digital Discovery or an Analog Discovery Pro of Digilent,
//! through `dwf`, the library that comes with its WaveForms, which the user installs: its digital lines `D0`... (a
//! Digital Discovery's DIN0 to DIN23, then its DIO), its analog inputs `CH1`...
//!
//! A one-shot is one buffer of the device's, both instruments started by one trigger where both are asked for. A
//! stream is what the library calls a record: logic lines only, sent as they are taken, and what the computer was too
//! late for said by the library.

use crate::library::{Args, Of, load, samples, wrote};
use crate::picoscope::PROBES;
use crate::saleae::volts;
use crate::sigrok::LINK_LOST;
use serde_json::{Map, Value, json};
use std::ffi::{c_char, c_void};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use wireskein_capture::driver::{
    Caps, Ctl, Device, Driver, External, Found, Held, Hold, LineCap, MemoryCaps, Open, OptionCap, OptionKind, Progress,
    RateLimit, Stage, StreamCaps,
};
use wireskein_capture::flow::{Flow, Shape};
use wireskein_capture::parts::{Chan, Data, Loss};
use wireskein_capture::request::Keep;
use wireskein_capture::spool::{Format, Spool, SpoolWorker};
use wireskein_capture::stream::{self, Chunk, Until};
use wireskein_capture::tally::{Taker, Tally};
use wireskein_capture::{Acquired, Error, Mode, Request, Result};
use wireskein_io::waves::{Of as Wide, Wave};

/// The library's file or its directory, where it is not one its installer puts it in.
const WHERE: &str = "WIRESKEIN_DWF";

// dwf.h's numbers
const ALL: i32 = 0;
const DIGITAL_DISCOVERY: i32 = 4;
const CONFIG_ANALOG_IN: i32 = 1;
const CONFIG_DIGITAL_IN: i32 = 4;
const CONFIG_ANALOG_IN_BUFFER: i32 = 7;
const CONFIG_DIGITAL_IN_BUFFER: i32 = 9;
const TRIGGER_NONE: u8 = 0;
const TRIGGER_PC: u8 = 1;
const TRIGGER_ANALOG_IN: u8 = 2;
const TRIGGER_DIGITAL_IN: u8 = 3;
/// (the first of the device's trigger pins)
const TRIGGER_EXTERNAL: u8 = 11;
/// How often both instruments are started again for a trigger pin whose edges come while they are.
const AGAIN: usize = 20;
const ARMED: u8 = 1;
const DONE: u8 = 2;
const SINGLE: i32 = 0;
const RECORD: i32 = 3;
const EDGE: i32 = 0;

/// What a USB 2 link carries, about: an ADP's is another.
const USB2: u64 = 20_000_000;

/// The library's functions.
struct Api {
    of: Of,
}

/// A function of the library called with what it takes, named with the types it has: refused with what it says of it.
macro_rules! call {
    ($api:expr, $name:literal, $($arg:expr => $ty:ty),* $(,)?) => {{
        let at = $api.function($name)?;
        // SAFETY: the function's own signature, as dwf.h has it; the pointers are to what lives through the call
        let ok = unsafe {
            let f: unsafe extern "C" fn($($ty),*) -> i32 = std::mem::transmute(at);
            let args = Args::default();
            args.called("digilent", $name, f($(args.put::<$ty, _>($arg)),*))
        };
        if ok != 0 { Ok(()) } else { Err($api.why($name)) }
    }};
}

fn text(b: &[u8]) -> String {
    let end = b.iter().position(|c| *c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).trim().to_string()
}

/// One of a device's ways of sharing its memory out.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct Config {
    analog: usize,
    logic: usize,
    analog_buffer: u64,
    logic_buffer: u64,
}

/// A device as it is listed.
#[derive(Debug, Clone, PartialEq)]
struct Seen {
    index: i32,
    kind: i32,
    name: String,
    serial: String,
    used: bool,
    configs: Vec<Config>,
}

impl Api {
    fn function(&self, name: &str) -> Result<*const c_void> {
        self.of.at(name).ok_or_else(|| {
            Error::Runtime(format!(
                "digilent: the WaveForms installed here has no {name}: a newer one is needed"
            ))
        })
    }
    fn why(&self, name: &str) -> Error {
        let mut b = [0u8; 512];
        if let Ok(at) = self.function("FDwfGetLastErrorMsg") {
            // SAFETY: it writes at most 512 characters
            unsafe {
                let f: unsafe extern "C" fn(*mut c_char) -> i32 = std::mem::transmute(at);
                f(b.as_mut_ptr().cast());
            }
        }
        let said = text(&b);
        wrote("digilent", &said);
        Error::Runtime(format!(
            "digilent: {}{name} failed",
            if said.is_empty() {
                String::new()
            } else {
                format!("{said}: ")
            }
        ))
    }
    fn version(&self) -> Result<String> {
        let mut b = [0u8; 64];
        call!(self, "FDwfGetVersion", b.as_mut_ptr().cast() => *mut c_char)?;
        let said = text(&b);
        wrote("digilent", &said);
        Ok(said)
    }
    /// Those connected, an open one too.
    fn connected(&self) -> Result<Vec<Seen>> {
        let mut n = 0i32;
        call!(self, "FDwfEnum", ALL => i32, &mut n => *mut i32)?;
        (0..n).map(|k| self.seen(k)).collect()
    }
    fn seen(&self, index: i32) -> Result<Seen> {
        let (mut name, mut serial) = ([0u8; 64], [0u8; 64]);
        let (mut kind, mut revision, mut used, mut n) = (0i32, 0i32, 0i32, 0i32);
        call!(self, "FDwfEnumDeviceName", index => i32, name.as_mut_ptr().cast() => *mut c_char)?;
        call!(self, "FDwfEnumSN", index => i32, serial.as_mut_ptr().cast() => *mut c_char)?;
        call!(self, "FDwfEnumDeviceType", index => i32, &mut kind => *mut i32, &mut revision => *mut i32)?;
        call!(self, "FDwfEnumDeviceIsOpened", index => i32, &mut used => *mut i32)?;
        call!(self, "FDwfEnumConfig", index => i32, &mut n => *mut i32)?;
        let config = |k: i32| -> Result<Config> {
            let of = |what: i32| -> Result<u64> {
                let mut v = 0i32;
                call!(self, "FDwfEnumConfigInfo", k => i32, what => i32, &mut v => *mut i32)?;
                Ok(v.max(0) as u64)
            };
            Ok(Config {
                analog: of(CONFIG_ANALOG_IN)? as usize,
                // (a sample has 32 at most)
                logic: of(CONFIG_DIGITAL_IN)?.min(32) as usize,
                analog_buffer: of(CONFIG_ANALOG_IN_BUFFER)?,
                logic_buffer: of(CONFIG_DIGITAL_IN_BUFFER)?,
            })
        };
        let serial = text(&serial);
        wireskein_capture::talk::secret(serial.strip_prefix("SN:").unwrap_or(&serial));
        wrote("digilent", &format!("{}, {serial}", text(&name)));
        Ok(Seen {
            index,
            kind,
            name: text(&name),
            serial: serial.strip_prefix("SN:").unwrap_or(&serial).to_string(),
            used: used != 0,
            configs: (0..n).map(config).collect::<Result<_>>()?,
        })
    }
}

/// An open device, closed when it is dropped.
struct Unit {
    api: Arc<Api>,
    h: i32,
}

impl Drop for Unit {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

impl Unit {
    fn open(api: &Arc<Api>, index: i32, config: usize) -> Result<Unit> {
        let mut h = 0i32;
        call!(api, "FDwfDeviceConfigOpen", index => i32, config as i32 => i32, &mut h => *mut i32)?;
        let unit = Unit { api: api.clone(), h };
        // (what is set waits for FDwf..Configure)
        call!(api, "FDwfDeviceAutoConfigureSet", h => i32, 0 => i32)?;
        Ok(unit)
    }
    fn close(&self) -> Result<()> {
        call!(self.api, "FDwfDeviceClose", self.h => i32)
    }

    /// The clock of the digital lines, which a rate is a whole part of.
    fn clock(&self) -> Result<f64> {
        let mut hz = 0f64;
        call!(self.api, "FDwfDigitalInInternalClockInfo", self.h => i32, &mut hz => *mut f64)?;
        if hz.is_finite() && hz >= 1.0 {
            return Ok(hz);
        }
        Err(Error::Protocol(format!("digilent: a clock of {hz} Hz")))
    }
    /// The digital lines' sample as so many bits: those it has.
    fn width(&self, bits: usize) -> Result<usize> {
        let mut got = 0i32;
        call!(self.api, "FDwfDigitalInSampleFormatSet", self.h => i32, bits as i32 => i32)?;
        call!(self.api, "FDwfDigitalInSampleFormatGet", self.h => i32, &mut got => *mut i32)?;
        if matches!(got, 8 | 16 | 32) && got as usize >= bits {
            return Ok(got as usize);
        }
        Err(Error::Protocol(format!("digilent: samples of {got} bits, not {bits}")))
    }
    /// How many samples of that form the device's buffer has.
    fn logic_room(&self) -> Result<u64> {
        let mut most = 0i32;
        call!(self.api, "FDwfDigitalInBufferSizeInfo", self.h => i32, &mut most => *mut i32)?;
        Ok(most.max(0) as u64)
    }
    /// The digital lines sampled at the part of the clock nearest to `hz`: that part.
    fn divide(&self, clock: f64, hz: u64, least: u32) -> Result<u32> {
        let mut most = 0u32;
        call!(self.api, "FDwfDigitalInDividerInfo", self.h => i32, &mut most => *mut u32)?;
        let hz = hz.max(1) as f64;
        if hz > clock / least as f64 * 1.01 {
            return Err(Error::Value(format!(
                "digilent: {hz} Hz: at most {} Hz with these lines",
                (clock / least as f64).round()
            )));
        }
        let by = (clock / hz).round().max(least as f64);
        if by > most as f64 * 1.01 {
            return Err(Error::Value(format!(
                "digilent: {hz} Hz: at least {} Hz",
                (clock / most.max(1) as f64).ceil()
            )));
        }
        let by = (by as u32).min(most.max(1));
        let mut got = 0u32;
        call!(self.api, "FDwfDigitalInDividerSet", self.h => i32, by => u32)?;
        call!(self.api, "FDwfDigitalInDividerGet", self.h => i32, &mut got => *mut u32)?;
        Ok(got.max(1))
    }
    fn logic_status(&self, read: bool) -> Result<u8> {
        let mut s = 0u8;
        call!(self.api, "FDwfDigitalInStatus", self.h => i32, read as i32 => i32, &mut s => *mut u8)?;
        Ok(s)
    }
    fn analog_status(&self, read: bool) -> Result<u8> {
        let mut s = 0u8;
        call!(self.api, "FDwfAnalogInStatus", self.h => i32, read as i32 => i32, &mut s => *mut u8)?;
        Ok(s)
    }
    fn logic_run(&self, on: bool) -> Result<()> {
        call!(self.api, "FDwfDigitalInConfigure", self.h => i32, on as i32 => i32, on as i32 => i32)
    }
    fn analog_run(&self, on: bool) -> Result<()> {
        call!(self.api, "FDwfAnalogInConfigure", self.h => i32, on as i32 => i32, on as i32 => i32)
    }
    /// The samples read last, `bytes` of them.
    fn logic_data(&self, bytes: usize) -> Result<Vec<u8>> {
        let mut b = vec![0u8; bytes];
        call!(self.api, "FDwfDigitalInStatusData", self.h => i32, b.as_mut_ptr().cast() => *mut c_void,
            bytes as i32 => i32)?;
        samples("digilent", "the logic lines", &b);
        Ok(b)
    }
    /// The volts an analog input takes from its lowest to its highest: those it can be set to.
    fn ranges(&self) -> Result<Vec<f64>> {
        let (mut v, mut n) = ([0f64; 32], 0i32);
        call!(self.api, "FDwfAnalogInChannelRangeSteps", self.h => i32, v.as_mut_ptr() => *mut f64,
            &mut n => *mut i32)?;
        let mut v = v[..(n.clamp(0, 32)) as usize].to_vec();
        v.retain(|x| x.is_finite() && *x > 0.0);
        v.sort_by(f64::total_cmp);
        Ok(v)
    }
    fn analog_fastest(&self) -> Result<f64> {
        let (mut least, mut most) = (0f64, 0f64);
        call!(self.api, "FDwfAnalogInFrequencyInfo", self.h => i32, &mut least => *mut f64, &mut most => *mut f64)?;
        Ok(most)
    }
    fn analog_room(&self) -> Result<u64> {
        let (mut least, mut most) = (0i32, 0i32);
        call!(self.api, "FDwfAnalogInBufferSizeInfo", self.h => i32, &mut least => *mut i32, &mut most => *mut i32)?;
        Ok(most.max(0) as u64)
    }
}

fn places() -> Vec<PathBuf> {
    if let Some(d) = std::env::var_os(WHERE).filter(|d| !d.is_empty()) {
        let d = PathBuf::from(d);
        return if d.is_dir() {
            vec![d.join(libloading::library_filename("dwf")), d.join("dwf")]
        } else {
            vec![d]
        };
    }
    let mut out: Vec<PathBuf> = vec![];
    if cfg!(target_os = "macos") {
        out.push("/Library/Frameworks/dwf.framework/dwf".into());
        out.push("/Applications/WaveForms.app/Contents/Frameworks/dwf.framework/dwf".into());
    }
    out.push(libloading::library_filename("dwf").into());
    if cfg!(target_os = "linux") {
        out.push("libdwf.so.3".into());
    }
    out
}

/// The library installed here, loaded once and kept.
fn installed() -> Option<Arc<Api>> {
    static KEPT: Mutex<Option<Arc<Api>>> = Mutex::new(None);
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    if kept.is_none() {
        *kept = load(places(), None).map(|l| Arc::new(Api { of: Of::Library(l) }));
    }
    kept.clone()
}

/// Digilent's devices, through the maker's library.
pub struct Digilent {
    library: fn() -> Option<Arc<Api>>,
}

impl Default for Digilent {
    fn default() -> Digilent {
        Digilent { library: installed }
    }
}

/// What is said where WaveForms is not found.
fn missing() -> String {
    format!(
        "WaveForms is not installed here (its library dwf is what a device is reached by): get it from Digilent; one \
         in another directory: {WHERE}=DIR"
    )
}

impl Driver for Digilent {
    fn kind(&self) -> &'static str {
        "digilent"
    }
    fn about(&self) -> &'static str {
        "a Digilent Analog Discovery, Digital Discovery or ADP through WaveForms, installed here: digilent:, digilent:SERIAL"
    }
    fn list(&self) -> Result<Vec<Found>> {
        let Some(api) = (self.library)() else {
            return Ok(vec![]);
        };
        let found = |s: Seen| {
            let mut facts = Map::new();
            facts.insert("driver".into(), json!("digilent"));
            facts.insert("model".into(), json!(s.name));
            facts.insert("serial".into(), json!(s.serial));
            Found {
                source: format!("digilent:{}", s.serial),
                label: format!("{} {}", s.name, s.serial),
                facts,
            }
        };
        Ok(api.connected()?.into_iter().map(found).collect())
    }
    fn none(&self) -> Option<String> {
        Some(match (self.library)() {
            None => missing(),
            Some(_) => "no device found by WaveForms' library".into(),
        })
    }
    fn open(&self, address: &str, _how: &Open) -> Result<Box<dyn Device>> {
        let (serial, how) = address.split_once('?').unwrap_or((address, ""));
        let api = (self.library)().ok_or_else(|| Error::NotFound(format!("digilent: {}", missing())))?;
        let all = api.connected()?;
        let serial = serial.trim();
        let mut of = all
            .iter()
            .filter(|s| serial.is_empty() || s.serial == serial)
            .peekable();
        let there = of.peek().is_some();
        if serial.is_empty() && all.len() > 1 {
            let each: Vec<String> = all.iter().map(|s| format!("digilent:{}", s.serial)).collect();
            return Err(Error::Value(format!(
                "digilent: {} are connected, say which: {}",
                all.len(),
                each.join(", ")
            )));
        }
        let Some(seen) = of.find(|s| !s.used).cloned() else {
            let which = if serial.is_empty() { "device" } else { serial };
            return Err(if there {
                Error::Connection(format!("digilent: another program has the {which} open (WaveForms?)"))
            } else {
                Error::NotFound(format!("digilent: no {which} found"))
            });
        };
        let unit = Unit::open(&api, seen.index, 0)?;
        Ok(Box::new(Discovery::of(unit, seen, address, how)?))
    }
}

struct Discovery {
    /// (None: only while it is opened another way)
    unit: Option<Unit>,
    api: Arc<Api>,
    config: usize,
    seen: Seen,
    version: String,
    clock: f64,
    ranges: Vec<f64>,
    /// the ranges and probes the address gives, by the key of their option
    set: Map<String, Value>,
}

/// An analog input's number; None: a digital line.
fn input(id: &str) -> Option<usize> {
    let n: usize = id.strip_prefix("CH")?.parse().ok()?;
    n.checked_sub(1)
}

fn digital(id: &str) -> Result<usize> {
    let d = id.strip_prefix('D').and_then(|d| d.parse().ok());
    d.ok_or_else(|| Error::Value(format!("digilent: {id}: no such line")))
}

fn range_key(ch: usize) -> String {
    format!("range_ch{}", ch + 1)
}

fn probe_key(ch: usize) -> String {
    format!("probe_ch{}", ch + 1)
}

/// The volts to either side of 0, as a choice is written.
fn half(range: f64) -> String {
    wireskein_io::pyfmt::g(range / 2.0, 4)
}

fn gcd(a: u64, b: u64) -> u64 {
    if b == 0 { a } else { gcd(b, a % b) }
}

/// A clock and its divider as a rate.
fn ratio(clock: f64, by: u32) -> (u64, u64) {
    let (c, by) = (clock.round() as u64, by as u64);
    let k = gcd(c, by).max(1);
    (c / k, by / k)
}

impl Discovery {
    fn of(unit: Unit, seen: Seen, address: &str, how: &str) -> Result<Discovery> {
        let api = unit.api.clone();
        let logic = seen.configs.first().is_some_and(|c| c.logic > 0);
        let analog = seen.configs.first().map_or(0, |c| c.analog);
        let mut d = Discovery {
            version: api.version()?,
            clock: if logic { unit.clock()? } else { 0.0 },
            ranges: if analog > 0 { unit.ranges()? } else { vec![] },
            unit: Some(unit),
            api,
            config: 0,
            seen,
            set: Map::new(),
        };
        let choices: Vec<String> = d.ranges.iter().map(|r| half(*r)).collect();
        let (mut every, mut probes) = (None, None);
        for o in how.split('&').filter(|o| !o.is_empty()) {
            let (key, v) = o.split_once('=').unwrap_or((o, ""));
            let probe = key.strip_prefix("probe_");
            let ch = input(probe.unwrap_or(key)).filter(|c| *c < analog);
            if ch.is_none() && !["range", "probe"].contains(&key) {
                return Err(Error::Value(format!(
                    "digilent:{address}: {o} is not known (range=25: every input's volts to either side of 0, \
                     CH1=2.5: one's; probe=10: a 10x probe on every input, probe_CH1=10: on one)"
                )));
            }
            let of_probe = key == "probe" || probe.is_some();
            let of: Vec<&str> = if of_probe {
                PROBES.to_vec()
            } else {
                choices.iter().map(String::as_str).collect()
            };
            if !of.contains(&v) {
                return Err(Error::Value(format!(
                    "digilent:{address}: {o}: one of {}",
                    of.join(", ")
                )));
            }
            match (ch, of_probe) {
                (Some(ch), true) => drop(d.set.insert(probe_key(ch), json!(v))),
                (Some(ch), false) => drop(d.set.insert(range_key(ch), json!(v))),
                (None, true) => probes = Some(v),
                (None, false) => every = Some(v),
            }
        }
        for (key, v) in [(range_key as fn(usize) -> String, every), (probe_key, probes)] {
            for ch in 0..analog {
                if let Some(v) = v {
                    d.set.entry(key(ch)).or_insert(json!(v));
                }
            }
        }
        Ok(d)
    }

    fn unit(&self) -> Result<&Unit> {
        self.unit
            .as_ref()
            .ok_or_else(|| Error::Connection("digilent: the device is not open any more".into()))
    }
    fn now(&self) -> Config {
        self.seen.configs.get(self.config).copied().unwrap_or_default()
    }

    /// The device opened so that it holds so many samples of each: as it is if it does, else in the first of its
    /// configurations that does (one it cannot hold is the capture's own to say).
    fn fit(&mut self, logic: (usize, u64), analog: (usize, u64)) -> Result<()> {
        let fits = |c: &Config| {
            c.logic >= logic.0 && c.logic_buffer >= logic.1 && c.analog >= analog.0 && c.analog_buffer >= analog.1
        };
        if fits(&self.now()) {
            return Ok(());
        }
        let Some(k) = self.seen.configs.iter().position(fits) else {
            return Ok(());
        };
        self.unit = None;
        self.unit = Some(Unit::open(&self.api, self.seen.index, k)?);
        self.config = k;
        Ok(())
    }

    /// The bits of a sample that has these lines.
    fn bits(&self, lines: &[usize]) -> usize {
        let last = lines.iter().max().map_or(0, |d| d + 1);
        let least = if self.seen.kind == DIGITAL_DISCOVERY { 8 } else { 16 };
        [8, 16, 32].into_iter().find(|w| *w >= last.max(least)).unwrap_or(32)
    }
    /// The least its clock is divided by with samples of so many bits: a Digital Discovery's whole speed is for 8.
    fn least(&self, bits: usize) -> u32 {
        if self.seen.kind == DIGITAL_DISCOVERY {
            (bits / 8) as u32
        } else {
            1
        }
    }

    fn range(&self, req: Option<&Request>, ch: usize) -> f64 {
        let key = range_key(ch);
        let v = req.and_then(|r| r.options.get(&key)).or(self.set.get(&key));
        let v = v.and_then(|v| v.as_str()).unwrap_or_default();
        let widest = self.ranges.last().copied().unwrap_or(50.0);
        self.ranges.iter().copied().find(|r| half(*r) == v).unwrap_or(widest)
    }
    /// What the probe on an input divides by, as it is written.
    fn probe(&self, req: Option<&Request>, ch: usize) -> String {
        let key = probe_key(ch);
        let v = req.and_then(|r| r.options.get(&key)).or(self.set.get(&key));
        v.and_then(|v| v.as_str()).unwrap_or("1").to_string()
    }
    /// ... as a number, and the volts to either side of 0 it can take at the probe's tip.
    fn tip(&self, req: &Request, ch: usize) -> (f64, f64) {
        let by = self.probe(Some(req), ch).parse().unwrap_or(1.0);
        (by, self.range(Some(req), ch) / 2.0 * by)
    }

    fn allows(&self, req: &Request) -> Result<()> {
        let no = |what: &str| Err(Error::Value(format!("digilent: {what}")));
        if req.arm_now {
            return no("its trigger is looked for once the samples before it are taken (no arm now)");
        }
        if req.glitch_filter_ns.is_some() || req.input_hysteresis.is_some() {
            return no("no glitch filter and no hysteresis to set");
        }
        if req.analog_rate_hz.is_some_and(|r| r != req.rate_hz) || req.analog_samples.is_some_and(|n| n != req.samples)
        {
            return no("its analog inputs are taken with its digital lines: one rate and one length for both");
        }
        if let Some((_, id, _)) = req.analog.iter().find(|a| a.2.is_some()) {
            return no(&format!(
                "{id}: an input's range is given in volts, in the source: digilent:?{id}=2.5"
            ));
        }
        if req.mode == Mode::Stream && !req.analog.is_empty() {
            return no("a stream is of digital lines only: voltages come in a one-shot");
        }
        if let Some((name, kind)) = &req.trigger
            && req.trigger_volts.is_some()
            && !matches!(kind.as_str(), "rise" | "fall")
        {
            return no(&format!(
                "trigger {name}:{kind}: a voltage triggers as it rises or falls"
            ));
        }
        Ok(())
    }

    /// Its digital lines set up: (the bits of a sample, the clock's divider).
    fn set_logic(&self, req: &Request, lines: &[usize]) -> Result<(usize, u32)> {
        let u = self.unit()?;
        call!(self.api, "FDwfDigitalInReset", u.h => i32)?;
        if self.seen.kind == DIGITAL_DISCOVERY {
            // (DIN0 the first bit, not DIO24)
            call!(self.api, "FDwfDigitalInInputOrderSet", u.h => i32, 0 => i32)?;
        }
        let width = u.width(self.bits(lines))?;
        let by = u.divide(self.clock, req.rate_hz, self.least(width))?;
        Ok((width, by))
    }

    fn one_shot(&mut self, req: &Request, ctl: &Ctl) -> Result<Acquired> {
        let n = req.samples;
        if n == 0 {
            return Err(Error::Value("digilent: how many samples?".into()));
        }
        let lines: Vec<usize> = req.channels.iter().map(|c| digital(&c.1)).collect::<Result<_>>()?;
        let inputs: Vec<usize> = req
            .analog
            .iter()
            .map(|a| input(&a.1).ok_or_else(|| Error::Value(format!("digilent: {}: no analog input", a.1))))
            .collect::<Result<_>>()?;
        let of = |on: &[usize]| on.iter().max().map_or((0, 0), |k| (k + 1, n));
        self.fit(of(&lines), of(&inputs))?;
        let u = self.unit()?;
        let h = u.h;
        let holds = |most: u64, what: &str| {
            Err(Error::Value(format!(
                "digilent: {n} samples: the device holds {most} of its {what}{}",
                if inputs.is_empty() {
                    " (more: --mode stream)"
                } else {
                    ""
                }
            )))
        };
        let on_line = req.trigger.as_ref().and_then(|t| {
            let (_, id) = req.channels.iter().find(|c| c.0 == t.0)?;
            Some((digital(id).ok()?, t.1.as_str()))
        });
        let on_input = req.trigger.as_ref().and_then(|t| {
            let (_, id, _) = req.analog.iter().find(|a| a.0 == t.0)?;
            Some((input(id)?, t.1.as_str()))
        });
        let falls = req.trigger.as_ref().is_some_and(|t| t.1 == "fall") as i32;
        let source = match (on_line, on_input) {
            _ if req.external() => TRIGGER_EXTERNAL,
            (Some(_), _) => TRIGGER_DIGITAL_IN,
            (_, Some(_)) => TRIGGER_ANALOG_IN,
            // (two started by one trigger of ours, one at once)
            _ if !lines.is_empty() && !inputs.is_empty() => TRIGGER_PC,
            _ => TRIGGER_NONE,
        };
        let waits = matches!(source, TRIGGER_DIGITAL_IN | TRIGGER_ANALOG_IN | TRIGGER_EXTERNAL);
        let before = if waits {
            req.pretrigger.unwrap_or(0).min(n - 1)
        } else {
            0
        };

        let mut logic = None;
        let mut rate = None;
        if !lines.is_empty() {
            let (width, by) = self.set_logic(req, &lines)?;
            let most = u.logic_room()?;
            if n > most {
                return holds(most, "digital lines");
            }
            call!(self.api, "FDwfDigitalInAcquisitionModeSet", h => i32, SINGLE => i32)?;
            call!(self.api, "FDwfDigitalInBufferSizeSet", h => i32, n as i32 => i32)?;
            call!(self.api, "FDwfDigitalInTriggerSourceSet", h => i32, source => u8)?;
            if source != TRIGGER_NONE {
                call!(self.api, "FDwfDigitalInTriggerPositionSet", h => i32, (n - before) as u32 => u32)?;
                call!(self.api, "FDwfDigitalInTriggerPrefillSet", h => i32, before as u32 => u32)?;
                call!(self.api, "FDwfDigitalInTriggerAutoTimeoutSet", h => i32, 0.0 => f64)?;
            }
            if source == TRIGGER_EXTERNAL {
                call!(self.api, "FDwfDigitalInTriggerSlopeSet", h => i32, falls => i32)?;
            }
            if let Some((d, kind)) = on_line {
                let m = |of: &[&str]| if of.contains(&kind) { 1u32 << d } else { 0 };
                call!(self.api, "FDwfDigitalInTriggerSet", h => i32, m(&["low"]) => u32, m(&["high"]) => u32,
                    m(&["rise", "both"]) => u32, m(&["fall", "both"]) => u32)?;
            }
            logic = Some(width);
            rate = Some((ratio(self.clock, by), self.clock / by as f64));
        }
        if !inputs.is_empty() {
            call!(self.api, "FDwfAnalogInReset", h => i32)?;
            let most = u.analog_room()?;
            if n > most {
                return holds(most, "analog inputs");
            }
            let fastest = u.analog_fastest()?;
            let want = rate.map_or(req.rate_hz as f64, |r| r.1);
            if want > fastest * 1.01 {
                return Err(Error::Value(format!(
                    "digilent: {want} Hz: its analog inputs take {fastest} Hz at most"
                )));
            }
            let mut hz = 0f64;
            call!(self.api, "FDwfAnalogInFrequencySet", h => i32, want => f64)?;
            call!(self.api, "FDwfAnalogInFrequencyGet", h => i32, &mut hz => *mut f64)?;
            if !(hz.is_finite() && hz > 0.0) {
                return Err(Error::Protocol(format!("digilent: a rate of {hz} Hz")));
            }
            call!(self.api, "FDwfAnalogInAcquisitionModeSet", h => i32, SINGLE => i32)?;
            call!(self.api, "FDwfAnalogInBufferSizeSet", h => i32, n as i32 => i32)?;
            for ch in 0..self.now().analog {
                let on = inputs.contains(&ch);
                call!(self.api, "FDwfAnalogInChannelEnableSet", h => i32, ch as i32 => i32, on as i32 => i32)?;
                if on {
                    let range = self.range(Some(req), ch);
                    call!(self.api, "FDwfAnalogInChannelOffsetSet", h => i32, ch as i32 => i32, 0.0 => f64)?;
                    call!(self.api, "FDwfAnalogInChannelRangeSet", h => i32, ch as i32 => i32, range => f64)?;
                }
            }
            call!(self.api, "FDwfAnalogInTriggerSourceSet", h => i32, source => u8)?;
            if source != TRIGGER_NONE {
                // (where the middle of the buffer is from the trigger)
                let middle = (n as f64 / 2.0 - before as f64) / hz;
                call!(self.api, "FDwfAnalogInTriggerPositionSet", h => i32, middle => f64)?;
                call!(self.api, "FDwfAnalogInTriggerAutoTimeoutSet", h => i32, 0.0 => f64)?;
            }
            if source == TRIGGER_EXTERNAL {
                call!(self.api, "FDwfAnalogInTriggerConditionSet", h => i32, falls => i32)?;
            }
            if let Some((ch, _)) = on_input {
                let v = req.trigger_volts.unwrap_or(0.0);
                let (by, most) = self.tip(req, ch);
                if v.abs() > most {
                    return Err(Error::Value(format!(
                        "digilent: a trigger at {v} V: past the input's range (±{most} V)"
                    )));
                }
                call!(self.api, "FDwfAnalogInTriggerTypeSet", h => i32, EDGE => i32)?;
                call!(self.api, "FDwfAnalogInTriggerChannelSet", h => i32, ch as i32 => i32)?;
                call!(self.api, "FDwfAnalogInTriggerLevelSet", h => i32, v / by => f64)?;
                call!(self.api, "FDwfAnalogInTriggerConditionSet", h => i32, falls => i32)?;
            }
            if rate.is_none() {
                rate = Some((((hz * 1000.0).round() as u64, 1000), hz));
            }
            // its own, for its samples' places
            rate = rate.map(|r| (r.0, if logic.is_some() { r.1 } else { hz }));
        }
        let ((num, den), tick) = rate.ok_or_else(|| Error::Value("digilent: no line to take".into()))?;
        let k = gcd(num, den).max(1);
        let tick_hz = (num / k, den / k);

        // the one that only follows is ready before the one that finds the trigger looks for it
        let (has_logic, has_analog) = (logic.is_some(), !inputs.is_empty());
        let follow = |analog: bool| {
            if analog {
                u.analog_status(false)
            } else {
                u.logic_status(false)
            }
        };
        let run = |analog: bool, on: bool| if analog { u.analog_run(on) } else { u.logic_run(on) };
        let mut order: Vec<bool> = vec![];
        order.extend(has_analog.then_some(true));
        order.extend(has_logic.then_some(false));
        if source == TRIGGER_ANALOG_IN {
            order.reverse();
        }
        let seconds = n as f64 / tick;
        ctl.starting();
        let t0 = Instant::now();
        let halt = || order.iter().for_each(|a| drop(run(*a, false)));
        let wait = |analog: bool, until: &dyn Fn(u8) -> bool| -> Result<()> {
            loop {
                if until(follow(analog)?) {
                    return Ok(());
                }
                let el = t0.elapsed().as_secs_f64();
                ctl.tell(&Progress {
                    stage: Stage::Taking,
                    elapsed_s: el,
                    bytes: 0,
                    of_bytes: None,
                    backlog: 0,
                    losses: 0,
                });
                if ctl.stopped() {
                    halt();
                    return Err(Error::Runtime(
                        "digilent: stopped before it had taken its samples".into(),
                    ));
                }
                if el > seconds * 1.5 + if waits { req.timeout_s } else { 10.0 } {
                    halt();
                    return Err(Error::Timeout(if waits {
                        format!("digilent: no trigger came in {} s (--timeout)", req.timeout_s)
                    } else {
                        "digilent: the device does not end its capture".into()
                    }));
                }
                std::thread::sleep(Duration::from_millis(2));
            }
        };
        let both = order.len() > 1;
        for again in 0.. {
            for (k, analog) in order.iter().enumerate() {
                run(*analog, true)?;
                if k + 1 < order.len() || source == TRIGGER_PC || both && source == TRIGGER_EXTERNAL {
                    wait(*analog, &|s| s == ARMED || s == DONE)?;
                }
            }
            // (the pin starts each of the two: an edge that came before the second was ready started the first alone)
            if !(both && source == TRIGGER_EXTERNAL) || follow(order[0])? == ARMED {
                break;
            }
            halt();
            if again == AGAIN {
                return Err(Error::Runtime(
                    "digilent: the edges on its trigger pin come too often to start digital lines and voltages at the \
                     same one: take one of the two sorts, or trigger on a line"
                        .into(),
                ));
            }
        }
        if source == TRIGGER_PC {
            call!(self.api, "FDwfDeviceTriggerPC", h => i32)?;
        }
        for analog in &order {
            wait(*analog, &|s| s == DONE)?;
        }

        let mut channels = vec![];
        if let Some(width) = logic {
            u.logic_status(true)?;
            let step = width / 8;
            let data = u.logic_data(n as usize * step)?;
            for ((name, _), d) in req.channels.iter().zip(&lines) {
                let mut bits = vec![0u8; n.div_ceil(8) as usize];
                for (k, b) in data.iter().skip(d / 8).step_by(step).enumerate() {
                    bits[k / 8] |= (b >> (d % 8) & 1) << (k % 8);
                }
                channels.push(Chan::Bits {
                    name: name.clone(),
                    data: Data::Mem(bits),
                    n,
                    step: 1,
                    pin: *d as u16,
                });
            }
        }
        let mut notes = vec![];
        if has_analog {
            u.analog_status(true)?;
            let mut hz = 0f64;
            call!(self.api, "FDwfAnalogInFrequencyGet", h => i32, &mut hz => *mut f64)?;
            // the first sample's time from the trigger: where the middle came to be, less half of them
            let mut middle = (n as f64 / 2.0 - before as f64) / hz;
            if waits {
                call!(self.api, "FDwfAnalogInTriggerPositionStatus", h => i32, &mut middle => *mut f64)?;
            }
            let first = middle - n as f64 / 2.0 / hz;
            let from = before as f64 / tick;
            for ((name, id, _), ch) in req.analog.iter().zip(&inputs) {
                let mut v = vec![0f64; n as usize];
                call!(self.api, "FDwfAnalogInStatusData", h => i32, *ch as i32 => i32, v.as_mut_ptr() => *mut f64,
                    n as i32 => i32)?;
                samples("digilent", id, &v);
                let (by, most) = self.tip(req, *ch);
                if by != 1.0 {
                    v.iter_mut().for_each(|x| *x *= by);
                }
                if v.iter().any(|x| x.abs() >= most * 0.999) {
                    let probe = if by == 1.0 {
                        String::new()
                    } else {
                        format!(" with its {by}x probe")
                    };
                    notes.push(format!(
                        "{name}: reached ±{most} V, the range of {id}{probe}: past it, it is cut there"
                    ));
                }
                let w = Wave {
                    name: id.clone(),
                    start: first,
                    of: Wide::Volts {
                        rate_hz: ((hz * 1000.0).round() as i64, 1000),
                        unit: "V".into(),
                        values: v,
                    },
                };
                // (alone it is its own clock: its first sample the start)
                let from = if has_logic { from } else { -first };
                channels.push(volts(name, id, w, |t| (t + from) * tick, 0, n)?);
            }
        }
        halt();
        let mut meta = self.meta(req);
        if waits {
            meta.insert("trigger_tick".into(), json!(before));
        }
        if !notes.is_empty() {
            meta.insert("capture_notes".into(), json!(notes));
        }
        Ok(Acquired {
            tick_hz,
            channels,
            meta,
            parts: None,
            lost: vec![],
            layout: "timeline".into(),
            temp_dir: None,
            samples: Some(n),
        })
    }

    fn meta(&self, req: &Request) -> Map<String, Value> {
        let mut meta = Map::new();
        let pc: Map<String, Value> = req.channels.iter().map(|(n, id)| (n.clone(), json!(id))).collect();
        meta.insert("probe_channels".into(), Value::Object(pc));
        let mut probe = self.facts();
        if !req.analog.is_empty() {
            let tips = req
                .analog
                .iter()
                .filter_map(|a| Some((a.1.clone(), self.tip(req, input(&a.1)?))));
            let tips: Vec<(String, (f64, f64))> = tips.collect();
            let each = |of: fn(&(f64, f64)) -> f64| {
                Value::Object(tips.iter().map(|(id, t)| (id.clone(), json!(of(t)))).collect())
            };
            probe.insert("range_v".into(), each(|t| t.1));
            if tips.iter().any(|(_, t)| t.0 != 1.0) {
                probe.insert("divided_by".into(), each(|t| t.0));
            }
        }
        meta.insert("probe".into(), Value::Object(probe));
        meta
    }

    fn stream(&mut self, req: &Request, ctl: &Ctl) -> Result<Acquired> {
        let dir = match req.keep {
            Keep::Losses => None,
            Keep::All => {
                let base = req.spool_dir.clone().unwrap_or_else(std::env::temp_dir);
                Some(stream::temp_dir(&base, ".wireskein-digilent-")?)
            }
        };
        let got = self.stream_into(req, ctl, dir.as_deref());
        if let (Err(_), Some(d)) = (&got, &dir) {
            let _ = std::fs::remove_dir_all(d);
        }
        got
    }

    fn stream_into(&mut self, req: &Request, ctl: &Ctl, dir: Option<&Path>) -> Result<Acquired> {
        let lines: Vec<usize> = req.channels.iter().map(|c| digital(&c.1)).collect::<Result<_>>()?;
        // the most room there is for a computer that is late
        let last = lines.iter().max().map_or(1, |d| d + 1);
        let most = |c: &&Config| if c.logic >= last { c.logic_buffer } else { 0 };
        let room = self.seen.configs.iter().max_by_key(most).map_or(0, |c| c.logic_buffer);
        self.fit((last, room), (0, 0))?;
        let (width, by) = self.set_logic(req, &lines)?;
        let step = width as u64 / 8;
        let rate = ratio(self.clock, by);
        let hz = self.clock / by as f64;
        let u = self.unit()?;
        let h = u.h;
        let most = u.logic_room()?;
        call!(self.api, "FDwfDigitalInAcquisitionModeSet", h => i32, RECORD => i32)?;
        call!(self.api, "FDwfDigitalInBufferSizeSet", h => i32, most as i32 => i32)?;
        call!(self.api, "FDwfDigitalInTriggerSourceSet", h => i32, TRIGGER_NONE => u8)?;
        let want = req.duration().map(|d| (d * hz).round().max(1.0) as u64);
        // how many it records (0: no end of its own)
        let length = want.and_then(|n| i32::try_from(n).ok()).unwrap_or(0) as u32;
        call!(self.api, "FDwfDigitalInTriggerPrefillSet", h => i32, 0 => u32)?;
        call!(self.api, "FDwfDigitalInTriggerPositionSet", h => i32, length => u32)?;

        let names: Vec<String> = req.channels.iter().map(|c| c.0.clone()).collect();
        let flow = Arc::new(Flow::new(Shape::from_env()));
        let (inlet, outlet) = stream::pipe(flow.clone());
        let taker = match dir {
            None => Taker::Tally(Tally::new(names, Some(width), req.on_loss_stop).of_device("the device")),
            Some(d) => Taker::Spool(
                SpoolWorker::start_with(
                    Spool::new(
                        names,
                        lines.iter().map(|&k| k as u16).collect(),
                        rate,
                        Format::Packed {
                            width,
                            positions: lines.clone(),
                        },
                        req.on_loss_stop,
                        Some(d),
                    )
                    .of_device("the device"),
                    flow.clone(),
                )
                // nothing dropped here: a host behind is late for the device, whose library says so
                .waits(),
            ),
        };
        let until = Until {
            deadline: None,
            of_bytes: want.map(|n| n * step),
            stage: Stage::Taking,
            on_loss_stop: req.on_loss_stop,
        };
        ctl.starting();
        u.logic_run(true)?;
        let (got, failed) = std::thread::scope(|s| {
            let reader = s.spawn(|| {
                // (dropped as this ends, which ends the stream)
                let inlet = inlet;
                let mut at = 0u64;
                let end = want.unwrap_or(u64::MAX);
                while at < end && !inlet.stopping() && !ctl.stopped() {
                    let state = u.logic_status(true)?;
                    let (mut have, mut lost, mut bad) = (0i32, 0i32, 0i32);
                    call!(self.api, "FDwfDigitalInStatusRecord", h => i32, &mut have => *mut i32,
                        &mut lost => *mut i32, &mut bad => *mut i32)?;
                    let have = have.max(0) as u64;
                    // (written over as they were read: the oldest of them)
                    let bad = (bad.max(0) as u64).min(have);
                    at += lost.max(0) as u64 + bad;
                    if have > bad {
                        let mut data = u.logic_data((have * step) as usize)?;
                        data.drain(..(bad * step) as usize);
                        data.truncate((end.saturating_sub(at).min(have - bad) * step) as usize);
                        let n = data.len() as u64 / step;
                        if !inlet.put(Chunk { at: at * step, data }) {
                            break;
                        }
                        at += n;
                    } else if state == DONE && at < end {
                        return Err(Error::Runtime("the device ended its record".into()));
                    } else {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                }
                Ok::<(), Error>(())
            });
            let got = stream::collect(&outlet, taker, &until, ctl, || None);
            drop(outlet);
            let failed = reader
                .join()
                .unwrap_or_else(|_| Err(Error::Runtime("digilent: its reader failed".into())));
            (got, failed.err())
        });
        let _ = u.logic_run(false);
        let got = got?;
        let samples = got.bytes / step;
        if samples == 0 {
            return Err(failed.unwrap_or_else(|| Error::Runtime("digilent: no samples came".into())));
        }
        let mut lost = got.lost;
        if let Some(e) = &failed {
            let mut l = Loss::new(
                got.parts.len() as i64 - 1,
                format!("{LINK_LOST}after {samples} samples ({e})"),
                true,
            );
            l.at_tick = got.tally.is_some().then_some(samples as i64);
            lost.push(l);
        }
        let mut meta = self.meta(req);
        meta.insert(
            "stream".into(),
            json!({"duration_s": req.duration(), "on_loss": if req.on_loss_stop { "stop" } else { "continue" },
                   "frames": got.chunks, "bytes": got.bytes, "read_s": (got.read_s * 1000.0).round() / 1000.0,
                   "stopped": got.stopped, "keep": req.keep.name(), "flow": flow.report()}),
        );
        if let Some(t) = got.tally {
            meta.insert("tally".into(), t);
        }
        if failed.is_some() {
            meta.insert("ended_by".into(), json!("link"));
        }
        Ok(Acquired {
            tick_hz: rate,
            channels: got.parts.first().map(|p| p.channels.clone()).unwrap_or_default(),
            meta,
            parts: Some(got.parts),
            lost,
            layout: "timeline".into(),
            temp_dir: dir.map(Path::to_path_buf),
            samples: None,
        })
    }
}

impl Device for Discovery {
    fn facts(&self) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert("driver".into(), json!("digilent"));
        m.insert("model".into(), json!(self.seen.name));
        m.insert("serial".into(), json!(self.seen.serial));
        m.insert("library".into(), json!(format!("dwf {}", self.version)));
        m
    }
    fn hold(&self) -> Hold {
        Hold::Lock {
            what: "the device, open in WaveForms' library".into(),
        }
    }
    fn caps(&mut self) -> Result<Caps> {
        let all = &self.seen.configs;
        let logic = all.iter().map(|c| c.logic).max().unwrap_or(0);
        let analog = all.iter().map(|c| c.analog).max().unwrap_or(0);
        let mut limits = vec![];
        let mut held = vec![];
        let mut keep = |lines: usize, hz: f64, samples: u64| {
            let max_hz = hz.round() as u64;
            limits.push(RateLimit { lines, max_hz });
            for trigger in [false, true] {
                held.push(Held {
                    mode: Mode::OneShot,
                    trigger,
                    lines,
                    max_hz,
                    samples,
                    seconds: None,
                });
            }
        };
        let u = self.unit()?;
        if logic > 0 {
            let most = all.iter().map(|c| c.logic_buffer).max().unwrap_or(0);
            let mut widths: Vec<usize> = [8, 16, 32].iter().map(|k| self.bits(&[k.min(&logic) - 1])).collect();
            widths.dedup();
            for bits in widths {
                u.width(bits)?;
                keep(
                    bits.min(logic),
                    self.clock / self.least(bits) as f64,
                    u.logic_room()?
                        .max(if self.seen.kind == DIGITAL_DISCOVERY { 0 } else { most }),
                );
            }
        } else {
            keep(
                1,
                u.analog_fastest()?,
                all.iter().map(|c| c.analog_buffer).max().unwrap_or(0),
            );
        }
        let stream = StreamCaps {
            limits: limits.clone(),
            bytes_per_s: (!self.seen.name.contains("Pro")).then_some(USB2),
            sample_bits: if self.seen.kind == DIGITAL_DISCOVERY {
                vec![]
            } else {
                vec![(16, 16), (32, 32)]
            },
            ..StreamCaps::default()
        };
        let choices: Vec<String> = self.ranges.iter().map(|r| half(*r)).collect();
        let mut options = vec![OptionCap::new(
            "timeout_s",
            "Trigger timeout",
            OptionKind::Float {
                min: 0.01,
                max: 86_400.0,
            },
            json!(10.0),
            "s",
            "How long the trigger is waited for before the capture fails.",
        )];
        for ch in 0..analog {
            options.push(OptionCap::new(
                &range_key(ch),
                &format!("CH{} range", ch + 1),
                OptionKind::Choice(choices.clone()),
                json!(half(self.range(None, ch))),
                "V",
                "The volts the input takes to either side of 0; past them it is cut. With a 10x probe it is ten times \
                 as much at the probe's tip.",
            ));
        }
        for ch in 0..analog {
            options.push(OptionCap::new(
                &probe_key(ch),
                &format!("CH{} probe", ch + 1),
                OptionKind::Choice(PROBES.map(String::from).to_vec()),
                json!(self.probe(None, ch)),
                "x",
                "What the probe on the input divides by, as its switch says (1x, 10x): the voltages are recorded as they \
                 are at its tip.",
            ));
        }
        let line = |id: String, analog| LineCap { id, analog };
        let mut sources = 0;
        let pins = call!(self.api, "FDwfDeviceTriggerInfo", u.h => i32, &mut sources => *mut i32);
        let pins = pins.is_ok() && sources >> TRIGGER_EXTERNAL & 1 == 1;
        Ok(Caps {
            lines: (0..logic)
                .map(|d| line(format!("D{d}"), false))
                .chain((1..=analog).map(|c| line(format!("CH{c}"), true)))
                .collect(),
            // (a sample has every line up to the last one on)
            from_first: true,
            memory: Some(MemoryCaps {
                limits,
                held,
                pretrigger: true,
                ..MemoryCaps::default()
            }),
            modes: if logic > 0 {
                vec![Mode::OneShot, Mode::Stream]
            } else {
                vec![Mode::OneShot]
            },
            stream: (logic > 0).then_some(stream),
            triggers: ["rise", "fall", "both", "high", "low"].map(String::from).to_vec(),
            external: pins.then_some(External { volts: None }),
            options,
            ..Caps::default()
        })
    }
    fn capture(&mut self, req: &Request, ctl: &Ctl) -> Result<Acquired> {
        self.caps()?.check(req)?;
        self.allows(req)?;
        match req.mode {
            Mode::OneShot => self.one_shot(req, ctl),
            Mode::Stream => self.stream(req, ctl),
            _ => Err(Error::Value("digilent: a one-shot or a stream".into())),
        }
    }
    fn close(self: Box<Self>) -> Result<()> {
        Ok(())
    }
}

#[cfg(test)]
#[path = "digilent/tests.rs"]
mod tests;
