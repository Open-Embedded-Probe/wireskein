//! The demo device taken at once: the same kind and sources as [`crate::demo`] (`demo:buses`, `demo:counter`, and
//! `demo:analog`, [`crate::demo_volts`]) and
//! the same waveforms (`crate::demo_buses`: a UART, I2C, SPI and another UART on D0..D7; the counter), made in
//! place without a thread, a clock or a file - for a frontend that has none of them (the web, in a browser). A
//! memory device: one-shot only, its trigger (high, low, rise, fall on a line) found in the waveform, the samples
//! before it kept as asked.

use crate::demo::Options;
use crate::demo_buses::Scene;
use crate::driver::{Caps, Ctl, Device, Driver, Found, Hold, Open};
use crate::error::{Error, Result};
use crate::parts::{Acquired, Chan, Data};
use crate::request::{Mode, Request};
use serde_json::{Map, Value, json};

/// The counter's memory unless the address gives one (`memory=`), bytes.
const COUNTER_MEMORY: u64 = 8 << 20;

/// The kind (`demo`), taken at once.
pub struct DemoNow;

impl Driver for DemoNow {
    fn kind(&self) -> &'static str {
        "demo"
    }
    fn about(&self) -> &'static str {
        "the demo device taken at once (no thread, no clock): demo:[buses|counter][?lines=N&max_rate=HZ], demo:analog"
    }
    fn list(&self) -> Result<Vec<Found>> {
        let o = Options::default();
        let facts = |model: &str| {
            let mut f = Map::new();
            f.insert("model".into(), json!(model));
            f.insert("channels".into(), json!(o.lines));
            f.insert("max_rate_hz".into(), json!(o.max_rate));
            f
        };
        Ok(vec![
            Found {
                source: "demo:buses".into(),
                label: "the demo device (UART, I2C and SPI, no hardware)".into(),
                facts: facts("demo buses"),
            },
            Found {
                source: "demo:counter".into(),
                label: "the demo device (a counter, no hardware)".into(),
                facts: facts("demo counter"),
            },
            crate::demo_volts::found(),
        ])
    }
    fn open(&self, address: &str, _how: &Open) -> Result<Box<dyn Device>> {
        if let Some(d) = crate::demo_volts::open(address) {
            return d;
        }
        let mut o = Options::parse(address)?;
        // the counter's first line changes at every sample: 64 MB of it are 67 million changes on eight lines, more
        // than a browser's memory holds with the analysis beside them
        if o.name == "counter" && !address.contains("memory=") {
            o.memory = COUNTER_MEMORY;
        }
        o.memory_type = true;
        o.real_pace = false;
        Ok(Box::new(Now {
            o,
            address: address.into(),
        }))
    }
}

struct Now {
    o: Options,
    address: String,
}

impl Now {
    fn caps_now(&self) -> Caps {
        let mut c = self.o.caps();
        c.modes = vec![Mode::OneShot];
        c.options.clear();
        c
    }
}

impl Device for Now {
    fn facts(&self) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert("kind".into(), json!("demo"));
        m.insert("model".into(), json!(format!("demo {}", self.o.name)));
        m.insert("address".into(), json!(format!("demo:{}", self.address)));
        m.insert("lines".into(), json!(self.o.lines));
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
        if req.rate_hz == 0 {
            return Err(Error::Value("demo: a rate is needed".into()));
        }
        if ctl.stopped() {
            return Err(Error::Runtime("demo: stopped".into()));
        }
        let scene = (self.o.name == "buses").then(|| Scene::at(req.rate_hz));
        let value = |i: u64| match &scene {
            Some(s) => s.value(i),
            None => i as u32,
        };
        let pre = req.pretrigger.unwrap_or(0);
        let first = match &req.trigger {
            None => 0,
            Some((name, kind)) => {
                let id = &req.channels.iter().find(|(n, _)| n == name).expect("checked").1;
                let k: u32 = id[1..]
                    .parse()
                    .map_err(|_| Error::Value(format!("demo: no line {id}")))?;
                let at = match &scene {
                    Some(s) => s.trigger(k, kind, pre),
                    None => (pre..pre + (4u64 << k)).find(|&i| {
                        let (b, a) = ((value(i.saturating_sub(1)) >> k) & 1, (value(i) >> k) & 1);
                        match kind.as_str() {
                            "high" => a == 1,
                            "low" => a == 0,
                            "rise" => b == 0 && a == 1,
                            "fall" => b == 1 && a == 0,
                            _ => false,
                        }
                    }),
                };
                at.ok_or_else(|| Error::Runtime(format!("demo: the trigger never comes on {id}")))? - pre
            }
        };
        let n = req.samples;
        let mut ids = vec![];
        for (_, id) in &req.channels {
            let k: u32 = id[1..]
                .parse()
                .map_err(|_| Error::Value(format!("demo: no line {id}")))?;
            ids.push(k);
        }
        // the lines' bits, a run of the scene at a time (a level set over a whole run at once: 8 lines of 10^7
        // samples in a few ms, where a look at the scene for every sample of every line held a browser for seconds)
        let mut all: Vec<Vec<u8>> = ids.iter().map(|_| vec![0u8; (n as usize).div_ceil(8)]).collect();
        match &scene {
            Some(s) => s.each_run(first, n, |at, len, v| {
                for (bits, k) in all.iter_mut().zip(&ids) {
                    if (v >> k) & 1 == 1 {
                        set_bits(bits, at, at + len);
                    }
                }
            }),
            None => {
                for (bits, k) in all.iter_mut().zip(&ids) {
                    for i in 0..n {
                        if (value(first + i) >> k) & 1 == 1 {
                            bits[(i / 8) as usize] |= 1 << (i % 8);
                        }
                    }
                }
            }
        }
        let mut channels = vec![];
        for (((name, _), bits), k) in req.channels.iter().zip(all).zip(&ids) {
            channels.push(Chan::Bits {
                name: name.clone(),
                data: Data::Mem(bits),
                n,
                step: 1,
                pin: *k as u16,
            });
        }
        let mut meta = Map::new();
        let pc: Map<String, Value> = req.channels.iter().map(|(n, id)| (n.clone(), json!(id))).collect();
        meta.insert("probe_channels".into(), Value::Object(pc));
        meta.insert("probe".into(), Value::Object(self.facts()));
        Ok(Acquired {
            tick_hz: (req.rate_hz, 1),
            channels,
            meta,
            parts: None,
            lost: vec![],
            layout: "timeline".into(),
            temp_dir: None,
            samples: Some(n),
        })
    }
    fn close(self: Box<Self>) -> Result<()> {
        Ok(())
    }
}

/// Bits [from, to) of `bits` set (bit i: byte i / 8, bit i % 8).
fn set_bits(bits: &mut [u8], from: u64, to: u64) {
    if from >= to {
        return;
    }
    let (a, b) = ((from / 8) as usize, ((to - 1) / 8) as usize);
    let head = 0xFFu8 << (from % 8);
    let tail = 0xFFu8 >> (7 - (to - 1) % 8);
    if a == b {
        bits[a] |= head & tail;
        return;
    }
    bits[a] |= head;
    bits[a + 1..b].fill(0xFF);
    bits[b] |= tail;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::Driver;

    /// Every sample of every line is the scene's, over more than a period and from a start inside one (the bits
    /// are set a run at a time).
    #[test]
    fn every_sample_is_the_scene_s() {
        let mut d = DemoNow.open("buses", &Open::new("test")).unwrap();
        let chans: Vec<(String, String)> = (0..8).map(|k| (format!("L{k}"), format!("D{k}"))).collect();
        let mut req = Request::new(chans, 1_000_000, 12_345);
        // from CS's fall (3 ms into the scene), 7 samples before it kept
        req.trigger = Some(("L6".into(), "fall".into()));
        req.pretrigger = Some(7);
        let a = d.capture(&req, &Ctl::new()).unwrap();
        let s = Scene::at(1_000_000);
        for (k, c) in a.channels.iter().enumerate() {
            let Chan::Bits {
                data: Data::Mem(b), n, ..
            } = c
            else {
                panic!()
            };
            assert_eq!(*n, 12_345);
            for i in 0..12_345u64 {
                let got = ((b[(i / 8) as usize] >> (i % 8)) & 1) as u32;
                assert_eq!(got, (s.value(3000 - 7 + i) >> k) & 1, "line {k} sample {i}");
            }
            // (nothing set past the last sample)
            assert_eq!(b[12_345 / 8] >> (12_345 % 8), 0);
        }
        let mut bits = [0u8; 4];
        set_bits(&mut bits, 3, 3);
        set_bits(&mut bits, 6, 18);
        set_bits(&mut bits, 24, 25);
        assert_eq!(bits, [0b1100_0000, 0xFF, 0b0000_0011, 0b0000_0001]);
    }

    #[test]
    fn its_buses_are_the_demo_s_taken_at_once() {
        let mut d = DemoNow.open("buses", &Open::new("test")).unwrap();
        assert_eq!(d.caps().unwrap().modes, [Mode::OneShot]);
        let req = Request::new(
            vec![("SCL".into(), "D1".into()), ("SDA".into(), "D2".into())],
            2_000_000,
            20_000,
        );
        let a = d.capture(&req, &Ctl::new()).unwrap();
        // the same samples as the demo's scene
        let s = Scene::at(2_000_000);
        let Chan::Bits {
            data: Data::Mem(b), n, ..
        } = &a.channels[0]
        else {
            panic!()
        };
        assert_eq!(*n, 20_000);
        for i in [0u64, 777, 10_001, 19_999] {
            assert_eq!(
                ((b[(i / 8) as usize] >> (i % 8)) & 1) as u32,
                (s.value(i) >> 1) & 1,
                "{i}"
            );
        }
        let cap = crate::to_capture(&a, &Map::new()).unwrap();
        assert_eq!(cap.parts[0].lines.len(), 2);
        // a trigger: SCL's first fall (the I2C's start), 10 samples before it kept
        let mut req = req.clone();
        req.trigger = Some(("SCL".into(), "fall".into()));
        req.pretrigger = Some(10);
        let a = d.capture(&req, &Ctl::new()).unwrap();
        let Chan::Bits { data: Data::Mem(b), .. } = &a.channels[0] else {
            panic!()
        };
        let at = s.trigger(1, "fall", 10).unwrap();
        assert_eq!(b[1] & 0b100 != 0, (s.value(at - 10 + 10) >> 1) & 1 == 1);
    }
}
