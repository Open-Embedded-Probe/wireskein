//! The demo device (`demo:`): a logic analyser with no hardware, sending a known waveform as raw packed samples, so
//! the driver's interface and the shared flow - the conversion of packed samples, the budget, the losses, the files
//! - are tried without a device, and a new driver has an example to follow.
//!
//! Its waveform `counter` (the default): lines D0..D{n-1} are the bits of a counter of samples, line k bit k of the
//! sample's index since the start, a square wave of period 2^(k+1) samples (divided clocks, no bus). Its waveform
//! `buses`: UART, I2C and SPI on D0..D7, a scene of 5 ms repeated (`crate::demo_buses`). All lines are sent, packed in the fewest whole bytes (1, 2 or 4), as
//! WeAct's logic analysers and most others send them. The address is `[NAME][?OPTION&...]`:
//!
//! - `lines=N` (16): 1 to 32 lines
//! - `type=stream` (the default: it sends samples as it takes them, through its own buffer, dropping what the host
//!   is too late for) or `type=memory` (it keeps them in its memory, then is read out at the host's pace)
//! - `max_rate=HZ` (200M), `link=BYTES_A_SECOND` (400M: what its link carries; streaming, the rate is limited by it
//!   for the lines' packing), `memory=BYTES` (64M), `buffer=BYTES` (1M: a streaming device's own buffer)
//! - the `buses` have a link of 80M and a memory of 16M unless given (a scene of 5 ms needs no more)
//! - `pace=real` (the default: samples come at the rate asked) or `pace=fast` (as fast as the host takes them),
//!   `read=BYTES_A_SECOND` (a memory read out this fast; 0, the default: as fast as the host takes it)
//! - `chunk=BYTES` (64k): what one transfer brings
//! - `analog=N` (0): analog lines A0..A{N-1} (0 to 4), each a sine of 0 to 3.3 V over 100 of its samples (12 bits,
//!   at its own rate: the setting `analog_rate_hz`, up to 1 MHz; as many samples as the logic capture, or the
//!   setting `analog_samples`); a memory device's trigger may be on one, at a voltage
//!
//! Its settings beyond the shared form (`Caps::options`): `analog_rate_hz` and `analog_samples` with analog lines;
//! a memory device's `arm_now` (the trigger looked for from the first sample, not after the pretrigger) and
//! `timeout_s` (the trigger must come within it, at the rate asked, else the capture fails).
//! Its trigger (rise, fall, high or low on a line), of either type: a memory device's waited for in its memory, a
//! stream's one-shot starting where it comes (as the web's `crate::demo_now` does).
//! - on purpose: `drop=K[,K...]` the device drops those chunks (a loss), `stall=MS` the spool's first job held
//!   that long (a disk that stood still), `stall=drop` held until the device dropped a chunk and `stall=backlog:BYTES`
//!   until the stream's backlog came to that (a stall that ends on what happened, not on the host's pace: a test's), `fail=K` the device stops in error after chunk K, `unplug=K` its connection is lost there
//!   (`ended_by: link`),
//!   `firmware=FILE` the device needs FILE sent at each open (found as a vendor's file would be: `find_firmware`),
//!   `budget=MIB` the stream's budget (else `WIRESKEIN_CAPTURE_FLOW`'s), `disk=MBPS` the spool's writes paced at that
//!   many MB/s (a disk slower than the stream: the reader drops what the spool cannot take, a loss on the host, §91)

use crate::clock::Instant;
use crate::demo_buses::Scene;
use crate::driver::{
    self, Caps, Ctl, Device, Driver, FirmwareNeed, Found, Hold, LineCap, MemoryCaps, Open, OptionCap, OptionKind,
    Progress, RateLimit, Stage, StreamCaps, Thresholds,
};
use crate::error::{Error, Result};
use crate::flow::{Flow, Shape, Stall};
use crate::packed::Packing;
use crate::parts::{Acquired, Loss, Part};
use crate::request::{Keep, Mode, Request};
use crate::spool::{Format, Spool, SpoolWorker};
use crate::stream::{self, Chunk, Inlet, Until};
use crate::tally::{Taker, Tally};
use serde_json::{Map, Value, json};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

pub struct Demo;

/// How long the demo device's `stall=` holds the spool's first job.
#[derive(Debug, Clone, PartialEq)]
pub enum DemoStall {
    /// this many milliseconds
    Ms(u64),
    /// until the device has dropped a chunk
    Drop,
    /// until the stream's backlog has come to this many bytes
    Backlog(u64),
}

/// How the demo device is set (its address's options).
#[derive(Debug, Clone, PartialEq)]
pub struct Options {
    pub name: String,
    pub lines: usize,
    pub memory_type: bool,
    pub max_rate: u64,
    pub link: u64,
    pub memory: u64,
    pub buffer: u64,
    pub real_pace: bool,
    pub read: u64,
    pub chunk: usize,
    pub drop: Vec<u64>,
    pub stall: Option<DemoStall>,
    pub fail: Option<u64>,
    /// that failure is its connection lost (`unplug=`)
    pub unplug: bool,
    pub firmware: Option<String>,
    /// the stream's budget in MiB (None: WIRESKEIN_CAPTURE_FLOW's or the default)
    pub budget_mib: Option<u64>,
    /// a slow disk: the spool's writes paced at this many MB/s (`Shape::disk_mbps`)
    pub disk_mbps: Option<f64>,
    /// analog lines A0..A{n-1}
    pub analog: usize,
}

/// The demo's analog lines' fastest rate.
pub const ANALOG_MAX_HZ: u64 = 1_000_000;
/// Its analog sine's period, in its samples.
const SINE_PERIOD: u64 = 100;
/// Volts of a 12-bit step (3.3 V over 4096), in nV.
const ANALOG_SCALE_NV: i64 = 805_664;

impl Default for Options {
    fn default() -> Options {
        Options {
            name: "counter".into(),
            lines: 16,
            memory_type: false,
            max_rate: 200_000_000,
            link: 400_000_000,
            memory: 64 << 20,
            buffer: 1 << 20,
            real_pace: true,
            read: 0,
            chunk: 64 << 10,
            drop: vec![],
            stall: None,
            fail: None,
            unplug: false,
            firmware: None,
            budget_mib: None,
            disk_mbps: None,
            analog: 0,
        }
    }
}

/// Analog line k's raw value (12 bits) at its sample i: a sine over SINE_PERIOD samples, a quarter period later each
/// line.
pub fn analog_raw(k: usize, i: u64) -> u16 {
    let ph = ((i + k as u64 * SINE_PERIOD / 4) % SINE_PERIOD) as f64 / SINE_PERIOD as f64;
    (((1.0 - (2.0 * std::f64::consts::PI * ph).cos()) / 2.0) * 4095.0).round() as u16
}

/// Its volts.
pub fn analog_volts(raw: u16) -> f64 {
    raw as f64 * ANALOG_SCALE_NV as f64 * 1e-9
}

fn count(k: &str, v: &str) -> Result<u64> {
    let (num, mul) = match v.chars().last() {
        Some('k' | 'K') => (&v[..v.len() - 1], 1e3),
        Some('M') => (&v[..v.len() - 1], 1e6),
        Some('G') => (&v[..v.len() - 1], 1e9),
        _ => (v, 1.0),
    };
    num.parse::<f64>()
        .ok()
        .filter(|x| *x >= 0.0)
        .map(|x| (x * mul).round() as u64)
        .ok_or_else(|| Error::Value(format!("demo: {k}={v}: a count (k, M, G)")))
}

impl Options {
    pub fn parse(address: &str) -> Result<Options> {
        let mut o = Options::default();
        let (name, query) = address.split_once('?').unwrap_or((address, ""));
        if !name.is_empty() {
            if name != "counter" && name != "buses" {
                return Err(Error::Value(format!(
                    "demo:{name}: the demo device's waveform is `counter`, `buses` or `analog`"
                )));
            }
            o.name = name.into();
            if name == "buses" {
                // as fast as a high speed USB analyser with two bytes a sample; a scene is 5 ms
                o.link = 80_000_000;
                o.memory = 16 << 20;
            }
        }
        for w in query.split('&').filter(|w| !w.is_empty()) {
            let (k, v) = w.split_once('=').unwrap_or((w, ""));
            match k {
                "lines" => o.lines = count(k, v)? as usize,
                "type" => {
                    o.memory_type = match v {
                        "stream" => false,
                        "memory" => true,
                        _ => return Err(Error::Value(format!("demo: type={v}: stream or memory"))),
                    }
                }
                "max_rate" => o.max_rate = count(k, v)?,
                "link" => o.link = count(k, v)?,
                "memory" => o.memory = count(k, v)?,
                "buffer" => o.buffer = count(k, v)?,
                "pace" => {
                    o.real_pace = match v {
                        "real" => true,
                        "fast" => false,
                        _ => return Err(Error::Value(format!("demo: pace={v}: real or fast"))),
                    }
                }
                "read" => o.read = count(k, v)?,
                "chunk" => o.chunk = count(k, v)?.max(64) as usize,
                "drop" => o.drop = v.split(',').map(|x| count(k, x)).collect::<Result<Vec<_>>>()?,
                "stall" => {
                    o.stall = Some(match v.split_once(':') {
                        _ if v == "drop" => DemoStall::Drop,
                        Some(("backlog", n)) => DemoStall::Backlog(count(k, n)?),
                        _ => DemoStall::Ms(
                            count(k, v)
                                .map_err(|_| Error::Value(format!("demo: stall={v}: MS, drop or backlog:BYTES")))?,
                        ),
                    })
                }
                "fail" => o.fail = Some(count(k, v)?),
                "unplug" => (o.fail, o.unplug) = (Some(count(k, v)?), true),
                "firmware" => o.firmware = Some(v.to_string()),
                "budget" => o.budget_mib = Some(count(k, v)?),
                "disk" => {
                    o.disk_mbps = Some(
                        v.parse::<f64>()
                            .ok()
                            .filter(|x| *x > 0.0)
                            .ok_or_else(|| Error::Value(format!("demo: disk={v}: MB/s, above 0")))?,
                    )
                }
                "analog" => o.analog = count(k, v)? as usize,
                _ => {
                    return Err(Error::Value(format!(
                        "demo: {k}: not an option (lines, type, max_rate, link, memory, buffer, pace, read, chunk, \
                         drop, stall, fail, unplug, firmware, budget, disk, analog)"
                    )));
                }
            }
        }
        if !(1..=32).contains(&o.lines) {
            return Err(Error::Value(format!("demo: lines={}: 1 to 32", o.lines)));
        }
        if o.analog > 4 {
            return Err(Error::Value(format!("demo: analog={}: 0 to 4", o.analog)));
        }
        Ok(o)
    }

    pub fn packing(&self) -> Packing {
        Packing::bytes_for(self.lines)
    }

    pub fn caps(&self) -> Caps {
        let mut lines: Vec<LineCap> = (0..self.lines)
            .map(|k| LineCap {
                id: format!("D{k}"),
                analog: false,
            })
            .collect();
        lines.extend((0..self.analog).map(|k| LineCap {
            id: format!("A{k}"),
            analog: true,
        }));
        let mut options = vec![];
        if self.analog > 0 {
            options.push(OptionCap::new(
                "analog_rate_hz",
                "Analog rate",
                OptionKind::Int {
                    min: 1,
                    max: ANALOG_MAX_HZ as i64,
                },
                Value::Null,
                "Hz",
                "Samples a second of the analog lines (none: the logic rate, up to 1 MHz).",
            ));
            options.push(OptionCap::new(
                "analog_samples",
                "Analog samples",
                OptionKind::Int {
                    min: 1,
                    max: 10_000_000,
                },
                Value::Null,
                "",
                "How many analog samples (none: as long as the logic capture).",
            ));
        }
        if self.memory_type {
            options.push(OptionCap::new(
                "arm_now",
                "Arm at once",
                OptionKind::Bool,
                json!(false),
                "",
                "Look for the trigger from the first sample, not after the pretrigger (fewer samples may come before it).",
            ));
            options.push(OptionCap::new(
                "timeout_s",
                "Trigger timeout",
                OptionKind::Float {
                    min: 0.001,
                    max: 3600.0,
                },
                json!(10.0),
                "s",
                "The trigger must come within this long, else the capture fails.",
            ));
        }
        // all lines are always sent, in the device's packing: the link bounds a stream's rate by it
        let width = self.packing().width as u64;
        let limits = vec![RateLimit {
            lines: self.lines,
            max_hz: (self.link * 8 / width).min(self.max_rate),
        }];
        let memory_limits = vec![RateLimit {
            lines: self.lines,
            max_hz: self.max_rate,
        }];
        Caps {
            lines,
            from_first: false,
            rates: vec![],
            stream: (!self.memory_type).then_some(StreamCaps {
                limits,
                bytes_per_s: Some(self.link),
                buffer_bytes: Some(self.buffer),
                // (every line sent, whichever are on)
                sample_bits: vec![(self.lines, self.packing().width)],
                ..StreamCaps::default()
            }),
            memory: self.memory_type.then(|| MemoryCaps {
                limits: memory_limits,
                bytes: Some(self.memory),
                sample_bits: Some(self.packing().width),
                pretrigger: true,
                ..MemoryCaps::default()
            }),
            modes: if self.memory_type {
                vec![Mode::OneShot, Mode::Repeat]
            } else {
                vec![Mode::OneShot, Mode::Stream, Mode::Repeat]
            },
            repeats_analog: false,
            // a memory device's in its memory; a stream's one-shot skips to it in what it sends (as DemoNow, the
            // web's: the same kinds either way, so the demo's form has its trigger in both apps)
            external: None,
            triggers: vec!["rise".into(), "fall".into(), "high".into(), "low".into()],
            thresholds: Thresholds::Range {
                min: 0.0,
                max: 5.0,
                step: 0.1,
            },
            reductions: vec![],
            firmware: self
                .firmware
                .iter()
                .map(|f| FirmwareNeed {
                    file: f.clone(),
                    what: "the demo device's firmware".into(),
                    from: "it comes with nothing; any file by that name will do (a test's)".into(),
                    vendor_dirs: vec![],
                })
                .collect(),
            options,
            // (its trigger waited for at the rate asked: "trigger now" takes the samples from where it is)
            extra: if self.memory_type {
                [("force_trigger".to_string(), json!(true))].into_iter().collect()
            } else {
                Map::new()
            },
        }
    }
}

/// Sample `i`'s value: the counter.
#[inline]
fn sample(i: u64) -> u32 {
    i as u32
}

/// What the device sends: the counter, or its buses' scene at the capture's rate.
#[derive(Debug, Clone)]
pub enum Wave {
    Counter,
    Buses(Arc<Scene>),
}

impl Wave {
    pub fn new(o: &Options, rate_hz: u64) -> Wave {
        match o.name.as_str() {
            "buses" => Wave::Buses(Arc::new(Scene::at(rate_hz))),
            _ => Wave::Counter,
        }
    }

    /// Samples [first, first + n) packed in `b` bytes each.
    pub fn bytes(&self, first: u64, n: usize, b: usize) -> Vec<u8> {
        match self {
            Wave::Counter => counter_bytes(first, n, b),
            Wave::Buses(s) => s.bytes(first, n, b),
        }
    }
}

/// Samples [first, first + n) packed in `b` bytes each.
pub fn counter_bytes(first: u64, n: usize, b: usize) -> Vec<u8> {
    let mut out = vec![0u8; n * b];
    match b {
        1 => {
            for (j, o) in out.iter_mut().enumerate() {
                *o = sample(first + j as u64) as u8;
            }
        }
        2 => {
            for (j, o) in out.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                o.copy_from_slice(&(sample(first + j as u64) as u16).to_le_bytes());
            }
        }
        _ => {
            for (j, o) in out.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                o.copy_from_slice(&sample(first + j as u64).to_le_bytes());
            }
        }
    }
    out
}

impl Driver for Demo {
    fn kind(&self) -> &'static str {
        "demo"
    }
    fn about(&self) -> &'static str {
        "a logic analyser with no hardware sending a counter or real buses as packed samples (demo:analog: real buses and a sine as voltages): demo:[counter|buses][?lines=16&type=stream|\
         memory&pace=real|fast&drop=K&stall=MS|drop|backlog:N&fail=K&unplug=K&disk=MBPS&firmware=FILE...]"
    }
    fn list(&self) -> Result<Vec<Found>> {
        // its channels and fastest rate as it opens by default (a list shows them before it is opened)
        let o = Options::default();
        let mut facts = Map::new();
        facts.insert("model".into(), json!("demo counter"));
        facts.insert("channels".into(), json!(o.lines));
        let most = |address: &str| Options::parse(address).ok().and_then(|o| o.caps().max_rate(1, true));
        facts.insert("max_rate_hz".into(), json!(most("counter")));
        let mut buses = facts.clone();
        buses.insert("model".into(), json!("demo buses"));
        buses.insert("max_rate_hz".into(), json!(most("buses")));
        Ok(vec![
            Found {
                source: "demo:counter".into(),
                label: "the demo device (a counter, no hardware)".into(),
                facts,
            },
            Found {
                source: "demo:buses".into(),
                label: "the demo device (UART, I2C and SPI, no hardware)".into(),
                facts: buses,
            },
            crate::demo_volts::found(),
        ])
    }
    fn open(&self, address: &str, how: &Open) -> Result<Box<dyn Device>> {
        // (voltages: a device of its own, the same as the browser's)
        if let Some(d) = crate::demo_volts::open(address) {
            return d;
        }
        let o = Options::parse(address)?;
        let mut firmware = None;
        for need in o.caps().firmware {
            firmware = Some(driver::find_firmware("demo", &need)?);
        }
        Ok(Box::new(DemoDevice {
            o,
            address: address.into(),
            owner: how.owner.clone(),
            firmware,
        }))
    }
}

pub struct DemoDevice {
    o: Options,
    address: String,
    owner: String,
    firmware: Option<PathBuf>,
}

/// A take's parts, losses, what the IN side did, the flow's counts and how many times it held back.
type Taken = (Vec<Part>, Vec<Loss>, Sent, Arc<Flow>, u64);

/// What the device's IN side did.
#[derive(Debug, Default, Clone)]
struct Sent {
    dropped_bytes: u64,
    dropped_chunks: u64,
    /// where the last chunk it dropped began
    last_drop_at: Option<u64>,
    failed_at: Option<u64>,
    held_most: usize,
    /// what the reader took, and how long it read
    read_bytes: u64,
    read_s: f64,
}

impl DemoDevice {
    fn positions(&self, req: &Request) -> Vec<usize> {
        req.channels
            .iter()
            .map(|(_, id)| id[1..].parse::<usize>().expect("checked"))
            .collect()
    }

    /// The stream's flow (`drops`: the chunks the device dropped, which `stall=drop` waits for).
    fn flow(&self, drops: &Arc<AtomicU64>) -> Arc<Flow> {
        let mut shape = Shape::from_env();
        if let Some(m) = self.o.budget_mib {
            shape.budget = m << 20;
        }
        if let Some(d) = self.o.disk_mbps {
            shape.disk_mbps = d;
        }
        let flow = Arc::new(Flow::new(shape));
        let stall = match self.o.stall {
            None => None,
            Some(DemoStall::Ms(ms)) => Some(Stall::For(Duration::from_millis(ms))),
            Some(DemoStall::Drop) => {
                // the device dropped a chunk, or the reader dropped a run (the spool behind it, §91)
                let d = drops.clone();
                Some(Stall::until(move |f| {
                    d.load(Ordering::SeqCst) > 0 || f.dropped_bytes.load(Ordering::Relaxed) > 0
                }))
            }
            Some(DemoStall::Backlog(n)) => Some(Stall::until(move |f| f.backlog() >= n)),
        };
        *flow.stall.lock().expect("stall") = stall;
        flow
    }

    /// The IN side of a device sending `total` bytes (None: until stopped) from sample `first`, as it takes them:
    /// at the rate asked (pace real) through its own buffer, dropping what does not fit; a memory read out waits for
    /// the host instead.
    #[allow(clippy::too_many_arguments)]
    fn send(
        &self,
        wave: &Wave,
        inlet: Inlet,
        first: u64,
        total: Option<u64>,
        bytes_per_s: f64,
        waits: bool,
        drops: Arc<AtomicU64>,
    ) -> Sent {
        let b = self.o.packing().width / 8;
        let chunk = self.o.chunk / b * b;
        let mut buf: VecDeque<Chunk> = VecDeque::new();
        let mut in_buf = 0u64;
        let mut sent = Sent::default();
        let t0 = Instant::now();
        let mut at = 0u64;
        let mut k = 0u64;
        loop {
            if inlet.stopping() || total.is_some_and(|t| at >= t) {
                break;
            }
            let n = match total {
                Some(t) => (t - at).min(chunk as u64) as usize,
                None => chunk,
            };
            if bytes_per_s > 0.0 {
                let due = t0 + Duration::from_secs_f64((at + n as u64) as f64 / bytes_per_s);
                let now = Instant::now();
                if due > now {
                    crate::clock::sleep(due - now);
                }
            }
            let c = Chunk {
                at,
                data: wave.bytes(first + at / b as u64, n / b, b),
            };
            at += n as u64;
            let fail = self.o.fail.is_some_and(|f| k >= f);
            if self.o.drop.contains(&k) {
                sent.dropped_bytes += n as u64;
                sent.dropped_chunks += 1;
                sent.last_drop_at = Some(at - n as u64);
                drops.fetch_add(1, Ordering::SeqCst);
            } else if waits {
                if !inlet.put(c) {
                    break;
                }
            } else if in_buf + n as u64 > self.o.buffer {
                // no room on the device: dropped whole (the next position shows the gap)
                sent.dropped_bytes += n as u64;
                sent.dropped_chunks += 1;
                sent.last_drop_at = Some(at - n as u64);
                drops.fetch_add(1, Ordering::SeqCst);
            } else {
                in_buf += n as u64;
                buf.push_back(c);
            }
            while let Some(c) = buf.pop_front() {
                let len = c.data.len() as u64;
                match inlet.try_put(c) {
                    Ok(()) => in_buf -= len,
                    Err(c) => {
                        buf.push_front(c);
                        break;
                    }
                }
            }
            sent.held_most = sent.held_most.max(buf.len());
            k += 1;
            if fail {
                sent.failed_at = Some(at);
                break;
            }
        }
        // what its buffer still holds, while the host takes it
        while let Some(c) = buf.pop_front() {
            if !inlet.put(c) {
                break;
            }
        }
        sent
    }

    fn base_meta(&self, req: &Request, flow: &Flow, held: u64, sent: &Sent) -> Map<String, Value> {
        let mut meta = Map::new();
        let pc: Map<String, Value> = req.channels.iter().map(|(n, id)| (n.clone(), json!(id))).collect();
        meta.insert("probe_channels".into(), Value::Object(pc));
        let mut probe = self.facts();
        let mut link = Map::new();
        link.insert("flow".into(), flow.report());
        link.insert("held".into(), json!(held));
        link.insert("open_s".into(), json!(0.0));
        link.insert("read_bytes".into(), json!(sent.read_bytes));
        link.insert("read_s".into(), json!((sent.read_s * 1000.0).round() / 1000.0));
        probe.insert("link".into(), Value::Object(link));
        probe.insert(
            "drops".into(),
            json!({"dropped_bytes": sent.dropped_bytes, "dropped_chunks": sent.dropped_chunks,
                   "buffer_chunks_max": sent.held_most}),
        );
        if let Some(v) = req.threshold_v {
            probe.insert("threshold_v".into(), json!(v));
        }
        meta.insert("probe".into(), Value::Object(probe));
        meta
    }

    /// Samples [first, first + samples) taken by streaming them (a stream device's one-shot or repeat segment) or
    /// read out of its memory; in memory.
    fn take(&self, req: &Request, ctl: &Ctl, first: u64, samples: u64) -> Result<Taken> {
        let p = self.o.packing();
        let total = p.bytes(samples);
        let drops = Arc::new(AtomicU64::new(0));
        let flow = self.flow(&drops);
        let (inlet, outlet) = stream::pipe(flow.clone());
        let held = inlet.held.clone();
        let spool = SpoolWorker::start_with(
            Spool::new(
                req.channels.iter().map(|(n, _)| n.clone()).collect(),
                self.positions(req).iter().map(|&k| k as u16).collect(), // the pins: Dk is pin k
                (req.rate_hz, 1),
                Format::Packed {
                    width: p.width,
                    positions: self.positions(req),
                },
                req.on_loss_stop,
                None,
            ),
            flow.clone(),
        );
        // a memory read out, or samples sent as fast as the host takes them: the IN side waits, nothing dropped
        let spool = if self.o.memory_type || !self.o.real_pace {
            spool.waits()
        } else {
            spool
        };
        let (pace, waits, stage) = if self.o.memory_type {
            (self.o.read as f64, true, Stage::Reading)
        } else if self.o.real_pace {
            (req.rate_hz as f64 * (p.width / 8) as f64, false, Stage::Taking)
        } else {
            // as fast as the host takes them: nothing to drop
            (0.0, true, Stage::Taking)
        };
        let me = DemoDevice {
            o: self.o.clone(),
            address: self.address.clone(),
            owner: self.owner.clone(),
            firmware: self.firmware.clone(),
        };
        let wave = Wave::new(&self.o, req.rate_hz);
        let th = std::thread::spawn(move || me.send(&wave, inlet, first, Some(total), pace, waits, drops));
        let until = Until {
            deadline: None,
            of_bytes: Some(total),
            stage,
            on_loss_stop: req.on_loss_stop,
        };
        let got = stream::collect(&outlet, spool, &until, ctl, || None);
        outlet.stop();
        let mut sent = th
            .join()
            .map_err(|_| Error::Runtime("demo: its IN side panicked".into()))?;
        let got = got?;
        sent.read_bytes = got.bytes;
        sent.read_s = got.read_s;
        let mut lost = got.lost;
        if let Some(at) = sent.failed_at {
            lost.push(Loss::new(
                got.parts.len() as i64 - 1,
                format!("the device stopped in error after {at} bytes (fail=)"),
                true,
            ));
        } else if got.end.is_some_and(|e| e < total) && !got.stopped && !lost.iter().any(|l| l.stopped) {
            lost.push(Loss::new(
                got.parts.len() as i64 - 1,
                format!("the last {} bytes did not arrive", total - got.end.unwrap_or(0)),
                true,
            ));
        }
        Ok((got.parts, lost, sent, flow, held.load(Ordering::Relaxed)))
    }

    /// A memory device's wait while it takes the samples into its memory (the trigger found, the samples after it).
    fn fill(&self, req: &Request, ctl: &Ctl, samples: u64) {
        if !self.o.real_pace || req.rate_hz == 0 {
            return;
        }
        let t0 = Instant::now();
        let secs = samples as f64 / req.rate_hz as f64;
        while t0.elapsed().as_secs_f64() < secs && !ctl.stopped() {
            ctl.tell(&Progress {
                stage: Stage::Taking,
                elapsed_s: t0.elapsed().as_secs_f64(),
                bytes: 0,
                of_bytes: None,
                backlog: 0,
                losses: 0,
            });
            crate::clock::sleep(Duration::from_secs_f64(
                (secs - t0.elapsed().as_secs_f64()).clamp(0.0, 0.05),
            ));
        }
    }

    /// A memory device waiting for its trigger (`found`: where it comes, or why it never does), armed at sample
    /// `from`: the trigger's sample once it comes - at the rate asked, with `real_pace`; at once, without - unless the
    /// timeout passes first; or, "trigger now" asked (`Ctl::force_trigger`), the sample it has reached then.
    fn wait_trigger(&self, req: &Request, ctl: &Ctl, from: u64, found: Result<u64>) -> Result<u64> {
        let rate = req.rate_hz.max(1) as f64;
        let due = found.as_ref().ok().map(|&a| a as f64 / rate);
        let late = |e: Result<u64>| match (e, due) {
            (Err(e), _) => Err(e),
            (Ok(at), Some(secs)) => Err(Error::Runtime(format!(
                "demo: no trigger within {} s (it comes at sample {at}, {secs:.3} s in)",
                req.timeout_s
            ))),
            (Ok(_), None) => unreachable!("due from found"),
        };
        if !self.o.real_pace {
            if ctl.take_force() {
                return Ok(from);
            }
            return match due {
                Some(secs) if secs <= req.timeout_s => found,
                _ => late(found),
            };
        }
        let t0 = Instant::now();
        loop {
            let el = t0.elapsed().as_secs_f64();
            if ctl.take_force() {
                return Ok(((el * rate) as u64).max(from));
            }
            if due.is_some_and(|s| el >= s && s <= req.timeout_s) {
                return found;
            }
            if el >= req.timeout_s {
                return late(found);
            }
            if ctl.stopped() {
                return Err(Error::Runtime("demo: stopped while it waited for its trigger".into()));
            }
            ctl.tell(&Progress {
                stage: Stage::Taking,
                elapsed_s: el,
                bytes: 0,
                of_bytes: None,
                backlog: 0,
                losses: 0,
            });
            crate::clock::sleep(Duration::from_millis(10));
        }
    }

    /// Where a memory device's trigger falls: the first sample from `pretrigger` on that meets it (the counter's
    /// line k changes every 2^k samples).
    fn trigger_at(&self, req: &Request, from: u64) -> Result<u64> {
        let Some((name, kind)) = &req.trigger else {
            return Ok(from);
        };
        if let Some((_, id, _)) = req.analog.iter().find(|(n, _, _)| n == name) {
            return self.analog_trigger_at(req, id, kind, from);
        }
        let id = &req.channels.iter().find(|(n, _)| n == name).expect("checked").1;
        let k: u32 = id[1..].parse().expect("checked");
        if let Wave::Buses(s) = Wave::new(&self.o, req.rate_hz) {
            if !["high", "low", "rise", "fall"].contains(&kind.as_str()) {
                return Err(Error::Value(format!("trigger {name}:{kind}")));
            }
            return s.trigger(k, kind, from).ok_or_else(|| {
                Error::Runtime(format!(
                    "demo: the trigger never comes ({id} is not one of its buses' lines)"
                ))
            });
        }
        let level = |i: u64| (sample(i) >> k) & 1;
        // line k is m & 1 from sample m x 2^k on: it rises at odd m, falls at even m
        let period = 1u64 << k;
        let m0 = from.div_ceil(period);
        let odd = |m: u64| if m.is_multiple_of(2) { m + 1 } else { m };
        let even = |m: u64| {
            if m.is_multiple_of(2) && m > 0 {
                m
            } else if m == 0 {
                2
            } else {
                m + 1
            }
        };
        Ok(match kind.as_str() {
            "high" if level(from) == 1 => from,
            "low" if level(from) == 0 => from,
            "high" | "rise" => odd(m0) * period,
            "low" | "fall" => even(m0) * period,
            _ => return Err(Error::Value(format!("trigger {name}:{kind}"))),
        })
    }

    /// Where a trigger on analog line `id` falls: the first logic sample from `from` on at which its sine meets
    /// `kind` at the volts asked.
    fn analog_trigger_at(&self, req: &Request, id: &str, kind: &str, from: u64) -> Result<u64> {
        let k: usize = id[1..].parse().expect("checked");
        let volts = req.trigger_volts.unwrap_or(0.0);
        let arate = req.analog_rate_hz.unwrap_or(req.rate_hz).clamp(1, ANALOG_MAX_HZ);
        // logic sample of analog sample j, and the first analog sample at or after logic sample `from`
        let logic = |j: u64| (j as u128 * req.rate_hz as u128).div_ceil(arate as u128) as u64;
        let j0 = (from as u128 * arate as u128 / req.rate_hz.max(1) as u128) as u64;
        let v = |j: u64| analog_volts(analog_raw(k, j));
        // a sine: within a period, or never
        for j in j0..j0 + 2 * SINE_PERIOD {
            let before = if j > 0 { v(j - 1) } else { v(j) };
            let hit = match kind {
                "high" => v(j) >= volts,
                "low" => v(j) <= volts,
                "rise" => before < volts && v(j) >= volts,
                "fall" => before > volts && v(j) <= volts,
                _ => return Err(Error::Value(format!("trigger {kind}"))),
            };
            if hit && logic(j) >= from {
                return Ok(logic(j));
            }
        }
        Err(Error::Runtime(format!(
            "demo: the trigger never comes ({id} stays from 0 to 3.3 V, not {kind} at {volts} V)"
        )))
    }

    fn oneshot(&self, req: &Request, ctl: &Ctl) -> Result<Acquired> {
        let pre = req.pretrigger.unwrap_or(0);
        // arm_now: the trigger looked for from the first sample (fewer may come before it)
        let from = if req.arm_now { 0 } else { pre };
        let found = self.trigger_at(req, from);
        let at = if req.trigger.is_some() && self.o.memory_type {
            self.wait_trigger(req, ctl, from, found)?
        } else {
            found?
        };
        let first = at - pre.min(at);
        if self.o.memory_type {
            self.fill(req, ctl, req.samples);
        }
        let (parts, lost, sent, flow, held) = self.take(req, ctl, first, req.samples)?;
        if parts.is_empty() {
            return Err(Error::Runtime("demo: the capture brought no data".into()));
        }
        let mut meta = self.base_meta(req, &flow, held, &sent);
        if req.trigger.is_some() {
            meta.insert("trigger_sample".into(), json!(at - first));
        }
        // the counter's value at the capture's first sample (a test's check)
        meta.insert("counter_start".into(), json!(first));
        if lost.is_empty() && parts.len() == 1 {
            let p = &parts[0];
            return Ok(Acquired {
                tick_hz: (req.rate_hz, 1),
                channels: p.channels.clone(),
                meta,
                parts: None,
                lost,
                layout: "timeline".into(),
                temp_dir: None,
                samples: p.samples,
            });
        }
        Ok(Acquired {
            tick_hz: (req.rate_hz, 1),
            channels: parts[0].channels.clone(),
            meta,
            parts: Some(parts),
            lost,
            layout: "timeline".into(),
            temp_dir: None,
            samples: None,
        })
    }

    /// `segments` acquisitions one after another on a timeline, each `samples` long, a re-arming gap as long between
    /// them (a memory device: all kept, then read out).
    fn repeat(&self, req: &Request, ctl: &Ctl) -> Result<Acquired> {
        let n = req.segments.unwrap_or(1);
        let mut parts = vec![];
        let mut lost = vec![];
        let mut last = None;
        for s in 0..n {
            if ctl.stopped() {
                break;
            }
            let first = s * 2 * req.samples;
            let (ps, ls, sent, flow, held) = self.take(req, ctl, first, req.samples)?;
            let base = parts.len() as i64;
            for mut p in ps {
                p.tick0 = Some(first as i64 + p.tick0.unwrap_or(0));
                parts.push(p);
            }
            for mut l in ls {
                l.after_part += base;
                lost.push(l);
            }
            last = Some((sent, flow, held));
            if req.on_loss_stop && !lost.is_empty() {
                break;
            }
        }
        let (sent, flow, held) = last.ok_or_else(|| Error::Runtime("demo: stopped before any segment".into()))?;
        if parts.is_empty() {
            return Err(Error::Runtime("demo: the capture brought no data".into()));
        }
        let meta = self.base_meta(req, &flow, held, &sent);
        Ok(Acquired {
            tick_hz: (req.rate_hz, 1),
            channels: parts[0].channels.clone(),
            meta,
            parts: Some(parts),
            lost,
            layout: "timeline".into(),
            temp_dir: None,
            samples: None,
        })
    }

    fn stream(&self, req: &Request, ctl: &Ctl) -> Result<Acquired> {
        let p = self.o.packing();
        // a tally keeps nothing on disk
        if req.keep == Keep::Losses {
            return self.stream_into(req, ctl, &p, None);
        }
        let base = req.spool_dir.clone().unwrap_or_else(std::env::temp_dir);
        let dir = stream::temp_dir(&base, ".wireskein-demo-stream-")?;
        let out = self.stream_into(req, ctl, &p, Some(&dir));
        if out.is_err() {
            let _ = std::fs::remove_dir_all(&dir);
        }
        out
    }

    fn stream_into(&self, req: &Request, ctl: &Ctl, p: &Packing, dir: Option<&std::path::Path>) -> Result<Acquired> {
        let drops = Arc::new(AtomicU64::new(0));
        let flow = self.flow(&drops);
        let (inlet, outlet) = stream::pipe(flow.clone());
        let held = inlet.held.clone();
        let names: Vec<String> = req.channels.iter().map(|(n, _)| n.clone()).collect();
        let spool = match dir {
            None => Taker::Tally(Tally::new(names, Some(p.width), req.on_loss_stop)),
            Some(dir) => Taker::Spool(
                SpoolWorker::start_with(
                    Spool::new(
                        names,
                        self.positions(req).iter().map(|&k| k as u16).collect(),
                        (req.rate_hz, 1),
                        Format::Packed {
                            width: p.width,
                            positions: self.positions(req),
                        },
                        req.on_loss_stop,
                        Some(dir),
                    ),
                    flow.clone(),
                )
                // sent as fast as the host takes them: the IN side waits, nothing dropped
                .waits_if(!self.o.real_pace),
            ),
        };
        let bps = req.rate_hz as f64 * (p.width / 8) as f64;
        let duration = req.duration_s.unwrap_or(0.0);
        // pace fast: as many bytes as the duration holds, as fast as they are taken
        let (total, pace) = if self.o.real_pace {
            (None, bps)
        } else {
            (Some(p.bytes((duration * req.rate_hz as f64) as u64)), 0.0)
        };
        let me = DemoDevice {
            o: self.o.clone(),
            address: self.address.clone(),
            owner: self.owner.clone(),
            firmware: self.firmware.clone(),
        };
        let waits = !self.o.real_pace;
        let of_bytes = p.bytes((duration * req.rate_hz as f64) as u64);
        let wave = Wave::new(&self.o, req.rate_hz);
        let th = std::thread::spawn(move || me.send(&wave, inlet, 0, total, pace, waits, drops));
        let until = Until {
            deadline: self
                .o
                .real_pace
                .then(|| Instant::now() + Duration::from_secs_f64(duration)),
            of_bytes: req.duration().map(|_| of_bytes),
            stage: Stage::Taking,
            on_loss_stop: req.on_loss_stop,
        };
        let got = stream::collect(&outlet, spool, &until, ctl, || None);
        outlet.stop();
        let mut sent = th
            .join()
            .map_err(|_| Error::Runtime("demo: its IN side panicked".into()))?;
        let got = got?;
        sent.read_bytes = got.bytes;
        sent.read_s = got.read_s;
        let mut lost = got.lost;
        let tallied = got.tally.is_some();
        if got.parts.is_empty() && !(tallied && got.bytes > 0) {
            return Err(Error::Runtime(format!(
                "the stream brought no data{}",
                if lost.is_empty() {
                    ""
                } else {
                    " (the device dropped it all)"
                }
            )));
        }
        // the last part (a tally's last stretch), and where the stream got to in ticks (a tally's losses say it)
        let last = match &got.tally {
            Some(t) => t["stretches"].as_i64().unwrap_or(0) - 1,
            None => got.parts.len() as i64 - 1,
        };
        let end_tick = got
            .end
            .filter(|_| tallied)
            .map(|e| (e * 8 / p.width.max(1) as u64) as i64);
        if let Some(at) = sent.failed_at {
            let mut l = Loss::new(
                last,
                format!("the device stopped in error after {at} bytes (fail=)"),
                true,
            );
            l.at_tick = end_tick;
            lost.push(l);
        } else if let Some(at) = sent
            .last_drop_at
            .filter(|a| *a < of_bytes && *a >= got.end.unwrap_or(0))
        {
            // dropped in the stream's time after the last chunk that came: no later position shows it
            let mut l = Loss::new(
                last,
                format!("the device dropped the stream's tail from byte {at} (no room to send)"),
                req.on_loss_stop,
            );
            l.at_tick = end_tick;
            lost.push(l);
        }
        let mut meta = self.base_meta(req, &flow, held.load(Ordering::Relaxed), &sent);
        meta.insert(
            "stream".into(),
            json!({"duration_s": req.duration(), "on_loss": if req.on_loss_stop { "stop" } else { "continue" },
                   "frames": got.chunks, "bytes": got.bytes, "read_s": (got.read_s * 1000.0).round() / 1000.0,
                   "stopped": got.stopped, "keep": req.keep.name()}),
        );
        if self.o.unplug && sent.failed_at.is_some() {
            meta.insert("ended_by".into(), json!("link"));
        }
        if let Some(t) = got.tally {
            meta.insert("tally".into(), t);
        }
        Ok(Acquired {
            tick_hz: (req.rate_hz, 1),
            channels: got.parts.first().map(|p| p.channels.clone()).unwrap_or_default(),
            meta,
            parts: Some(got.parts),
            lost,
            layout: "timeline".into(),
            temp_dir: dir.map(|d| d.to_path_buf()),
            samples: None,
        })
    }
}

impl Device for DemoDevice {
    fn facts(&self) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert("kind".into(), json!("demo"));
        m.insert("model".into(), json!(format!("demo {}", self.o.name)));
        m.insert("address".into(), json!(format!("demo:{}", self.address)));
        m.insert("lines".into(), json!(self.o.lines));
        m.insert(
            "type".into(),
            json!(if self.o.memory_type { "memory" } else { "stream" }),
        );
        if let Some(f) = &self.firmware {
            m.insert(
                "firmware".into(),
                json!(f.file_name().map(|n| n.to_string_lossy().to_string())),
            );
        }
        m
    }
    fn hold(&self) -> Hold {
        Hold::None
    }
    fn caps(&mut self) -> Result<Caps> {
        Ok(self.o.caps())
    }
    fn capture(&mut self, req: &Request, ctl: &Ctl) -> Result<Acquired> {
        self.o.caps().check(req)?;
        if req.rate_hz == 0 {
            return Err(Error::Value("demo: a rate is needed".into()));
        }
        let mut a = match req.mode {
            Mode::OneShot => self.oneshot(req, ctl)?,
            Mode::Repeat => self.repeat(req, ctl)?,
            Mode::Stream => self.stream(req, ctl)?,
        };
        if !req.analog.is_empty() {
            self.add_analog(req, &mut a);
        }
        Ok(a)
    }
    fn close(self: Box<Self>) -> Result<()> {
        Ok(())
    }
}

impl DemoDevice {
    /// The analog lines asked for, beside the first part's logic lines: from its tick 0, at their rate, as many
    /// samples as asked or as the logic lines last (the counter's first sample is the sine's first too).
    fn add_analog(&self, req: &Request, a: &mut Acquired) {
        use crate::parts::{AnalogChan, Chan};
        use crate::ratio::Ratio;
        let arate = req.analog_rate_hz.unwrap_or(req.rate_hz).clamp(1, ANALOG_MAX_HZ);
        let first = a.meta.get("counter_start").and_then(|v| v.as_u64()).unwrap_or(0);
        let logic = match &a.parts {
            Some(p) => p.first().and_then(|p| p.samples).unwrap_or(0),
            None => a.samples.unwrap_or(req.samples),
        };
        let n = req
            .analog_samples
            .unwrap_or((logic as u128 * arate as u128 / req.rate_hz.max(1) as u128) as u64)
            .max(1);
        let j0 = (first as u128 * arate as u128 / req.rate_hz.max(1) as u128) as u64;
        let chans: Vec<Chan> = req
            .analog
            .iter()
            .map(|(name, id, _)| {
                let k: usize = id[1..].parse().expect("checked");
                let data = (0..n).flat_map(|j| analog_raw(k, j0 + j).to_le_bytes()).collect();
                let mut acq = Map::new();
                acq.insert("pin".into(), json!(id));
                Chan::Analog(Box::new(AnalogChan {
                    name: name.clone(),
                    data,
                    n,
                    rate: Ratio::int(arate as i128),
                    t0: Ratio::int(0),
                    width: 16,
                    value_bits: Some(12),
                    zero: Some(0),
                    scale_nv: Some(ANALOG_SCALE_NV),
                    unit: "V",
                    float: false,
                    acquisition: acq,
                }))
            })
            .collect();
        match a.parts.as_mut().and_then(|p| p.first_mut()) {
            Some(p) => p.channels.extend(chans),
            None => a.channels.extend(chans),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packed::bit;
    use crate::parts::{Chan, Data};
    use crate::source::Registry;
    use std::sync::Mutex;

    fn reg() -> Registry {
        Registry::new().with(Box::new(Demo))
    }

    fn req(lines: &[usize], rate: u64, samples: u64) -> Request {
        Request::new(
            lines.iter().map(|k| (format!("L{k}"), format!("D{k}"))).collect(),
            rate,
            samples,
        )
    }

    fn cap(source: &str, r: &Request) -> Result<Acquired> {
        reg().capture(source, r, &Open::new("test"), &Ctl::new())
    }

    /// Every part's lines are the counter's bits from its tick0 on (line Dk: bit k of the sample's index).
    fn check_counter(a: &Acquired, lines: &[usize]) -> u64 {
        let mut total = 0;
        let start = a.meta.get("counter_start").and_then(|v| v.as_u64()).unwrap_or(0);
        for p in a.all_parts() {
            let t0 = start + p.tick0.unwrap_or(0) as u64;
            for (c, &k) in p.channels.iter().zip(lines) {
                let Chan::Bits { data, n, .. } = c else { panic!("bits") };
                let bytes = match data {
                    Data::Mem(b) => b.clone(),
                    d => d.bytes().unwrap(),
                };
                for i in 0..*n as usize {
                    let want = ((t0 + i as u64) >> k) as u8 & 1;
                    assert_eq!(bit(&bytes, i), want, "line D{k} at {}", t0 + i as u64);
                }
            }
            total += p.channels[0].end();
        }
        total
    }

    fn drops(a: &Acquired) -> u64 {
        a.meta["probe"]["drops"]["dropped_bytes"].as_u64().unwrap()
    }

    #[test]
    fn a_one_shot_is_the_counter_in_every_packing() {
        for (n, lines) in [(8usize, vec![0, 7, 3]), (16, vec![15, 0, 9]), (32, vec![31, 16, 2])] {
            let r = req(&lines, 1_000_000, 100_003);
            let a = cap(&format!("demo:counter?lines={n}&pace=fast&chunk=4096"), &r).unwrap();
            assert!(a.lost.is_empty() && a.parts.is_none());
            assert_eq!(check_counter(&a, &lines), 100_003);
            assert_eq!(a.meta["probe"]["type"], "stream");
        }
    }

    #[test]
    fn a_memory_device_keeps_then_is_read_out_with_its_trigger_and_pretrigger() {
        let heard = Arc::new(Mutex::new(vec![]));
        let h = heard.clone();
        let ctl = Ctl::new().hearing(move |p| h.lock().unwrap().push(p.stage));
        let mut r = req(&[4, 0], 1_000_000, 50_000);
        r.trigger = Some(("L4".into(), "fall".into()));
        r.pretrigger = Some(10);
        let a = reg()
            .capture(
                "demo:?type=memory&lines=8&read=20M&chunk=8192",
                &r,
                &Open::new("t"),
                &ctl,
            )
            .unwrap();
        assert!(a.lost.is_empty());
        assert_eq!(a.meta["trigger_sample"], 10);
        check_counter(&a, &[4, 0]);
        // sample 10 is the trigger's: D4 falls there (from 1 to 0)
        let Chan::Bits { data: Data::Mem(b), .. } = &a.channels[0] else {
            panic!()
        };
        assert_eq!((bit(b, 9), bit(b, 10)), (1, 0));
        let stages = heard.lock().unwrap().clone();
        assert!(
            stages.contains(&Stage::Taking) && stages.contains(&Stage::Reading),
            "{stages:?}"
        );
        // what a memory device cannot do
        let mut s = req(&[0], 1_000_000, 0);
        s.mode = Mode::Stream;
        s.duration_s = Some(1.0);
        let e = cap("demo:?type=memory", &s).unwrap_err();
        assert!(e.to_string().contains("mode stream"), "{e}");
        let big = req(&[0], 1_000_000, 70_000_000);
        let e = cap("demo:?type=memory&lines=8", &big).unwrap_err();
        assert!(e.to_string().contains("keeps 67108864 at most"), "{e}");
    }

    #[test]
    fn caps_say_both_shapes_and_their_limits() {
        let mut d = Demo.open("?lines=16", &Open::new("t")).unwrap();
        let c = d.caps().unwrap();
        assert_eq!(c.max_rate(16, true), Some(200_000_000));
        assert!(c.memory.is_none() && c.firmware.is_empty());
        let mut d = Demo.open("?lines=32&link=400M", &Open::new("t")).unwrap();
        assert_eq!(d.caps().unwrap().max_rate(3, true), Some(100_000_000)); // 4 bytes a sample
        let e = cap("demo:?lines=32", &req(&[0], 150_000_000, 10)).unwrap_err();
        assert!(e.to_string().ends_with("takes 100000000 Hz at most"), "{e}");
        let mut d = Demo.open("?type=memory&memory=1M&lines=16", &Open::new("t")).unwrap();
        let c = d.caps().unwrap();
        assert_eq!(c.memory.as_ref().unwrap().samples_for(16), Some(500_000));
        assert!(c.to_json()["memory"]["pretrigger"].as_bool().unwrap());
        let e = cap("demo:?lines=4", &req(&[5], 1000, 10)).unwrap_err();
        assert!(e.to_string().contains("no such line"), "{e}");
    }

    #[test]
    fn a_firmware_not_there_says_where_it_looked_and_one_there_is_used() {
        let dir = std::env::temp_dir().join(format!("wsk-demo-fw-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // SAFETY: the only test reading this variable
        unsafe { std::env::set_var("WIRESKEIN_FIRMWARE_DEMO", &dir) };
        let Err(e) = Demo.open("?firmware=demo-fpga.bin", &Open::new("t")) else {
            panic!()
        };
        let text = e.to_string();
        assert!(matches!(e, Error::NotFound(_)), "{text}");
        assert!(
            text.contains("demo-fpga.bin") && text.contains(&dir.display().to_string()),
            "{text}"
        );
        assert!(text.contains("WIRESKEIN_FIRMWARE_DEMO"), "{text}");
        std::fs::write(dir.join("demo-fpga.bin"), b"x").unwrap();
        let d = Demo.open("?firmware=demo-fpga.bin", &Open::new("t")).unwrap();
        assert_eq!(d.facts()["firmware"], "demo-fpga.bin");
        unsafe { std::env::remove_var("WIRESKEIN_FIRMWARE_DEMO") };
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_dropped_chunk_is_a_loss_stop_or_continue() {
        let r = req(&[0, 5], 1_000_000, 64 * 1024);
        let mut stop = r.clone();
        stop.on_loss_stop = true;
        let a = cap("demo:?lines=8&pace=fast&chunk=4096&drop=3", &stop).unwrap();
        assert_eq!(a.lost.len(), 1);
        assert!(a.lost[0].stopped);
        assert_eq!(check_counter(&a, &[0, 5]), 3 * 4096);
        let mut go = r;
        go.on_loss_stop = false;
        let a = cap("demo:?lines=8&pace=fast&chunk=4096&drop=3,7", &go).unwrap();
        assert_eq!(a.lost.len(), 2);
        assert!(a.lost.iter().all(|l| !l.stopped));
        assert_eq!(a.lost[0].ticks, Some(4096));
        let parts = a.parts.as_ref().unwrap();
        assert_eq!(parts.len(), 3);
        assert_eq!(parts[1].tick0, Some(4 * 4096));
        assert_eq!(check_counter(&a, &[0, 5]), 64 * 1024 - 2 * 4096);
        assert_eq!(drops(&a), 2 * 4096);
    }

    #[test]
    fn a_device_that_stops_in_error_keeps_what_came() {
        let mut r = req(&[1], 1_000_000, 64 * 1024);
        r.on_loss_stop = false;
        let a = cap("demo:?lines=8&pace=fast&chunk=4096&fail=4", &r).unwrap();
        assert_eq!(a.lost.len(), 1);
        assert!(a.lost[0].stopped && a.lost[0].reason.contains("stopped in error"));
        assert_eq!(check_counter(&a, &[1]), 5 * 4096);
    }

    fn stream_req(lines: &[usize], rate: u64, secs: f64, dir: &std::path::Path) -> Request {
        let mut r = req(lines, rate, 0);
        r.mode = Mode::Stream;
        r.duration_s = Some(secs);
        r.on_loss_stop = false;
        r.spool_dir = Some(dir.to_path_buf());
        r
    }

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("wsk-demo-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_stalled_spool_does_not_stop_the_in_side() {
        // 8 MB/s for 1.5 s; the spool's first job held until 4 MiB waited behind it (not a time: on a busy host a
        // time's stall may have held little): within the budget nothing is dropped
        let dir = scratch("stall");
        let r = stream_req(&[0, 3, 7], 8_000_000, 1.5, &dir);
        let a = cap("demo:?lines=8&stall=backlog:4194304&budget=64", &r).unwrap();
        assert!(a.lost.is_empty(), "{:?}", a.lost);
        assert_eq!(drops(&a), 0);
        assert_eq!(a.meta["probe"]["link"]["held"], 0);
        let flow = &a.meta["probe"]["link"]["flow"];
        assert!(flow["backlog_max"].as_u64().unwrap() >= 4 << 20, "{flow}");
        // everything that came is kept (how much came in the stream's 1.5 s is the host's: a device thread that got
        // no CPU for a while sent less), and at least what the stall held back
        let n = check_counter(&a, &[0, 3, 7]);
        assert_eq!(n, a.meta["stream"]["bytes"].as_u64().unwrap());
        assert!(n >= 4 << 20, "{n}");
        // written out and read back: the counter's changes
        let out = dir.join("s.wireskein");
        crate::save::save(&a, &out, &Map::new()).unwrap();
        let back = wireskein_io::read(&out).unwrap();
        let l = &back.parts[0].lines[1];
        assert_eq!(l.name, "L3");
        assert_eq!(&l.edges[..3], &[8, 16, 24]);
        assert!(a.temp_dir.as_ref().is_none_or(|d| !d.exists()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_stall_past_the_budget_is_a_loss_and_memory_stays_bounded() {
        // the spool's first job held until the device dropped a chunk (not a time: a time's stall that began late,
        // on a busy host, let the device drop only the stream's tail, or nothing); one-shot and stream
        let dir = scratch("past");
        let mut one = req(&[2], 8_000_000, 16_000_000);
        one.on_loss_stop = false;
        for r in [stream_req(&[2], 8_000_000, 2.0, &dir), one] {
            let a = cap("demo:?lines=8&stall=drop&budget=2&buffer=1M", &r).unwrap();
            assert!(!a.lost.is_empty(), "{:?}", r.mode);
            // the reader dropped what the stalled spool could not take (a loss on the host, §91), and went on reading
            let flow = &a.meta["probe"]["link"]["flow"];
            assert!(flow["dropped_bytes"].as_u64().unwrap_or(0) > 0, "{flow}");
            assert!(a.lost.iter().any(|l| l.reason.contains("host dropped")), "{:?}", a.lost);
            assert!(flow["backlog_max"].as_u64().unwrap() <= 3 << 20);
            // what was kept is right where it was put
            check_counter(&a, &[2]);
            if let Some(d) = &a.temp_dir {
                let _ = std::fs::remove_dir_all(d);
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A disk slower than the stream (`disk=`, the spool's writes paced at 3 MB/s against a stream of 12 MB/s): the
    /// reader never waits for it - the IN side never held back, the device dropped nothing, every byte the device
    /// sent was read in the stream's time - and what the spool could not take was dropped on the host, each stretch
    /// a loss saying so, the tail too; what was kept is right where it was put, and no file is left behind (§91).
    #[test]
    fn a_slow_disk_is_a_loss_on_the_host_and_the_reader_goes_on() {
        let dir = scratch("slowdisk");
        let r = stream_req(&[0, 5], 12_000_000, 1.5, &dir);
        let a = cap("demo:?lines=8&disk=3&budget=4&buffer=64M", &r).unwrap();
        let link = &a.meta["probe"]["link"];
        assert_eq!(link["held"], 0, "{link}");
        assert_eq!(drops(&a), 0);
        let flow = &link["flow"];
        let dropped = flow["dropped_bytes"].as_u64().unwrap_or(0);
        assert!(dropped > 0, "{flow}");
        assert!(flow["backlog_max"].as_u64().unwrap() <= 4 << 20, "{flow}");
        assert!(!a.lost.is_empty());
        assert!(a.lost.iter().all(|l| l.reason.contains("host dropped")), "{:?}", a.lost);
        // what was read: the spool's and the losses' ticks together (one byte a sample)
        let read = a.meta["stream"]["bytes"].as_u64().unwrap();
        let kept = check_counter(&a, &[0, 5]);
        let lost: i64 = a.lost.iter().map(|l| l.ticks.unwrap_or(0)).sum();
        assert_eq!(kept + lost as u64, read, "{:?}", a.lost);
        assert_eq!(lost as u64, dropped);
        if let Some(d) = &a.temp_dir {
            let _ = std::fs::remove_dir_all(d);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A stream tallied (`Keep::Losses`): nothing on disk, its losses each with where it began and how long, the
    /// same losses a recording of it holds.
    #[test]
    fn a_tallied_stream_keeps_nothing_and_says_its_losses() {
        let dir = scratch("tally");
        let mut r = stream_req(&[0], 1_000_000, 0.3, &dir);
        r.keep = Keep::Losses;
        let a = cap("demo:?lines=8&pace=fast&chunk=4096&drop=3,7", &r).unwrap();
        assert!(crate::tally::is_tally(&a));
        assert!(a.temp_dir.is_none());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0, "nothing on disk");
        assert_eq!(a.lost.len(), 2);
        assert_eq!(
            (a.lost[0].after_part, a.lost[0].at_tick, a.lost[0].ticks),
            (0, Some(3 * 4096), Some(4096))
        );
        assert_eq!(
            (a.lost[1].after_part, a.lost[1].at_tick, a.lost[1].ticks),
            (1, Some(7 * 4096), Some(4096))
        );
        let t = &a.meta["tally"];
        assert_eq!(t["stretches"], 3);
        assert_eq!(t["ticks"], a.meta["stream"]["bytes"]);
        // a recording of the same stream: the same losses
        r.keep = Keep::All;
        let b = cap("demo:?lines=8&pace=fast&chunk=4096&drop=3,7", &r).unwrap();
        let strip = |l: &[Loss]| {
            l.iter()
                .map(|x| (x.after_part, x.ticks, x.reason.clone()))
                .collect::<Vec<_>>()
        };
        assert_eq!(strip(&a.lost), strip(&b.lost));
        b.discard();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_stall_is_a_time_or_an_event() {
        let o = |a: &str| Options::parse(a).unwrap().stall;
        assert_eq!(o("?stall=800"), Some(DemoStall::Ms(800)));
        assert_eq!(o("?stall=drop"), Some(DemoStall::Drop));
        assert_eq!(o("?stall=backlog:4M"), Some(DemoStall::Backlog(4_000_000)));
        let e = Options::parse("?stall=later").unwrap_err().to_string();
        assert!(e.contains("MS, drop or backlog:BYTES"), "{e}");
    }

    #[test]
    fn a_stream_stopped_by_its_caller_ends_complete() {
        let dir = scratch("stop");
        let r = stream_req(&[0], 1_000_000, 30.0, &dir);
        let ctl = Ctl::new();
        let c2 = ctl.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            c2.stop();
        });
        let t = Instant::now();
        let a = reg().capture("demo:?lines=8", &r, &Open::new("t"), &ctl).unwrap();
        assert!(t.elapsed() < Duration::from_secs(10));
        assert!(a.lost.is_empty());
        assert_eq!(a.meta["stream"]["stopped"], true);
        check_counter(&a, &[0]);
        if let Some(d) = &a.temp_dir {
            let _ = std::fs::remove_dir_all(d);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_repeat_is_parts_on_a_timeline() {
        let mut r = req(&[0, 9], 1_000_000, 5000);
        r.mode = Mode::Repeat;
        r.segments = Some(3);
        for src in ["demo:?pace=fast", "demo:?type=memory"] {
            let a = cap(src, &r).unwrap();
            let parts = a.parts.as_ref().unwrap();
            assert_eq!(
                parts.iter().map(|p| p.tick0.unwrap()).collect::<Vec<_>>(),
                [0, 10_000, 20_000]
            );
            check_counter(&a, &[0, 9]);
        }
    }

    #[test]
    fn a_source_names_its_kind() {
        let e = reg()
            .capture("nope:x", &req(&[0], 1, 1), &Open::new("t"), &Ctl::new())
            .unwrap_err();
        assert_eq!(e.to_string(), "unknown source 'nope' (known: demo)");
        assert!(crate::source::split("oep").is_err());
        assert_eq!(
            crate::source::split("oep:oep://ab?via=tcp:h:1").unwrap(),
            ("oep", "oep://ab?via=tcp:h:1")
        );
        assert_eq!(reg().list(None).unwrap().0[0].source, "demo:counter");
    }

    #[test]
    fn its_buses_are_sent_as_their_scene_says_with_a_trigger_on_one() {
        let lines = [0, 3, 6, 9];
        let check = |a: &Acquired, rate: u64| {
            let s = Scene::at(rate);
            let start = a.meta["counter_start"].as_u64().unwrap();
            for p in a.all_parts() {
                for (c, &k) in p.channels.iter().zip(&lines) {
                    let Chan::Bits {
                        data: Data::Mem(b), n, ..
                    } = c
                    else {
                        panic!("bits in memory")
                    };
                    for i in 0..*n {
                        assert_eq!(bit(b, i as usize) as u32, s.value(start + i) >> k & 1, "D{k} at {i}");
                    }
                }
            }
        };
        let r = req(&lines, 2_000_000, 25_000);
        let a = cap("demo:buses?pace=fast&chunk=4096", &r).unwrap();
        check(&a, 2_000_000);
        // a memory device's trigger on CS (D6) falling: at 3 ms of a period
        let mut r = req(&lines, 1_000_000, 4000);
        r.trigger = Some(("L6".into(), "fall".into()));
        r.pretrigger = Some(100);
        let a = cap("demo:buses?type=memory&pace=fast", &r).unwrap();
        assert_eq!(a.meta["trigger_sample"], 100);
        assert_eq!(a.meta["counter_start"], 2900);
        check(&a, 1_000_000);
        // a streaming device's one-shot too (the desktop's demo:buses, as the web's DemoNow): it starts where its
        // trigger comes (no pretrigger: none kept before it)
        let mut rs = r.clone();
        rs.pretrigger = None;
        assert_eq!(
            Demo.open("buses", &Open::new("t")).unwrap().caps().unwrap().triggers,
            ["rise", "fall", "high", "low"]
        );
        let a = cap("demo:buses?pace=fast", &rs).unwrap();
        assert_eq!(a.meta["trigger_sample"], 0);
        assert_eq!(a.meta["counter_start"], 3000);
        check(&a, 1_000_000);
        r.trigger = Some(("L9".into(), "rise".into()));
        let e = cap("demo:buses?type=memory&pace=fast", &r).unwrap_err();
        assert!(e.to_string().contains("not one of its buses' lines"), "{e}");
        assert!(cap("demo:busy", &r).is_err());
    }

    /// Every `Live` a watcher was given, in order (run, its spans), checked against the capture's parts: the spans of
    /// a part follow on from its first sample to its last, a line's changes told one by one are the part's own, and
    /// one told in bins has in each bin the part's changes and levels.
    fn check_live(lives: &[crate::live::Live], a: &Acquired) {
        use crate::live::Changes;
        let parts = a.all_parts();
        assert!(lives.last().is_some_and(|l| l.last), "the take's last Live");
        assert!(lives.iter().all(|l| l.missed == 0));
        let spans: Vec<_> = lives.iter().flat_map(|l| l.spans.iter()).collect();
        assert_eq!(spans.last().unwrap().part + 1, parts.len(), "every part told");
        for (k, p) in parts.iter().enumerate() {
            let mine: Vec<_> = spans.iter().filter(|s| s.part == k).collect();
            let mut at = 0;
            for s in &mine {
                assert_eq!((s.first, s.tick0), (at, p.tick0.unwrap_or(0)), "part {k}");
                at += s.samples;
            }
            assert_eq!(at, p.channels[0].end(), "part {k}: all its samples");
            for (c, ch) in p.channels.iter().enumerate() {
                let Chan::Bits { data, n, .. } = ch else { panic!("bits") };
                let bits = data.bytes().unwrap();
                let (first, edges) = crate::packed::changes(&bits, *n as usize, 1, 0);
                let edges: Vec<u64> = edges.into_iter().map(|e| e as u64).collect();
                let level = |i: u64| first ^ (edges.partition_point(|&e| e <= i) & 1) as u8;
                let within =
                    |a: u64, b: u64| &edges[edges.partition_point(|&e| e < a)..edges.partition_point(|&e| e < b)];
                let mut told = vec![];
                for s in &mine {
                    let l = &s.lines[c];
                    assert_eq!(l.name, ch.name());
                    let want = if s.first == 0 { first } else { level(s.first - 1) };
                    assert_eq!(l.before, want, "part {k} line {c} at {}", s.first);
                    let (a0, a1) = (s.first, s.first + s.samples);
                    match &l.changes {
                        Changes::Edges(e) => told.extend_from_slice(e),
                        Changes::Bins {
                            shift,
                            first: j0,
                            count,
                            ends,
                        } => {
                            for (i, (&cnt, &e)) in count.iter().zip(ends).enumerate() {
                                let j = j0 + i as u64;
                                let (b0, b1) = ((j << shift).max(a0), ((j + 1) << shift).min(a1));
                                let n = within(b0, b1).len() as u32;
                                assert_eq!(cnt, n, "part {k} line {c} bin {j}");
                                let before = if b0 == 0 { first } else { level(b0 - 1) };
                                assert_eq!(e, before | (level(b1 - 1) << 1), "part {k} line {c} bin {j}");
                            }
                            told.extend_from_slice(within(a0, a1));
                        }
                        Changes::Unknown => panic!("a raw line"),
                    }
                }
                assert_eq!(told, edges, "part {k} line {c}: its changes");
            }
        }
    }

    fn watched() -> (Ctl, Arc<Mutex<Vec<crate::live::Live>>>) {
        let got = Arc::new(Mutex::new(vec![]));
        let g = got.clone();
        (Ctl::new().watching(move |l| g.lock().unwrap().push(l.clone())), got)
    }

    #[test]
    fn a_watcher_is_told_every_change_the_capture_keeps() {
        // a one-shot in memory with nothing lost; D0 changes at every sample (bins), D8 and D11 seldom (one by one)
        let lines = [0, 8, 11];
        let (ctl, got) = watched();
        let r = req(&lines, 1_000_000, 1_000_003);
        let a = reg()
            .capture("demo:?lines=16&pace=fast&chunk=65536", &r, &Open::new("t"), &ctl)
            .unwrap();
        assert!(a.lost.is_empty());
        let lives = got.lock().unwrap().clone();
        check_live(&lives, &a);
        let d8 = lives.iter().flat_map(|l| &l.spans).map(|s| &s.lines[1].changes);
        assert!(d8.clone().all(|c| matches!(c, crate::live::Changes::Edges(_))));
        assert!(
            lives
                .iter()
                .flat_map(|l| &l.spans)
                .any(|s| matches!(s.lines[0].changes, crate::live::Changes::Bins { .. }))
        );
        // a stream to disk that loses chunks 3 and 7 and goes on: three parts, each told as it is kept
        let dir = scratch("live");
        let (ctl, got) = watched();
        let r = stream_req(&lines, 1_000_000, 0.6, &dir);
        let a = reg()
            .capture(
                "demo:?lines=16&pace=fast&chunk=65536&drop=3,7",
                &r,
                &Open::new("t"),
                &ctl,
            )
            .unwrap();
        assert_eq!(a.lost.len(), 2);
        assert_eq!(a.all_parts().len(), 3);
        check_live(&got.lock().unwrap(), &a);
        // a repeat: a take each, in order
        let (ctl, got) = watched();
        let mut r = req(&lines, 1_000_000, 5000);
        r.mode = Mode::Repeat;
        r.segments = Some(3);
        reg().capture("demo:?pace=fast", &r, &Open::new("t"), &ctl).unwrap();
        let runs: Vec<u64> = got.lock().unwrap().iter().filter(|l| l.last).map(|l| l.run).collect();
        assert_eq!(runs, [0, 1, 2]);
        if let Some(d) = &a.temp_dir {
            let _ = std::fs::remove_dir_all(d);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_slow_watcher_never_holds_the_capture_back() {
        // a stream at its real pace (4 MB/s for 2.5 s) and a watcher that takes 2 s over its first Live: the device
        // drops nothing and nothing is lost, and the capture ends without waiting for it to catch up (the watcher
        // misses what its queue could not hold, if anything)
        let dir = scratch("slow");
        let got = Arc::new(Mutex::new(vec![]));
        let g = got.clone();
        let ctl = Ctl::new().watching(move |l| {
            let first = g.lock().unwrap().is_empty();
            g.lock().unwrap().push((l.missed, l.last));
            if first {
                std::thread::sleep(Duration::from_secs(2));
            }
        });
        let r = stream_req(&[0, 3], 4_000_000, 2.5, &dir);
        let t = Instant::now();
        let a = reg().capture("demo:?lines=8", &r, &Open::new("t"), &ctl).unwrap();
        assert!(t.elapsed() < Duration::from_secs(6), "{:?}", t.elapsed());
        assert!(a.lost.is_empty(), "{:?}", a.lost);
        assert_eq!(drops(&a), 0);
        check_counter(&a, &[0, 3]);
        // the capture returned without waiting for the watcher (at most 1 s): the last Live still reaches it after
        let until = Instant::now() + Duration::from_secs(5);
        while !got.lock().unwrap().last().is_some_and(|x: &(u64, bool)| x.1) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        // (whether its queue overflowed - Lives missed - turns on the machine's pace: a CI runner delivered every one;
        // what is asserted is that the capture was not held back and the last Live came)
        let seen = got.lock().unwrap().clone();
        assert!(seen.last().is_some_and(|x| x.1), "the last one told: {seen:?}");
        if let Some(d) = &a.temp_dir {
            let _ = std::fs::remove_dir_all(d);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The whole flow's speed: 16 lines at 200 MHz (2 bytes a sample, 400 MB/s) as fast as the host takes it,
    /// through the budget, the spool and its files (cargo test --release -p wireskein-capture -- --ignored
    /// --nocapture flow_speed; WIRESKEIN_BENCH_DIR: where the files go, not a memory /tmp).
    #[test]
    #[ignore]
    fn flow_speed_of_16_lines_at_200_mhz() {
        let base = std::env::var_os("WIRESKEIN_BENCH_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let dir = base.join(format!("wsk-demo-speed-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (lines, secs) in [(16usize, 2.0), (8, 2.0)] {
            let all: Vec<usize> = (0..lines).collect();
            let r = stream_req(&all, 200_000_000, secs, &dir);
            let t = Instant::now();
            let a = cap(&format!("demo:?lines={lines}&pace=fast&chunk=1M"), &r).unwrap();
            let s = t.elapsed().as_secs_f64();
            let bytes = a.meta["stream"]["bytes"].as_f64().unwrap();
            println!(
                "{lines} lines at 200 MHz: {:.0} MB in {s:.2} s = {:.0} MB/s through the spool to disk; flow {}",
                bytes / 1e6,
                bytes / s / 1e6,
                a.meta["probe"]["link"]["flow"]
            );
            assert!(a.lost.is_empty());
            if let Some(d) = &a.temp_dir {
                let _ = std::fs::remove_dir_all(d);
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
