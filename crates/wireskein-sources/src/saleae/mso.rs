//! A Logic MSO: an oscilloscope with logic probes, through the same server (its own one, run without a window; Logic
//! 2 itself does not take it), by the same published interface, with settings of its own.
//!
//! Its lines: `A0` to `A3`, the oscilloscope's inputs as voltages; `S0` to `S3`, the same inputs as logic lines, made
//! by the device of their voltage; `P0.0` and on, the lines of the logic probe on port 0. A logic line has no rate of
//! its own there (its changes come with their times): a request's is how finely they are kept.

use super::{Seen, analog_rate, asked};
use crate::grpc::{Message, field, fields};
use serde_json::json;
use wireskein_capture::driver::{LineCap, OptionCap, OptionKind, Thresholds};
use wireskein_capture::{Error, Request, Result};

/// The oscilloscope's inputs (two on the smallest: the server refuses the others there).
const INPUTS: u32 = 4;
/// The lines of a probe.
const PROBE: u32 = 4;
/// A probe of one wire a line, one of two.
const SINGLE: u64 = 1;
const PAIR: u64 = 2;
/// Volts a logic line of an oscilloscope's input is let ring by at its threshold, each way.
const RING_V: f64 = 0.1;
/// What a threshold may be, volts (the server refuses one its probe or range does not reach).
pub(super) const THRESHOLDS: Thresholds = Thresholds::Range {
    min: -50.0,
    max: 50.0,
    step: 0.01,
};
/// The threshold unless set.
const THRESHOLD_V: f64 = 1.65;

/// What a line's id names.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Line {
    /// an input's voltage
    Volts(u32),
    /// an input as a logic line
    Input(u32),
    /// a probe's: its port, its line
    Probe(u32, u32),
}

pub(super) fn line(id: &str) -> Result<Line> {
    let no = || Error::Value(format!("{id}: no such line on this device"));
    let n = |t: &str| t.parse::<u32>().map_err(|_| no());
    let (kind, rest) = id.split_at_checked(1).ok_or_else(no)?;
    match kind {
        "A" => Ok(Line::Volts(n(rest)?)),
        "S" => Ok(Line::Input(n(rest)?)),
        "P" => {
            let (port, k) = rest.split_once('.').ok_or_else(no)?;
            Ok(Line::Probe(n(port)?, n(k)?))
        }
        _ => Err(no()),
    }
}

/// A logic line's number in a recording: the inputs, then the probes port by port.
pub(super) fn pin(id: &str) -> Result<u16> {
    Ok(match line(id)? {
        Line::Volts(k) | Line::Input(k) => k,
        Line::Probe(port, k) => INPUTS + port * PROBE + k,
    } as u16)
}

/// The logic probes on a device's ports, as the server tells them: (port, its kind).
pub(super) fn probes(device: &[u8]) -> Vec<(u32, u64)> {
    let info = field(device, 4).map_or(&[][..], |f| f.bytes());
    let one = |b: &[u8]| {
        let n = |k| field(b, k).map_or(0, |f| f.int());
        (n(1) as u32, n(2))
    };
    fields(info)
        .iter()
        .filter(|f| f.0 == 1)
        .map(|f| one(f.1.bytes()))
        .collect()
}

pub(super) fn lines(probes: &[(u32, u64)]) -> Vec<LineCap> {
    let logic = |id| LineCap { id, analog: false };
    let of = |p: &(u32, u64)| (0..PROBE).map(|k| format!("P{}.{k}", p.0)).collect::<Vec<_>>();
    (0..INPUTS)
        .map(|k| logic(format!("S{k}")))
        .chain(probes.iter().flat_map(of).map(logic))
        .chain((0..INPUTS).map(|k| LineCap {
            id: format!("A{k}"),
            analog: true,
        }))
        .collect()
}

pub(super) fn options() -> Vec<OptionCap> {
    let volts = |key: &str, label: &str, min, max, own: f64, help: &str| {
        OptionCap::new(key, label, OptionKind::Float { min, max }, json!(own), "V", help)
    };
    vec![
        volts(
            "range_v",
            "Input range",
            0.001,
            1000.0,
            10.0,
            "The full height of what the voltage lines take in, at the probe's tip. The device takes the nearest it has.",
        ),
        volts(
            "offset_v",
            "Middle of the range",
            -1000.0,
            1000.0,
            2.5,
            "The voltage at the middle of the range: 2.5 V in a range of 10 V takes -2.5 to 7.5 V.",
        ),
        OptionCap::new(
            "probe",
            "Probe",
            OptionKind::Float {
                min: 0.001,
                max: 10_000.0,
            },
            json!(10.0),
            "",
            "How many times the probe divides the voltage: 10 for the probes that come with it.",
        ),
        OptionCap::new(
            "ac",
            "AC coupling",
            OptionKind::Bool,
            json!(false),
            "",
            "Only what changes of a voltage is taken: its steady part is left out.",
        ),
        OptionCap::new(
            "bandwidth_limit",
            "Bandwidth limit",
            OptionKind::Bool,
            json!(false),
            "",
            "The device's own filter against fast noise.",
        ),
    ]
}

/// A line as the server's `MsoChannel`.
fn channel(l: Line) -> Message {
    let input = |k: u32, kind| Message::default().int(1, k as u64).int(2, kind);
    match l {
        Line::Volts(k) => Message::default().bytes(1, &input(k, 1).0),
        Line::Input(k) => Message::default().bytes(1, &input(k, 2).0),
        Line::Probe(port, k) => Message::default().bytes(2, &Message::default().int(1, port as u64).int(2, k as u64).0),
    }
}

/// One line as the server's `MsoChannels`.
pub(super) fn channels(id: &str) -> Result<Message> {
    Ok(Message::default().bytes(1, &channel(line(id)?).0))
}

/// The published `MsoDeviceConfiguration` of a request.
fn device(seen: &Seen, req: &Request) -> Result<Message> {
    let number = |k: &str, own: f64| req.options.get(k).and_then(|v| v.as_f64()).unwrap_or(own);
    let on = |k: &str| req.options.get(k).and_then(|v| v.as_bool()).unwrap_or(false);
    let at = req.threshold_v.unwrap_or(THRESHOLD_V);
    let least = req.glitch_filter_ns.unwrap_or(0) as f64 * 1e-9;
    let mut scope = Message::default();
    for (_, id, _) in &req.analog {
        let Line::Volts(k) = line(id)? else {
            return Err(Error::Value(format!("{id}: a logic line, not a voltage")));
        };
        let one = Message::default()
            .int(1, k as u64)
            .double(2, number("range_v", 10.0))
            .double(3, number("offset_v", 2.5))
            .double(4, number("probe", 10.0))
            .int(5, 1 + u64::from(on("ac")))
            .int(6, 1 + u64::from(on("bandwidth_limit")));
        scope = scope.bytes(1, &one.0);
    }
    let mut ports: Vec<(u32, Vec<u32>)> = vec![];
    for (_, id) in &req.channels {
        match line(id)? {
            Line::Input(k) => {
                let one = Message::default()
                    .int(1, k as u64)
                    .double(2, at + RING_V)
                    .double(3, at - RING_V)
                    .double(5, least);
                scope = scope.bytes(2, &one.0);
            }
            Line::Probe(port, k) => match ports.iter_mut().find(|p| p.0 == port) {
                Some(p) => p.1.push(k),
                None => ports.push((port, vec![k])),
            },
            Line::Volts(_) => return Err(Error::Value(format!("{id}: a voltage, not a logic line"))),
        }
    }
    if !req.analog.is_empty() {
        scope = scope.int(3, analog_rate(req));
    }
    let mut out = Message::default();
    if !scope.0.is_empty() {
        out = out.bytes(1, &scope.0);
    }
    for (port, ks) in ports {
        let one = |k: &u32| Message::default().int(1, *k as u64).double(3, least);
        let set = Message::default().int(1, port as u64);
        out = match seen.probes.iter().find(|p| p.0 == port).map(|p| p.1) {
            Some(SINGLE) => {
                let all = ks
                    .iter()
                    .fold(Message::default().double(1, at), |m, k| m.bytes(2, &one(k).0));
                out.bytes(2, &set.bytes(2, &all.0).0)
            }
            // (0 V between the two wires, 200 mV about it)
            Some(PAIR) => {
                let all = ks
                    .iter()
                    .fold(Message::default(), |m, k| m.bytes(1, &one(k).int(4, 1).int(5, 1).0));
                out.bytes(2, &set.bytes(3, &all.0).0)
            }
            _ => {
                return Err(Error::Value(format!(
                    "P{port}: no logic probe this knows is on that port"
                )));
            }
        };
    }
    Ok(out)
}

/// The published `MsoTriggerCaptureMode` of a request with a trigger, `seconds` long.
fn triggered(req: &Request, name: &str, kind: &str, seconds: f64) -> Result<Message> {
    // (samples are counted at the logic lines' rate, or the voltages' where there are only those)
    let (rate, whole) = match req.channels.is_empty() {
        true => (analog_rate(req), req.analog_samples.unwrap_or(req.samples)),
        false => (req.rate_hz, req.samples),
    };
    let before = req.pretrigger.unwrap_or(0).min(whole) as f64 / rate.max(1) as f64;
    let edge = if kind == "rise" { 1 } else { 2 };
    let m = Message::default().double(1, before).double(2, seconds - before);
    if let Some((_, id)) = req.channels.iter().find(|c| c.0 == name) {
        let t = Message::default().int(1, edge).bytes(2, &channel(line(id)?).0);
        return Ok(m.bytes(3, &t.0));
    }
    let id = req.analog.iter().find(|a| a.0 == name).map_or("", |a| a.1.as_str());
    let (Line::Volts(k), Some(v), "rise" | "fall") = (line(id)?, req.trigger_volts, kind) else {
        return Err(Error::Value(format!(
            "saleae: a trigger on a voltage is NAME:rise:VOLTS or NAME:fall:VOLTS, not {kind}"
        )));
    };
    let range = req.options.get("range_v").and_then(|v| v.as_f64()).unwrap_or(10.0);
    let t = Message::default()
        .bytes(1, &Message::default().int(1, k as u64).int(2, 1).0)
        .double(2, v)
        .double(3, range * 0.02)
        .bytes(4, &Message::default().int(1, edge).0);
    Ok(m.bytes(4, &t.0))
}

/// The published `StartCaptureRequest` of a request.
pub(super) fn start(seen: &Seen, req: &Request) -> Result<Message> {
    let buffer = req.options.get("buffer_mb").and_then(|v| v.as_u64()).unwrap_or(0);
    let how = Message::default().int(1, buffer);
    let how = match (&req.trigger, asked(req)) {
        (Some((name, kind)), Some(s)) => how.bytes(5, &triggered(req, name, kind, s)?.0),
        (None, Some(s)) => how.bytes(3, &Message::default().double(1, super::longer(s)).0),
        (_, None) => how.bytes(2, &[]),
    };
    let m = Message::default().text(1, &seen.id).bytes(4, &device(seen, req)?.0);
    Ok(m.bytes(3, &how.0))
}
