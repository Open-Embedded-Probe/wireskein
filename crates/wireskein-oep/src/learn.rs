//! What a probe takes, learned when it is opened: its capture functions' declarations (describe, capture §3.5: the
//! modes, the rate range, the most channels, the trigger kinds), and by how many lines what its `query` answers
//! (§3.3: the rate it takes nearest the fastest, the samples it keeps, the bytes a second a stream sends). The
//! declaration is one number whatever the lines, a guide; the answer is what counts.
//!
//! A query needs the function's plan, so a plan of its first lines is applied and let go again. Nothing on the pins
//! changes by it (core §8: taking a pin leaves it as it is, and a function that only reads never drives or pulls
//! one), and nothing is configured. A probe without `query`, or one that refuses the plan, keeps its declaration.

use crate::capture::{self, Config, Logic, Setting};
use crate::host::{self, Host};
use crate::msg::{self, Error};
use std::collections::BTreeMap;
use wireskein_capture::Mode;
use wireskein_capture::driver::{Held, MemoryCaps, RateLimit, StreamCaps};

const D_ROLE_CHANNELS: u8 = 0x01;
const D_MODE: u8 = 0x40;
const D_RATE_RANGE: u8 = 0x41;
const D_CHANNELS: u8 = 0x42;
const D_TRIGGER: u8 = 0x43;

/// A capture function's describe, read (capture §3.5).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Declared {
    pub fn_: u16,
    /// role -> the channels it takes
    pub roles: BTreeMap<u8, Vec<u16>>,
    /// (mode, the most samples of a part)
    pub modes: Vec<(Mode, u64)>,
    pub min_hz: u64,
    pub max_hz: Option<u64>,
    /// the most channels at once
    pub most: usize,
    /// the trigger kinds (bit k: type k), the most samples before one; None: not declared
    pub trigger: Option<(u32, u64)>,
}

fn u32_at(v: &[u8], k: usize) -> u64 {
    u32::from_le_bytes([v[k], v[k + 1], v[k + 2], v[k + 3]]) as u64
}

impl Declared {
    pub fn of(fn_: u16, d: &[(u8, Vec<u8>)]) -> Declared {
        let mut out = Declared {
            fn_,
            ..Declared::default()
        };
        let mut most = None;
        for (t, v) in d {
            match (*t, v.len()) {
                (D_ROLE_CHANNELS, 3..) => {
                    let base = u16::from_le_bytes([v[1], v[2]]) as usize;
                    let chans = out.roles.entry(v[0]).or_default();
                    for (i, b) in v[3..].iter().enumerate() {
                        chans.extend((0..8).filter(|k| b >> k & 1 == 1).map(|k| (base + i * 8 + k) as u16));
                    }
                }
                (D_MODE, 5..) => {
                    let mode = match v[0] {
                        capture::ONE_SHOT => Mode::OneShot,
                        capture::REPEAT => Mode::Repeat,
                        capture::STREAMING => Mode::Stream,
                        _ => continue,
                    };
                    out.modes.push((mode, u32_at(v, 1)));
                }
                (D_RATE_RANGE, 8..) => {
                    out.min_hz = u32_at(v, 0);
                    out.max_hz = Some(u32_at(v, 4));
                }
                (D_CHANNELS, 1..) => most = Some(v[0] as usize),
                (D_TRIGGER, 8..) => out.trigger = Some((u32_at(v, 0) as u32, u32_at(v, 4))),
                _ => {}
            }
        }
        out.most = most.unwrap_or(out.roles.len()).max(1);
        out
    }

    /// Its channels, in their order, each once.
    pub fn channels(&self) -> Vec<u16> {
        let mut c: Vec<u16> = self.roles.values().flatten().copied().collect();
        c.sort_unstable();
        c.dedup();
        c
    }

    fn mode(&self, m: Mode) -> Option<u64> {
        self.modes.iter().find(|(x, _)| *x == m).map(|x| x.1)
    }

    /// It has a trigger on a line's level or edge.
    fn waits(&self) -> bool {
        self.trigger
            .is_none_or(|(t, _)| t & (1 << capture::TRIGGER_LEVEL | 1 << capture::TRIGGER_EDGE) != 0)
    }

    /// Its first `n` lines, role k on the first of its channels no role before has (None: not so many).
    fn first(&self, n: usize) -> Option<Vec<(u16, u8, u16)>> {
        let mut plan: Vec<(u16, u8, u16)> = vec![];
        for role in 0..n as u8 {
            let ch = self
                .roles
                .get(&role)?
                .iter()
                .find(|c| plan.iter().all(|p| p.2 != **c))?;
            plan.push((self.fn_, role, *ch));
        }
        Some(plan)
    }
}

/// The channels of a function that go in one plan, in sets, where not any do: which go together is the function's own
/// rule (oep-if-plan §2.1; a CH32's sampler reads the pins of one port) and not in its describe, so pairs of them are
/// planned. A pair refused as not supported is of two sets; a line refused otherwise (its pin in use) is in none.
/// The first and the last taken together: any are (empty). The sets are taken not to overlap, and a line to go with a
/// whole set when it goes with its first: so it is with every probe known, though no specification says so (a rule
/// missed by this is said by the probe as the capture begins; a line of two sets would be refused with one of them).
/// Nothing is left planned.
pub fn together(h: &mut Host, d: &Declared) -> Result<Vec<Vec<u16>>, Error> {
    let chans = d.channels();
    if d.most < 2 || chans.len() < 2 {
        return Ok(vec![]);
    }
    // Some(whether the plan of these is taken), None: refused for another reason, or no roles for them
    let takes = |h: &mut Host, on: &[u16]| -> Result<Option<bool>, Error> {
        let mut plan: Vec<(u16, u8, u16)> = vec![];
        for ch in on {
            let free = |r: &u8| plan.iter().all(|p| p.1 != *r);
            let Some((role, _)) = d.roles.iter().find(|(r, c)| free(r) && c.contains(ch)) else {
                return Ok(None);
            };
            plan.push((d.fn_, *role, *ch));
        }
        match h.plan_apply(&plan) {
            Ok(()) => Ok(Some(true)),
            Err(Error::Rejected(msg::UNSUPPORTED, _)) => Ok(Some(false)),
            Err(Error::Rejected(..)) => Ok(None),
            Err(e) => Err(e),
        }
    };
    let mut sets: Vec<Vec<u16>> = vec![];
    let got = (|| -> Result<(), Error> {
        // (a pin in use says nothing of the others)
        let mut at = 0;
        while takes(h, &chans[at..=at])? != Some(true) {
            at += 1;
            if at + 1 >= chans.len() {
                return Ok(());
            }
        }
        if takes(h, &[chans[at], chans[chans.len() - 1]])? == Some(true) {
            return Ok(());
        }
        sets.push(vec![chans[at]]);
        'line: for &ch in &chans[at + 1..] {
            // the set found last first: a port's lines follow each other
            for k in (0..sets.len()).rev() {
                match takes(h, &[sets[k][0], ch])? {
                    Some(true) => {
                        sets[k].push(ch);
                        continue 'line;
                    }
                    Some(false) => {}
                    None => continue 'line,
                }
            }
            if takes(h, &[ch])? == Some(true) {
                sets.push(vec![ch]);
            }
        }
        Ok(())
    })();
    let _ = h.plan_release(&[d.fn_]);
    got?;
    Ok(if sets.len() > 1 { sets } else { vec![] })
}

/// What the logic functions take together.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Takes {
    pub stream: Option<StreamCaps>,
    pub memory: Option<MemoryCaps>,
    pub modes: Vec<Mode>,
    pub triggers: Vec<String>,
}

/// The line counts asked about: 1, 2, 4, ... and the most (`few`: over a slow link, 8 and the most).
fn counts(most: usize, few: bool) -> Vec<usize> {
    let mut v: Vec<usize> = if few { vec![8] } else { vec![1, 2, 4, 8, 16, 32] };
    v.retain(|n| *n < most);
    v.push(most);
    v
}

/// A query's answer: None: refused, or no query here.
fn ask(h: &mut Host, l: &mut Logic, s: &Setting) -> Result<Option<Config>, Error> {
    match l.configure(h, s, true) {
        Ok(c) => Ok(Some(c)),
        Err(e) if e.is_rejected(msg::UNKNOWN_OPERATION) => Err(e),
        Err(Error::Rejected(..)) => Ok(None),
        Err(e) => Err(e),
    }
}

fn hz(c: &Config) -> Option<u64> {
    (c.rate.0 > 0).then(|| c.rate.0 / c.rate.1.max(1))
}

/// What the function takes by its declaration alone, added to `out`.
fn declared(d: &Declared, lines: usize, stream: &mut StreamCaps, memory: &mut MemoryCaps) {
    let Some(max_hz) = d.max_hz else { return };
    if d.mode(Mode::Stream).is_some() {
        stream.limits.push(RateLimit { lines, max_hz });
    }
    for mode in [Mode::OneShot, Mode::Repeat] {
        if let Some(samples) = d.mode(mode) {
            if !memory.limits.iter().any(|l| l.lines == lines && l.max_hz == max_hz) {
                memory.limits.push(RateLimit { lines, max_hz });
            }
            for trigger in [false, true] {
                memory.held.push(Held {
                    mode,
                    trigger,
                    lines,
                    max_hz,
                    samples,
                    seconds: None,
                });
            }
        }
    }
}

/// The plan of `n` lines on, its answers added to `out`; Ok(false): the plan refused (nothing added).
fn asked(
    h: &mut Host,
    d: &Declared,
    n: usize,
    stream: &mut StreamCaps,
    memory: &mut MemoryCaps,
) -> Result<bool, Error> {
    let (Some(top), Some(plan)) = (d.max_hz, d.first(n)) else {
        return Ok(false);
    };
    match h.plan_apply(&plan) {
        Ok(()) => {}
        Err(Error::Rejected(..)) => return Ok(false),
        Err(e) => return Err(e),
    }
    let mut l = Logic {
        fn_: d.fn_,
        analog: false,
        config: Config::default(),
        generation: None,
    };
    let setting = |mode: u8, rate: u64| Setting {
        mode,
        rate,
        roles: (0..n).collect(),
        ..Setting::default()
    };
    if d.mode(Mode::Stream).is_some() {
        let c = ask(h, &mut l, &setting(capture::STREAMING, top))?;
        let max_hz = c.as_ref().and_then(hz).unwrap_or(top);
        stream.limits.push(RateLimit { lines: n, max_hz });
        if let Some(c) = &c {
            let bits = match c.data_rate {
                Some(r) => ((r as f64 * 8.0 / max_hz as f64).round() as usize).max(1),
                None => c.width.max(1),
            };
            stream.sample_bits.push((n, bits));
            // the least it holds back, of the settings asked about
            stream.buffer_bytes = match (stream.buffer_bytes, c.stream_buffer) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
        }
    }
    if let Some(samples) = d.mode(Mode::OneShot) {
        let here = memory.held.len();
        let mut one = |h: &mut Host, rate: u64, trigger: bool| -> Result<Option<(u64, u64, usize)>, Error> {
            let mut s = setting(capture::ONE_SHOT, rate);
            s.samples = Some(samples);
            s.trigger = trigger.then_some((capture::TRIGGER_EDGE, 0, 0));
            Ok(ask(h, &mut l, &s)?.and_then(|c| Some((hz(&c)?, c.samples, c.width))))
        };
        let held = |max_hz: u64, trigger: bool, samples: u64| Held {
            mode: Mode::OneShot,
            trigger,
            lines: n,
            max_hz,
            samples,
            seconds: None,
        };
        let (max_hz, kept) = match one(h, top, false)? {
            Some((r, k, _)) => (r, k),
            None => (top, samples),
        };
        memory.limits.push(RateLimit { lines: n, max_hz });
        memory.held.push(held(max_hz, false, kept));
        if d.waits() {
            // waiting for a trigger some take slower, and keep more at a lower rate: down from the fastest by the
            // steps offered until it keeps all it declares (a part's bits at most)
            let mut rate = top;
            for _ in 0..7 {
                let Some((r, k, width)) = one(h, rate, true)? else {
                    if rate == top {
                        memory.held.push(held(top, true, samples));
                    }
                    break;
                };
                memory.held.push(held(r, true, k));
                if k.saturating_mul(width as u64) >= samples || step_below(r) < d.min_hz.max(1) {
                    break;
                }
                rate = step_below(r);
            }
        }
        // a part may be bounded by its time and not its samples (an ESP32's sampler keeps its interrupts off for 0.2 s
        // at the most): at a tenth of the fastest it keeps fewer
        let slow = (top / 10).max(d.min_hz).max(1);
        for trigger in [false, true] {
            if slow >= top || trigger && !d.waits() {
                continue;
            }
            let Some((r, k, _)) = one(h, slow, trigger)? else {
                continue;
            };
            let of = |x: &Held| x.mode == Mode::OneShot && x.trigger == trigger && x.lines == n;
            let kept = memory.held[here..]
                .iter()
                .filter(|x| of(x) && x.max_hz >= r)
                .map(|x| x.samples)
                .max();
            if kept.is_some_and(|m| k < m) {
                for x in memory.held[here..].iter_mut().filter(|x| of(x)) {
                    x.seconds = Some(k as f64 / r as f64);
                }
            }
        }
    }
    if let Some(samples) = d.mode(Mode::Repeat) {
        if d.mode(Mode::OneShot).is_none() {
            memory.limits.push(RateLimit { lines: n, max_hz: top });
        }
        for trigger in [false, true] {
            memory.held.push(Held {
                mode: Mode::Repeat,
                trigger,
                lines: n,
                max_hz: top,
                samples,
                seconds: None,
            });
        }
    }
    Ok(true)
}

/// The next 1-2-5 step below `r` (0: none).
fn step_below(r: u64) -> u64 {
    let mut base = 1u64;
    while base.saturating_mul(10) < r {
        base *= 10;
    }
    [5, 2, 1].into_iter().map(|m| base * m).find(|x| *x < r).unwrap_or(0)
}

/// What the probe's logic functions take (a CH32H417 has two: its GPIO one, and one that only streams).
pub fn takes(h: &mut Host, ds: &[Declared]) -> Takes {
    let (mut stream, mut memory) = (StreamCaps::default(), MemoryCaps::default());
    let mut out = Takes::default();
    let few = h.link.baud.is_some();
    let mut mins = (vec![], vec![]);
    let mut kinds = 0u32;
    // a failure of the link itself is not asked over again
    let mut asking = true;
    for d in ds {
        for (m, _) in &d.modes {
            if !out.modes.contains(m) {
                out.modes.push(*m);
            }
            if *m == Mode::Stream { &mut mins.0 } else { &mut mins.1 }.push(d.min_hz);
        }
        if d.modes.iter().any(|(m, _)| *m != Mode::Stream) {
            let (t, pre) = d.trigger.unwrap_or((u32::MAX, u64::MAX));
            kinds |= t;
            memory.pretrigger |= pre > 0;
        }
        let mut planned = false;
        for n in counts(d.most, few) {
            let got = if asking {
                asked(h, d, n, &mut stream, &mut memory)
            } else {
                Ok(false)
            };
            asking &= got.is_ok();
            planned |= !matches!(got, Ok(false));
            if !matches!(got, Ok(true)) {
                declared(d, n, &mut stream, &mut memory);
            }
        }
        if planned {
            let _ = h.plan_release(&[d.fn_]);
        }
    }
    stream.sample_bits.sort_unstable();
    stream.min_hz = mins.0.into_iter().min().unwrap_or(0);
    memory.min_hz = mins.1.into_iter().min().unwrap_or(0);
    stream.bytes_per_s = h.link_bytes_per_s();
    out.modes
        .sort_by_key(|m| [Mode::OneShot, Mode::Stream, Mode::Repeat].iter().position(|x| x == m));
    out.triggers = crate::acquire::TRIGGERS
        .iter()
        .filter(|k| {
            let ty = if matches!(**k, "high" | "low") {
                capture::TRIGGER_LEVEL
            } else {
                capture::TRIGGER_EDGE
            };
            kinds & (1 << ty) != 0
        })
        .map(|k| k.to_string())
        .collect();
    out.stream = out.modes.contains(&Mode::Stream).then_some(stream);
    out.memory = out.modes.iter().any(|m| *m != Mode::Stream).then_some(memory);
    out
}

/// The probe's functions of `name`, their declarations read.
pub fn functions(h: &mut Host, name: &str) -> Vec<Declared> {
    let fns = h.find_all(name, 1).unwrap_or_default();
    fns.into_iter()
        .map(|f| Declared::of(f, &h.describe(f).unwrap_or_default()))
        .collect()
}

/// The channel names of fn 0's describe: number -> name.
pub fn channel_names(h: &mut Host) -> BTreeMap<u16, String> {
    h.describe(host::CORE_FN)
        .unwrap_or_default()
        .into_iter()
        .filter(|(t, v)| *t == host::TAG_CHANNEL_NAME && v.len() >= 2)
        .map(|(_, v)| {
            (
                u16::from_le_bytes([v[0], v[1]]),
                String::from_utf8_lossy(&v[2..]).to_string(),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::OepDevice;
    use crate::link::Link;
    use crate::transport::{Transport, usb_bytes_per_s};
    use std::sync::{Arc, Mutex};
    use wireskein_capture::driver::{Caps, Device, Field};
    use wireskein_capture::request::Request;

    /// (mode, rate, lines, waits) -> the rate, the samples kept, a sample's bits, a stream's buffer
    type Query = fn(u8, u32, u32, bool) -> (u32, u32, u32, u32);

    /// A logic function of a stand-in probe, as its describe and its query say it (capture §3.3, §3.5; the numbers
    /// are oep-probe-arduino's OepCapture (ESP32-P4), OepRp2Logic, OepH41xLogic and OepSampler at 0.0.73).
    #[derive(Clone)]
    struct Fn_ {
        modes: Vec<(u8, u32, u32)>,
        range: (u32, u32),
        most: u8,
        trigger: (u32, u32),
        query: Option<Query>,
        /// GPIO0 to 31 it takes, a bit each
        pins: u32,
        /// the lines of one plan are of one port of so many (0: any)
        port: u16,
    }

    fn width(lines: u32) -> u32 {
        lines.next_power_of_two()
    }

    fn p4() -> Fn_ {
        Fn_ {
            modes: vec![(1, 16 << 23, 1), (2, 1 << 23, 4096), (3, 65408 * 8, 255)],
            range: (627_451, 160_000_000),
            most: 16,
            trigger: (0b1000_0111, 2_097_152),
            query: Some(|mode, rate, lines, waits| {
                let w = width(lines);
                let rate = if waits { rate.min(800_000_000 / w) } else { rate };
                let bytes = if waits && rate / 8 * w <= 20_000_000 {
                    16 << 20
                } else {
                    65408
                };
                (rate, if mode == 3 { 0 } else { bytes * 8 / w }, w, 8 << 20)
            }),
            pins: u32::MAX,
            port: 0,
        }
    }

    fn sampler() -> Fn_ {
        Fn_ {
            modes: vec![(1, 60_000, 1), (2, 30_000, 8)],
            range: (1_000, 300_000),
            most: 8,
            trigger: (0b111, 59_999),
            query: None,
            pins: u32::MAX,
            port: 0,
        }
    }

    fn uhsif() -> Fn_ {
        Fn_ {
            modes: vec![(3, 16384, 28)],
            range: (6_250_000, 200_000_000),
            most: 16,
            trigger: (0b1, 0),
            query: Some(|_, rate, lines, _| (rate, 0, if lines > 8 { 16 } else { 8 }, 229_376)),
            pins: 0xFFFF_0000,
            port: 0,
        }
    }

    type Ops = Arc<Mutex<Vec<(u16, u8)>>>;

    /// A probe with these logic functions (fn 2, 3, ...; fn 1 its plan), GPIO0 to 31; every request's fn and op.
    fn probe(fns: Vec<Fn_>, refuse_plan: bool) -> (Host, Ops) {
        let ops = Ops::default();
        let log = ops.clone();
        let mut planned = 0u32;
        let answer = move |fn_: u16, op: u8, p: &[u8]| -> (u8, u8, Vec<u8>) {
            let ok = |v: Vec<u8>| (msg::COMPLETED, msg::SUCCESS, v);
            let mut names = vec![(1u16, "oep.probe.plan")];
            names.extend((0..fns.len()).map(|k| (k as u16 + 2, capture::NAME)));
            match (fn_, op) {
                (0, host::OP_LIST) => {
                    let mut v = (names.len() as u16).to_le_bytes().to_vec();
                    v.push(names.len() as u8);
                    for (f, n) in &names {
                        v.extend(f.to_le_bytes());
                        v.extend([0, 0, 1, n.len() as u8]);
                        v.extend(n.as_bytes());
                    }
                    ok(v)
                }
                (0, host::OP_DESCRIBE) => {
                    let mut v = vec![0u8];
                    let of = u16::from_le_bytes([p[0], p[1]]);
                    if of == 0 {
                        for c in 0..32u16 {
                            let mut t = c.to_le_bytes().to_vec();
                            t.extend(format!("GPIO{c}").as_bytes());
                            v.extend(msg::tlv(host::TAG_CHANNEL_NAME, &t));
                        }
                    } else if of >= 2 {
                        let f = &fns[of as usize - 2];
                        for role in 0..f.most {
                            let mut t = vec![role, 0, 0];
                            t.extend(f.pins.to_le_bytes());
                            v.extend(msg::tlv(D_ROLE_CHANNELS, &t));
                        }
                        for (m, samples, segments) in &f.modes {
                            let mut t = vec![*m];
                            t.extend(samples.to_le_bytes());
                            t.extend(segments.to_le_bytes());
                            v.extend(msg::tlv(D_MODE, &t));
                        }
                        let mut t = f.range.0.to_le_bytes().to_vec();
                        t.extend(f.range.1.to_le_bytes());
                        v.extend(msg::tlv(D_RATE_RANGE, &t));
                        v.extend(msg::tlv(D_CHANNELS, &[f.most]));
                        let mut t = f.trigger.0.to_le_bytes().to_vec();
                        t.extend(f.trigger.1.to_le_bytes());
                        t.push(0);
                        v.extend(msg::tlv(D_TRIGGER, &t));
                    }
                    ok(v)
                }
                (1, host::OP_PLAN_APPLY) if refuse_plan => (msg::REJECTED, msg::UNAVAILABLE, vec![]),
                (1, host::OP_PLAN_APPLY) => {
                    let t = msg::split_tlvs(p).unwrap();
                    let f = &fns[u16::from_le_bytes([t[0].1[0], t[0].1[1]]) as usize - 2];
                    let ports = t
                        .iter()
                        .filter(|_| f.port > 0)
                        .map(|(_, v)| u16::from_le_bytes([v[3], v[4]]) / f.port);
                    if ports.clone().min() != ports.max() {
                        return (msg::REJECTED, msg::UNSUPPORTED, vec![]);
                    }
                    planned = t.len() as u32;
                    ok(vec![])
                }
                (1, host::OP_PLAN_RELEASE) => {
                    planned = 0;
                    ok(vec![])
                }
                (f, capture::OP_QUERY) if f >= 2 => {
                    let Some(q) = fns[f as usize - 2].query else {
                        return (msg::REJECTED, msg::UNKNOWN_OPERATION, vec![]);
                    };
                    let t = msg::split_tlvs(p).unwrap();
                    let u = |tag: u8| msg::first(&t, tag).map(|v| u32_at(v, 0) as u32);
                    let mode = msg::first(&t, 1).unwrap()[0];
                    assert!(planned > 0, "a query needs a plan");
                    let (rate, kept, w, buffer) = q(mode, u(2).unwrap(), planned, msg::first(&t, 5).is_some());
                    let mut v = rate.to_le_bytes().to_vec();
                    v.extend(1u32.to_le_bytes());
                    let mut a = msg::tlv(1, &v);
                    a.extend(msg::tlv(2, &[w as u8, 0]));
                    if mode == capture::STREAMING {
                        a.extend(msg::tlv(
                            0x16,
                            &((rate as u64 * w as u64).div_ceil(8) as u32).to_le_bytes(),
                        ));
                        a.extend(msg::tlv(0x14, &buffer.to_le_bytes()));
                    } else {
                        a.extend(msg::tlv(3, &kept.min(u(3).unwrap()).to_le_bytes()));
                    }
                    ok(a)
                }
                _ => ok(vec![0; 8]),
            }
        };
        let mut answer = answer;
        let t = Transport::scripted(
            move |data: &[u8]| {
                let mut out = vec![];
                let mut at = 0;
                while at + 2 <= data.len() {
                    let len = u16::from_le_bytes([data[at], data[at + 1]]) as usize;
                    let m = &data[at + 2..at + 2 + len];
                    at += 2 + len;
                    let (fn_, op) = (u16::from_le_bytes([m[3], m[4]]), m[5]);
                    log.lock().unwrap().push((fn_, op));
                    let (a, b, payload) = answer(fn_, op, &m[msg::REQUEST_HEADER..]);
                    let mut r = vec![msg::ROLE_RESULT, m[1], m[2], a, b];
                    r.extend(payload);
                    let mut chunk = (r.len() as u16).to_le_bytes().to_vec();
                    chunk.extend(r);
                    out.push(chunk);
                }
                out
            },
            true,
        );
        let mut h = Host::new(Link::new(t));
        h.link.t.bytes_per_s = Some(usb_bytes_per_s("vendor", Some(nusb::Speed::High)));
        (h, ops)
    }

    fn caps_of(fns: Vec<Fn_>, speed: nusb::Speed) -> Caps {
        let (mut h, ops) = probe(fns, false);
        h.link.t.bytes_per_s = Some(usb_bytes_per_s("vendor", Some(speed)));
        let c = OepDevice::on(h).caps().unwrap();
        let ops = ops.lock().unwrap();
        assert!(
            !ops.iter()
                .any(|(f, op)| *f >= 2 && matches!(*op, capture::OP_CONFIGURE | capture::OP_START)),
            "nothing configured or started: {ops:?}"
        );
        let last = ops.iter().rfind(|(f, _)| *f == 1);
        assert_eq!(last, Some(&(1, host::OP_PLAN_RELEASE)), "the plan let go");
        c
    }

    fn req(lines: usize, rate: u64, samples: u64, mode: Mode) -> Request {
        let l = (0..lines).map(|k| (format!("L{k}"), format!("GPIO{k}"))).collect();
        let mut r = Request::new(l, rate, samples);
        r.mode = mode;
        if mode == Mode::Stream {
            r.samples = 0;
            r.duration_s = Some(1.0);
        }
        r
    }

    /// What the app asks a probe for passes its check: since the capture panel's first day a probe's fastest rate was
    /// read from a tag the describe has not (0x02) and its memory said 0 bytes, so every capture was refused.
    #[test]
    fn a_probe_s_captures_pass_the_check() {
        let c = caps_of(vec![p4()], nusb::Speed::High);
        assert_eq!(c.lines.len(), 32);
        assert_eq!(c.modes, [Mode::OneShot, Mode::Stream, Mode::Repeat]);
        c.check_field(&req(8, 20_000_000, 50_000, Mode::OneShot)).unwrap();
        c.check_field(&req(16, 10_000_000, 0, Mode::Stream)).unwrap();
        let mut r = req(4, 10_000_000, 1000, Mode::Repeat);
        r.segments = Some(10);
        c.check_field(&r).unwrap();
        // past what it takes, on its field
        let e = c.check_field(&req(8, 200_000_000, 1000, Mode::OneShot)).unwrap_err();
        assert_eq!(e.field, Field::Rate);
        let e = c.check_field(&req(8, 100_000, 1000, Mode::OneShot)).unwrap_err();
        assert_eq!(e.field, Field::Rate, "{}", e.reason);
        let e = c.check_field(&req(8, 20_000_000, 100_000, Mode::OneShot)).unwrap_err();
        assert_eq!(e.field, Field::Length, "{}", e.reason);
        assert!(e.reason.contains("65408"), "{}", e.reason);
        // waiting for a trigger it keeps more, up to the rate its copying keeps up with
        let mut r = req(8, 20_000_000, 100_000, Mode::OneShot);
        r.trigger = Some(("L0".into(), "rise".into()));
        c.check_field(&r).unwrap();
        r.rate_hz = 80_000_000;
        assert_eq!(c.check_field(&r).unwrap_err().field, Field::Length);
    }

    /// A stream's fastest by what the link carries, a line count at a time (docs/tutorial.md §3.1: 20 MS/s on 16 lines,
    /// 40 on 8, 160 on 2).
    #[test]
    fn a_probe_s_stream_goes_as_fast_as_its_link_carries_the_lines() {
        let c = caps_of(vec![p4()], nusb::Speed::High);
        let most = |n| c.ceiling(Mode::Stream, n, false).unwrap();
        assert_eq!(
            [16, 9, 8, 4, 2, 1].map(most),
            [20, 20, 40, 80, 160, 160].map(|m| m * 1_000_000)
        );
        // the probe itself takes more: asked for by hand it is not refused
        assert_eq!(c.max_rate(16, true), Some(160_000_000));
        // on full speed
        let c = caps_of(vec![p4()], nusb::Speed::Full);
        assert_eq!(c.ceiling(Mode::Stream, 8, false), Some(1_000_000));
        // in its memory the link does not count, waiting for a trigger its copying does
        assert_eq!(c.ceiling(Mode::OneShot, 16, false), Some(160_000_000));
        assert_eq!(c.ceiling(Mode::OneShot, 16, true), Some(50_000_000));
    }

    /// Two logic functions are one device: the slow one's one-shot and its triggers, the fast one's stream.
    #[test]
    fn a_probe_of_two_logic_functions_has_both_s_modes() {
        let c = caps_of(vec![sampler(), uhsif()], nusb::Speed::Super);
        assert_eq!(c.modes, [Mode::OneShot, Mode::Stream, Mode::Repeat]);
        assert_eq!(c.max_rate(8, false), Some(300_000));
        assert_eq!(c.max_rate(16, false), None);
        assert_eq!(c.ceiling(Mode::Stream, 16, false), Some(200_000_000));
        assert_eq!(
            (c.min_rate(Mode::OneShot), c.min_rate(Mode::Stream)),
            (1_000, 6_250_000)
        );
        assert_eq!(c.triggers.len(), 5);
        // (no query on the slow one: what it declares)
        c.check_field(&req(8, 300_000, 60_000, Mode::OneShot)).unwrap();
        assert!(c.check_field(&req(8, 300_000, 60_001, Mode::OneShot)).is_err());
        // each takes the lines it has: the fast one's are the upper sixteen
        let up = |mode, rate, n| {
            let mut r = req(8, rate, n, mode);
            for (k, c) in r.channels.iter_mut().enumerate() {
                c.1 = format!("GPIO{}", 16 + k);
            }
            r
        };
        c.check_field(&up(Mode::Stream, 100_000_000, 0)).unwrap();
        c.check_field(&up(Mode::OneShot, 300_000, 60_000)).unwrap();
        let e = c.check_field(&req(8, 100_000_000, 0, Mode::Stream)).unwrap_err();
        assert_eq!(e.field, Field::Lines);
        assert!(
            e.reason.contains("GPIO0:") && e.reason.contains("GPIO16"),
            "{}",
            e.reason
        );
        assert!(c.does(Mode::OneShot, ["GPIO0", "GPIO16"].into_iter()));
        assert!(!c.does(Mode::Stream, ["GPIO0", "GPIO16"].into_iter()));
        // one that only streams has neither a memory nor a trigger
        let c = caps_of(vec![uhsif()], nusb::Speed::Super);
        assert!(c.memory.is_none() && c.triggers.is_empty() && c.modes == [Mode::Stream]);
    }

    /// A CH32's sampler reads the pins of one port: which lines go together is asked of its plan, a mix refused before
    /// anything is started, and said with what to choose from. One that takes any is asked once.
    #[test]
    fn the_lines_that_go_together_are_learned() {
        let ports = Fn_ { port: 12, ..sampler() };
        let c = caps_of(vec![ports, uhsif()], nusb::Speed::Super);
        let sets = c.together(Mode::OneShot);
        assert_eq!(sets.iter().map(|s| s.len()).collect::<Vec<_>>(), [12, 12, 8]);
        assert_eq!((&*sets[1][0], &*sets[2][7]), ("GPIO12", "GPIO31"));
        assert!(c.together(Mode::Stream).is_empty());
        c.check_field(&req(8, 100_000, 1000, Mode::OneShot)).unwrap();
        let mut r = req(3, 100_000, 1000, Mode::OneShot);
        r.channels[2].1 = "GPIO30".into();
        let e = c.check_field(&r).unwrap_err();
        assert_eq!(e.field, Field::Lines);
        assert!(
            e.reason.contains("GPIO0 and GPIO30") && e.reason.contains("GPIO0-GPIO11 / GPIO12-GPIO23 / GPIO24-GPIO31"),
            "{}",
            e.reason
        );
        assert!(!c.does(Mode::OneShot, ["GPIO0", "GPIO30"].into_iter()));
        assert!(c.does(Mode::OneShot, ["GPIO24", "GPIO30"].into_iter()));
        // any with any: two plans, and it let go
        let (mut h, ops) = probe(vec![p4()], false);
        let d = functions(&mut h, capture::NAME).remove(0);
        ops.lock().unwrap().clear();
        assert!(together(&mut h, &d).unwrap().is_empty());
        let plans: Vec<u8> = ops.lock().unwrap().iter().filter(|o| o.0 == 1).map(|o| o.1).collect();
        assert_eq!(plans, [host::OP_PLAN_APPLY, host::OP_PLAN_APPLY, host::OP_PLAN_RELEASE]);
        // every plan refused for another reason (its pins in use): nothing is claimed
        let (h, _) = probe(vec![Fn_ { port: 12, ..sampler() }], true);
        assert!(OepDevice::on(h).caps().unwrap().together(Mode::OneShot).is_empty());
    }

    /// A part bounded by its time (an ESP32's sampler: 0.2 s): as many samples as that is at the rate.
    #[test]
    fn a_part_bounded_by_its_time_is_shorter_at_a_lower_rate() {
        let f = Fn_ {
            query: Some(|_, rate, _, _| (rate, (rate / 5).min(60_000), 8, 0)),
            ..sampler()
        };
        let c = caps_of(vec![f], nusb::Speed::Full);
        let m = c.memory.as_ref().unwrap();
        for trigger in [false, true] {
            let at = |hz| m.part_samples(Mode::OneShot, 8, trigger, hz, 1);
            assert_eq!([300_000, 100_000, 30_000].map(at), [60_000, 20_000, 6_000].map(Some));
        }
        // one bounded by its samples keeps them all at any rate
        let c = caps_of(vec![p4()], nusb::Speed::High);
        assert!(c.memory.unwrap().held.iter().all(|h| h.seconds.is_none()));
    }

    /// The plan refused (a pin taken): the declaration, one number whatever the lines.
    #[test]
    fn a_probe_that_refuses_the_plan_keeps_what_it_declares() {
        let (h, _) = probe(vec![p4()], true);
        let c = OepDevice::on(h).caps().unwrap();
        assert_eq!(c.max_rate(16, true), Some(160_000_000));
        assert_eq!(c.ceiling(Mode::Stream, 16, false), Some(20_000_000));
        assert_eq!(
            c.memory.unwrap().part_samples(Mode::OneShot, 8, false, 1_000_000, 1),
            Some(16 << 23)
        );
    }
}
