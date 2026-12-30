//! The demo device's voltages, `demo:analog`: an oscilloscope with no hardware, four channels and no logic line. The
//! buses are those of [`crate::demo_buses`] as a probe on the wire would see them, repeated every 5 ms:
//!
//! | channel | what is on it |
//! |---|---|
//! | A0 | the UART at 115200 baud, driven both ways (edges of some 100 ns) |
//! | A1, A2 | I2C's SCL and SDA, pulled up: they rise slowly (a time constant of 1 µs) and fall fast |
//! | A3 | a sine of 1 kHz: a voltage that is no digital signal |
//!
//! with some millivolts of noise. One-shot or repeat, from its memory, taken at once (no thread, no clock): the same
//! device in the browser ([`crate::demo_now`]) and in the desktop app ([`crate::demo`]).

use crate::demo_buses::{SCENE_NS, lines};
use crate::driver::{Caps, Ctl, Device, Found, Hold, LineCap, MemoryCaps, RateLimit};
use crate::error::{Error, Result};
use crate::parts::{Acquired, AnalogChan, Chan, Part};
use crate::ratio::Ratio;
use crate::request::{Mode, Request};
use serde_json::{Map, Value, json};

/// Its waveform's name in an address (`demo:analog`).
pub const NAME: &str = "analog";
pub const CHANNELS: usize = 4;
pub const MAX_HZ: u64 = 10_000_000;
/// Under it the scene's buses can not be told.
pub const MIN_HZ: u64 = 100_000;
/// Its memory, two bytes a value.
const MEMORY: u64 = 2 << 20;
/// Volts of a step, in nV (12 bits: 0 to 4.095 V).
const STEP_NV: i64 = 1_000_000;
const MOST: f64 = 4095.0;
/// The sine's periods in a scene (1 kHz), its middle and height in volts.
const SINE: (f64, f64, f64) = (5.0, 1.65, 1.2);
/// The noise's height, volts either way.
const NOISE_V: f64 = 0.012;

/// A bus's line as a voltage: its low and high level, and the time constants of its rise and its fall in ns.
struct Drive {
    line: usize,
    low: f64,
    high: f64,
    rise_ns: f64,
    fall_ns: f64,
}

const fn pulled_up(line: usize) -> Drive {
    Drive {
        line,
        low: 0.15,
        high: 3.3,
        rise_ns: 1000.0,
        fall_ns: 40.0,
    }
}
const DRIVES: [Drive; 3] = [
    Drive {
        line: 0,
        low: 0.05,
        high: 3.3,
        rise_ns: 50.0,
        fall_ns: 50.0,
    },
    pulled_up(1),
    pulled_up(2),
];

/// The device by its entry in a list.
pub fn found() -> Found {
    let mut facts = Map::new();
    facts.insert("model".into(), json!("demo analog"));
    facts.insert("channels".into(), json!(CHANNELS));
    facts.insert("max_rate_hz".into(), json!(MAX_HZ));
    Found {
        source: format!("demo:{NAME}"),
        label: "the demo device (voltages: UART, I2C and a sine, no hardware)".into(),
        facts,
    }
}

/// The device at `address` (what comes after `demo:`), if it is this one's.
pub fn open(address: &str) -> Option<Result<Box<dyn Device>>> {
    let (name, query) = address.split_once('?').unwrap_or((address, ""));
    if name != NAME {
        return None;
    }
    if !query.is_empty() {
        return Some(Err(Error::Value(format!("demo:{NAME}: takes no options ({query})"))));
    }
    Some(Ok(Box::new(Volts)))
}

/// The scene of one channel at a rate, a value a sample in volts, without its noise.
fn scene(k: usize, rate_hz: u64) -> Vec<f64> {
    let rate = rate_hz.max(1) as f64;
    let period = ((SCENE_NS as f64 * rate / 1e9).round() as usize).max(1);
    let Some(d) = DRIVES.get(k) else {
        let (times, middle, height) = SINE;
        let turn = |i: usize| 2.0 * std::f64::consts::PI * times * i as f64 / period as f64;
        return (0..period).map(|i| middle + height * turn(i).sin()).collect();
    };
    let (level, edges) = lines().swap_remove(d.line);
    let aim = |level: bool| {
        if level { (d.high, d.rise_ns) } else { (d.low, d.fall_ns) }
    };
    // where it goes from the last change on: from `v0` at `t0` to its level, as a capacitor charged through a
    // resistor (the scene begins and ends idle, so it starts at rest)
    let (mut to, mut tau) = aim(level);
    let (mut t0, mut v0) = (0.0, to);
    let mut next = edges.into_iter().peekable();
    (0..period)
        .map(|i| {
            let t = i as f64 * 1e9 / rate;
            while let Some((at, level)) = next.next_if(|(at, _)| *at <= t) {
                v0 = to + (v0 - to) * (-(at - t0) / tau).exp();
                t0 = at;
                (to, tau) = aim(level);
            }
            to + (v0 - to) * (-(t - t0) / tau).exp()
        })
        .collect()
}

/// The noise of channel k's sample i, volts: the same each time it is asked for (splitmix64).
fn noise(k: usize, i: u64) -> f64 {
    let mut z = (i.wrapping_mul(CHANNELS as u64) + k as u64)
        .wrapping_add(1)
        .wrapping_mul(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    ((z >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0) * NOISE_V
}

/// Channel k's raw value at sample i of its scene.
fn raw(scene: &[f64], k: usize, i: u64) -> u16 {
    let v = scene[(i % scene.len() as u64) as usize] + noise(k, i);
    (v * 1e9 / STEP_NV as f64).round().clamp(0.0, MOST) as u16
}

/// A channel's number by its id ("A2").
fn number(id: &str) -> Result<usize> {
    id.strip_prefix('A')
        .and_then(|n| n.parse().ok())
        .filter(|k| *k < CHANNELS)
        .ok_or_else(|| Error::Value(format!("demo: no channel {id}")))
}

struct Volts;

impl Volts {
    fn caps_now(&self) -> Caps {
        Caps {
            lines: (0..CHANNELS)
                .map(|k| LineCap {
                    id: format!("A{k}"),
                    analog: true,
                })
                .collect(),
            memory: Some(MemoryCaps {
                limits: vec![RateLimit {
                    lines: CHANNELS,
                    max_hz: MAX_HZ,
                }],
                min_hz: MIN_HZ,
                bytes: Some(MEMORY),
                // (every channel kept, whichever are on)
                sample_bits: Some(16 * CHANNELS),
                pretrigger: true,
                ..MemoryCaps::default()
            }),
            modes: vec![Mode::OneShot, Mode::Repeat],
            repeats_analog: true,
            ..Caps::default()
        }
    }

    /// The first sample from `from` on at which channel `id` meets `kind` at `volts` (within two scenes, or never).
    fn trigger(&self, id: &str, kind: &str, volts: f64, rate_hz: u64, from: u64) -> Result<u64> {
        let k = number(id)?;
        let s = scene(k, rate_hz);
        let v = |i: u64| raw(&s, k, i) as f64 * STEP_NV as f64 * 1e-9;
        let hit = |i: u64| {
            let (before, now) = (v(i.saturating_sub(1)), v(i));
            match kind {
                "high" => now >= volts,
                "low" => now <= volts,
                "rise" => before < volts && now >= volts,
                _ => before > volts && now <= volts,
            }
        };
        (from..from + 2 * s.len() as u64)
            .find(|i| hit(*i))
            .ok_or_else(|| Error::Runtime(format!("demo: the trigger never comes ({id} {kind} at {volts} V)")))
    }
}

impl Device for Volts {
    fn facts(&self) -> Map<String, Value> {
        let mut m = found().facts;
        m.insert("kind".into(), json!("demo"));
        m.insert("address".into(), json!(format!("demo:{NAME}")));
        m.insert("type".into(), json!("memory"));
        m
    }
    fn hold(&self) -> Hold {
        Hold::None
    }
    fn caps(&mut self) -> Result<Caps> {
        Ok(self.caps_now())
    }
    fn capture(&mut self, req: &Request, ctl: &Ctl) -> Result<Acquired> {
        self.caps_now().check(req)?;
        if req.rate_hz == 0 || req.samples == 0 {
            return Err(Error::Value("demo: a rate and a length are needed".into()));
        }
        if req.analog_rate_hz.is_some_and(|r| r != req.rate_hz) || req.analog_samples.is_some_and(|n| n != req.samples)
        {
            return Err(Error::Value(format!(
                "demo:{NAME}: its channels are taken at the capture's rate and length (no analog_rate_hz, no \
                 analog_samples)"
            )));
        }
        if ctl.stopped() {
            return Err(Error::Runtime("demo: stopped".into()));
        }
        let n = req.samples;
        let pre = req.pretrigger.unwrap_or(0);
        // where a take whose samples may be from `from` on starts
        let starts = |from: u64| match &req.trigger {
            None => Ok(from),
            Some((name, kind)) => {
                let id = &req.analog.iter().find(|(n, _, _)| n == name).expect("checked").1;
                let at = self.trigger(id, kind, req.trigger_volts.unwrap_or(0.0), req.rate_hz, from + pre)?;
                Ok::<u64, Error>(at - pre)
            }
        };
        let mut meta = Map::new();
        let pc: Map<String, Value> = req.analog.iter().map(|(n, id, _)| (n.clone(), json!(id))).collect();
        meta.insert("probe_channels".into(), Value::Object(pc));
        meta.insert("probe".into(), Value::Object(self.facts()));
        let mut got = Acquired {
            tick_hz: (req.rate_hz, 1),
            channels: vec![],
            meta,
            parts: None,
            lost: vec![],
            layout: "timeline".into(),
            temp_dir: None,
            samples: Some(n),
        };
        if req.mode != Mode::Repeat {
            got.channels = self.samples(req, starts(0)?)?;
            return Ok(got);
        }
        // one take after another, the time between them (a re-arming) as long as one
        let (mut parts, mut from) = (vec![], 0);
        for _ in 0..req.segments.unwrap_or(1) {
            let first = starts(from)?;
            from = first + 2 * n;
            let mut meta = Map::new();
            if req.trigger.is_some() {
                meta.insert("trigger_tick".into(), json!(pre));
            }
            parts.push(Part {
                channels: self.samples(req, first)?,
                meta,
                tick0: Some(first as i64),
                samples: Some(n),
            });
        }
        if req.trigger.is_some() {
            got.layout = "segments".into();
        }
        got.channels = parts[0].channels.clone();
        (got.parts, got.samples) = (Some(parts), None);
        Ok(got)
    }
    fn close(self: Box<Self>) -> Result<()> {
        Ok(())
    }
}

impl Volts {
    /// The samples of the lines asked for, from `first` on.
    fn samples(&self, req: &Request, first: u64) -> Result<Vec<Chan>> {
        let n = req.samples;
        let mut channels = vec![];
        for (name, id, _) in &req.analog {
            let k = number(id)?;
            let s = scene(k, req.rate_hz);
            let mut data = Vec::with_capacity(2 * n as usize);
            for i in first..first + n {
                data.extend_from_slice(&raw(&s, k, i).to_le_bytes());
            }
            channels.push(Chan::Analog(Box::new(AnalogChan {
                name: name.clone(),
                data,
                n,
                rate: Ratio::int(req.rate_hz as i128),
                t0: Ratio::int(0),
                width: 16,
                value_bits: Some(12),
                zero: Some(0),
                scale_nv: Some(STEP_NV),
                unit: "V",
                float: false,
                acquisition: [("pin".to_string(), json!(id))].into_iter().collect(),
            })));
        }
        Ok(channels)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(ids: &[&str], samples: u64) -> Request {
        let mut r = Request::new(vec![], 5_000_000, samples);
        r.analog = ids.iter().map(|i| (i.to_string(), i.to_string(), None)).collect();
        r
    }
    fn volts(a: &Acquired, k: usize) -> Vec<f64> {
        let Chan::Analog(c) = &a.channels[k] else { panic!() };
        c.data
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| u16::from_le_bytes(*b) as f64 * 1e-3)
            .collect()
    }

    #[test]
    fn a_pulled_up_line_rises_slowly_and_falls_fast() {
        let mut d = open(NAME).unwrap().unwrap();
        let a = d.capture(&request(&["A1", "A3"], 25_000), &Ctl::new()).unwrap();
        let (scl, sine) = (volts(&a, 0), volts(&a, 1));
        // idle high before the I2C at 2 ms, low somewhere in it
        assert!((scl[0] - 3.3).abs() < 0.02 && scl.iter().any(|v| *v < 0.2));
        // from its low to 90 % and back, in samples of 200 ns
        let up = scl.windows(2).position(|w| w[0] < 0.4 && w[1] >= 0.4).unwrap();
        let slow = scl[up..].iter().position(|v| *v > 2.97).unwrap();
        let down = up + scl[up..].windows(2).position(|w| w[0] > 2.9 && w[1] <= 2.9).unwrap();
        let fast = scl[down..].iter().position(|v| *v < 0.4).unwrap();
        assert!(slow >= 8 && fast <= 2, "{slow} {fast}");
        let (low, high) = sine.iter().fold((9.0f64, 0.0f64), |(a, b), v| (a.min(*v), b.max(*v)));
        assert!((low - 0.45).abs() < 0.03 && (high - 2.85).abs() < 0.03, "{low} {high}");
    }

    #[test]
    fn its_trigger_is_a_voltage_crossed() {
        let mut d = open(NAME).unwrap().unwrap();
        let mut r = request(&["A0", "A2"], 1000);
        r.trigger = Some(("A2".into(), "fall".into()));
        r.trigger_volts = Some(1.65);
        r.pretrigger = Some(100);
        let sda = volts(&d.capture(&r, &Ctl::new()).unwrap(), 1);
        assert!(sda[99] > 1.65 && sda[100] <= 1.65);
        r.trigger_volts = Some(4.0);
        assert!(d.capture(&r, &Ctl::new()).is_err());
    }

    #[test]
    fn a_repeat_is_a_part_at_each_trigger() {
        let mut d = open(NAME).unwrap().unwrap();
        let mut r = request(&["A2"], 1000);
        (r.mode, r.segments) = (Mode::Repeat, Some(3));
        let got = d.capture(&r, &Ctl::new()).unwrap();
        let at = |a: &Acquired| -> Vec<_> { a.parts.iter().flatten().map(|p| p.tick0.unwrap()).collect() };
        assert_eq!((&*got.layout, at(&got)), ("timeline", vec![0, 2000, 4000]));
        r.trigger = Some(("A2".into(), "fall".into()));
        r.trigger_volts = Some(1.65);
        r.pretrigger = Some(100);
        let got = d.capture(&r, &Ctl::new()).unwrap();
        let first = at(&got);
        assert!(got.layout == "segments" && first[1] >= first[0] + 2000 && first[2] >= first[1] + 2000);
        for p in got.parts.unwrap() {
            let Chan::Analog(c) = &p.channels[0] else { panic!() };
            let v = |k: usize| u16::from_le_bytes([c.data[2 * k], c.data[2 * k + 1]]) as f64 * 1e-3;
            assert!(p.meta["trigger_tick"] == 100 && v(99) > 1.65 && v(100) <= 1.65);
        }
    }

    #[test]
    fn it_takes_no_options_and_no_logic_line() {
        assert!(open("counter").is_none() && open("").is_none());
        assert!(open("analog?lines=2").unwrap().is_err());
        let mut d = open(NAME).unwrap().unwrap();
        let logic = Request::new(vec![("A".into(), "D0".into())], 1_000_000, 100);
        assert!(d.capture(&logic, &Ctl::new()).is_err());
    }
}
