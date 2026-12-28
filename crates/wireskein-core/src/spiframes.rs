//! Parts on SPI that are spoken to in words of their own, not a table's commands or plain registers: a strip of LEDs with
//! a clock (APA102), a touch panel (XPT2046), a port expander (MCP23S17), LED digits with keys (TM1638), an NFC reader
//! (PN532), stepper motor drivers (TMC2130, TMC5160), a platinum thermometer's converter (MAX31865) and an Ethernet
//! controller (ENC28J60); more of them in `spichips`, `spimore`, `spiextra` and `spimotor`. Each is told where every transfer is one
//! of its own; the Python engine has none of them.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value, json};

use crate::devices::{Match, device, name as named};
use crate::modules::{Said, val};
use crate::pulse::hex;
use crate::spiparts::Lines;
use crate::{spichips, spiextra, spimore, spimotor};

/// What the transfers are to a part: how sure, by what, and what each says (none: an empty one).
pub(crate) struct Told {
    pub device: Option<&'static str>,
    pub level: &'static str,
    pub evidence: Map<String, Value>,
    pub said: Vec<Option<(String, Vec<Value>)>>,
    /// Those said of more transfers than one, by the first: the last.
    pub last: BTreeMap<usize, usize>,
}

impl Told {
    /// Every transfer read (`of`: its words); None where one is not the part's.
    pub fn each(f: &[Vec<u8>], mut of: impl FnMut(usize, &[u8]) -> Option<(String, Vec<Value>)>) -> Option<Self> {
        let mut said = vec![];
        for (i, b) in f.iter().enumerate() {
            said.push(if b.is_empty() { None } else { Some(of(i, b)?) });
        }
        Some(Told {
            device: None,
            level: "consistent",
            evidence: Map::new(),
            said,
            last: BTreeMap::new(),
        })
    }

    /// A part by its own name, each transfer's words with it.
    pub fn of(device: &'static str, said: Vec<Option<(String, Vec<Value>)>>) -> Self {
        Told {
            device: Some(device),
            level: "consistent",
            evidence: Map::new(),
            said,
            last: BTreeMap::new(),
        }
    }

    pub fn identified(mut self, by: &str, what: Value) -> Self {
        self.level = "identified";
        self.evidence.insert(by.into(), what);
        self
    }
}

type Reader = fn(&toml::Table, &[Vec<u8>], &[Vec<u8>]) -> Option<Told>;

const READERS: [(&str, Reader); 35] = [
    ("led_strip", led_strip),
    ("touch", touch),
    ("spi_ports", ports),
    ("digits_keys", digits_keys),
    ("nfc_spi", nfc),
    ("motor_driver", motor_driver),
    ("rtd", rtd),
    ("ethernet_banks", ethernet),
    ("game_pad", game_pad),
    ("clock_3wire", spichips::clock_3wire),
    ("spi_memory", spichips::spi_memory),
    ("adc_ranges", spichips::adc_ranges),
    ("dac", spichips::dac),
    ("adjustable", spichips::adjustable),
    ("angle", spichips::angle),
    ("wave_generator", spichips::wave_generator),
    ("thermocouple", spimore::thermocouple),
    ("adc_registers", spimore::adc_registers),
    ("adc_inputs", spimore::adc_inputs),
    ("clock_spi", spimore::clock_spi),
    ("synthesizer", crate::spimore::synthesizer),
    ("avr_programming", crate::spimore::avr_programming),
    ("sound_decoder", spimore::sound_decoder),
    ("adjustable_registers", spiextra::adjustable_registers),
    ("sine_generator", spiextra::sine_generator),
    ("led_driver", spiextra::led_driver),
    ("video_text", spiextra::video_text),
    ("uwb", spiextra::uwb),
    ("can_fd", spiextra::can_fd),
    ("adc_frames", spiextra::adc_frames),
    ("adc_body", spiextra::adc_body),
    ("battery_cells", spiextra::battery_cells),
    ("stepper_commands", spimotor::stepper_commands),
    ("gate_driver", spimotor::gate_driver),
    ("adc_status", spimotor::adc_status),
];

/// Whether packs of this kind are read here.
pub(crate) fn reads(kind: &str) -> bool {
    READERS.iter().any(|r| r.0 == kind)
}

/// The transfers as the pack's part, each line tried as the one it is sent on, the answers on another.
pub(crate) fn read(kind: &str, p: &toml::Table, lines: &Lines, spans: &[(i64, i64)]) -> Option<Match> {
    let (_, reader) = READERS.iter().find(|r| r.0 == kind)?;
    // (what is sent is the same in every bit: that line does not move, and only the answers are there)
    if let Some((pin, r)) = answers_alone(lines) {
        return [0x00, 0xFF]
            .iter()
            .filter(|_| TOLD_BY_ANSWERS.contains(&kind))
            .find_map(|&level| {
                let f: Vec<Vec<u8>> = r.iter().map(|b| vec![level; b.len()]).collect();
                Some(matched(reader(p, &f, r)?, r, "answer_pin", pin, p, spans))
            });
    }
    lines.iter().find_map(|(pin, f)| {
        let r = lines.iter().rfind(|(l, _)| *l != pin);
        let r = r.map(|(_, v)| v.as_slice()).unwrap_or(&[]);
        Some(matched(reader(p, f, r)?, f, "command_pin", pin, p, spans))
    })
}

/// The kinds that what is answered tells, whatever they are asked.
const TOLD_BY_ANSWERS: [&str; 3] = ["angle", "clock_spi", "adc_frames"];

/// The bus's only data line, where its name says that it is the one that answers.
pub(crate) fn answers_alone(lines: &Lines) -> Option<(&str, &[Vec<u8>])> {
    let (pin, r) = lines.iter().next().filter(|_| lines.len() == 1)?;
    (crate::named::direction(pin) == Some("miso")).then_some((pin, r))
}

/// The part as a match: its messages, each with its transfer's bytes on `pin` (`which`: it sends, or answers).
fn matched(told: Told, f: &[Vec<u8>], which: &str, pin: &str, p: &toml::Table, spans: &[(i64, i64)]) -> Match {
    let messages: Vec<Value> = (told.said.into_iter().enumerate())
        .filter_map(|(i, x)| {
            let (text, values) = x?;
            let last = told.last.get(&i).copied().unwrap_or(i);
            let (s, e) = (spans[i].0, spans[last].1);
            let mut m = json!({"s": s, "e": e, "frame": i, "value": hex(&f[i..=last].concat()), "text": text});
            if !values.is_empty() {
                m["values"] = values.into();
            }
            Some(m)
        })
        .collect();
    let mut evidence = told.evidence;
    evidence.insert(which.into(), json!(pin));
    evidence.insert("readings".into(), json!(messages.len()));
    evidence.insert("pack".into(), json!(p["_file"].as_str()));
    Match {
        device: told.device.map_or_else(|| named(device(p)), String::from),
        level: told.level,
        evidence,
        messages,
    }
}

pub(crate) fn answer(r: &[Vec<u8>], i: usize) -> &[u8] {
    r.get(i).map(Vec::as_slice).unwrap_or(&[])
}

/// Whether the parts' bytes come the lowest bit first, read here the other way: they are turned, by `first` (whether a
/// first byte is one of the part's).
fn turned(f: &[Vec<u8>], r: &[Vec<u8>], first: impl Fn(u8) -> bool) -> Option<[Vec<Vec<u8>>; 2]> {
    let turn =
        |v: &[Vec<u8>]| -> Vec<Vec<u8>> { v.iter().map(|b| b.iter().map(|x| x.reverse_bits()).collect()).collect() };
    let fits = |v: &[Vec<u8>]| v.iter().filter_map(|b| b.first()).all(|&b| first(b));
    if fits(f) {
        return Some([f.to_vec(), r.to_vec()]);
    }
    let f = turn(f);
    fits(&f).then(|| [f, turn(r)])
}

/// The LEDs of a strip told at once, at least, where that is all there is of it.
const LEDS_ONCE: usize = 8;
const COLOURS_SHOWN: usize = 8;

/// LEDs with a clock line (APA102, SK9822): 32 zeros, then for each LED three ones, its brightness (0 to 31) and blue,
/// green and red; clocks after the last, ones or zeros, take it through the strip.
fn led_strip(_: &toml::Table, f: &[Vec<u8>], _: &[Vec<u8>]) -> Option<Told> {
    let sent: Vec<&[u8]> = f.iter().filter(|b| !b.is_empty()).map(Vec::as_slice).collect();
    let len = sent.first()?.len();
    let words = |b: &[u8]| -> Option<Vec<[u8; 4]>> {
        let rest = b.strip_prefix(&[0; 4])?;
        let leds: Vec<[u8; 4]> = (rest.as_chunks::<4>().0.iter())
            .take_while(|w| w[0] >= 0xE0)
            .copied()
            .collect();
        let end = &rest[4 * leds.len()..];
        (!leds.is_empty() && (end.iter().all(|x| *x == 0) || end.iter().all(|x| *x == 0xFF))).then_some(leds)
    };
    let all: Vec<Vec<[u8; 4]>> = sent
        .iter()
        .map(|b| words(b).filter(|_| b.len() == len))
        .collect::<Option<_>>()?;
    // (what ends it is ones, as a white LED is: those after the last that is anything else in any transfer are the end)
    let lit = |v: &Vec<[u8; 4]>| v.iter().rposition(|w| *w != [0xFF; 4]).map(|k| k + 1);
    let n = all.iter().filter_map(lit).max()?;
    if n * all.len() < LEDS_ONCE || (all.len() < 2 && n < LEDS_ONCE) {
        return None;
    }
    let mut told = Told::each(f, |_, b| {
        let leds = words(b)?;
        let bright: BTreeSet<u8> = leds.iter().take(n).map(|w| w[0] & 31).collect();
        let same = bright.len() == 1;
        let mut runs: Vec<(String, usize)> = vec![];
        for w in leds.iter().take(n) {
            let mut c = format!("#{:02x}{:02x}{:02x}", w[3], w[2], w[1]);
            if !same {
                c += &format!(" at {}/31", w[0] & 31);
            }
            match runs.last_mut() {
                Some(l) if l.0 == c => l.1 += 1,
                _ => runs.push((c, 1)),
            }
        }
        let shown: Vec<String> = (runs.iter().take(COLOURS_SHOWN))
            .map(|(c, k)| if *k > 1 { format!("{k} x {c}") } else { c.clone() })
            .collect();
        let more = if runs.len() > COLOURS_SHOWN { ", ..." } else { "" };
        let at = match bright.first() {
            Some(b) if same && *b < 31 => format!(" at {b}/31"),
            _ => String::new(),
        };
        let s = if n == 1 { "" } else { "s" };
        Some((format!("{n} LED{s}{at}: {}{more}", shown.join(", ")), vec![]))
    })?;
    told.evidence.insert("leds".into(), json!(n));
    Some(told)
}

/// A conversion's control byte: a one, which input (three bits), 12 bits or 8, against what, and how it rests.
const TOUCH_X: u8 = 5;
const TOUCH_Y: u8 = 1;
const PRESSED: i32 = 300;
/// Conversions at least, and different answers.
const CONVERSIONS: usize = 4;
const ANSWERS: usize = 3;

/// A transfer's conversions: a control byte, then sixteen clocks with the 12 bits after a zero, the next one's control
/// byte in the last eight of them or after them.
fn conversions(f: &[u8], r: &[u8]) -> Option<Vec<(u8, u16)>> {
    let (mut out, mut i) = (vec![], 0);
    while i < f.len() {
        let (c, hi, lo) = (f[i], *r.get(i + 1)?, *r.get(i + 2)?);
        if c & 0x88 != 0x80 || f[i + 1] != 0 || hi & 0x80 != 0 || lo & 7 != 0 {
            return None;
        }
        out.push((c >> 4 & 7, u16::from_be_bytes([hi, lo]) >> 3));
        i += if f[i + 2] == 0 { 3 } else { 2 };
    }
    (!out.is_empty()).then_some(out)
}

/// The controller of a resistive touch panel (XPT2046, ADS7846).
fn touch(_: &toml::Table, f: &[Vec<u8>], r: &[Vec<u8>]) -> Option<Told> {
    let (mut n, mut inputs, mut answers) = (0, BTreeSet::new(), BTreeSet::new());
    let told = Told::each(f, |i, b| {
        let got = conversions(b, answer(r, i))?;
        n += got.len();
        inputs.extend(got.iter().map(|x| x.0));
        answers.extend(got.iter().map(|x| x.1));
        // (one asked again and again: the last, as the panel has settled)
        let of = |k: u8| got.iter().rfind(|x| x.0 == k).map(|x| i32::from(x.1));
        if let (Some(z1), Some(z2)) = (of(3), of(4))
            && z1 + 4095 - z2 < PRESSED
        {
            return Some(("not touched".into(), vec![]));
        }
        let (mut text, mut values) = (vec![], vec![]);
        for (k, what, is) in [
            (TOUCH_X, "x", true),
            (TOUCH_Y, "y", true),
            (3, "z1", false),
            (4, "z2", false),
            (0, "temperature input", false),
            (2, "battery input", false),
            (6, "aux input", false),
            (7, "second temperature input", false),
        ] {
            if let Some(v) = of(k) {
                text.push(format!("{what} {v}"));
                if is {
                    values.push(val(what, v, ""));
                }
            }
        }
        Some((text.join(", "), values))
    })?;
    let both = inputs.contains(&TOUCH_X) && inputs.contains(&TOUCH_Y);
    (n >= CONVERSIONS && both && answers.len() >= ANSWERS).then_some(told)
}

/// Different registers of a part, at least, where no number names it.
const REGISTERS: usize = 3;

/// A port expander's: 0100, its address (three bits), whether it is read; a register's number, then its bytes.
fn ports(p: &toml::Table, f: &[Vec<u8>], r: &[Vec<u8>]) -> Option<Told> {
    /// The first of those that the eight-line part of its kind (MCP23S08) has not.
    const SIXTEEN: u8 = 0x0C;
    let names: BTreeMap<i64, &str> = (p.get("register")?.as_array()?.iter())
        .filter_map(|x| Some((x.get("address")?.as_integer()?, x.get("name")?.as_str()?)))
        .collect();
    let mut seen = BTreeSet::new();
    let told = Told::each(f, |i, b| {
        let &[op, reg, ref sent @ ..] = b else {
            return None;
        };
        if op >> 4 != 4 || sent.is_empty() {
            return None;
        }
        let known = names.get(&i64::from(reg))?;
        seen.insert(reg);
        let read = op & 1 != 0;
        let bytes = if read {
            answer(r, i).get(2..).unwrap_or(&[])
        } else {
            sent
        };
        let chip = match op >> 1 & 7 {
            0 => String::new(),
            a => format!("chip {a}: "),
        };
        let what = if read { "read" } else { "write" };
        Some((
            format!("{chip}{what} {known}: {}", crate::serial::spaced(bytes)),
            vec![],
        ))
    })?;
    (seen.len() >= REGISTERS && seen.iter().any(|x| *x >= SIXTEEN)).then_some(told)
}

/// LED digits and keys on three wires (TM1638): bytes the lowest bit first, the keys answered on the line it is told on.
fn digits_keys(_: &toml::Table, f: &[Vec<u8>], r: &[Vec<u8>]) -> Option<Told> {
    let [f, _] = turned(
        f,
        r,
        |b| matches!(b, 0x40 | 0x42 | 0x44 | 0x46 | 0x80..=0x8F | 0xC0..=0xCF),
    )?;
    let (mut wants, mut written) = (false, false);
    let told = Told::each(&f, |_, b| {
        let text = match *b {
            [c @ (0x40 | 0x44)] => {
                wants = true;
                ["write in a row", "write one place"][usize::from(c == 0x44)].to_string()
            }
            [0x42 | 0x46, ref keys @ ..] if keys.len() == 4 => {
                // (the common board's eight keys: the first input of each of its lines)
                let down: Vec<String> = (0..8)
                    .filter(|k| keys[k % 4] >> (4 * (k / 4)) & 1 != 0)
                    .map(|k| (k + 1).to_string())
                    .collect();
                if keys.iter().all(|x| *x == 0) {
                    "keys: none".into()
                } else if keys.iter().all(|x| x & 0xEE == 0) {
                    format!("keys: {}", down.join(", "))
                } else {
                    format!("keys: 0x{}", hex(keys))
                }
            }
            [0x80..=0x87] => "display off".into(),
            [c @ 0x88..=0x8F] => format!("brightness {}/8", c - 0x87),
            [c @ 0xC0..=0xCF, ref d @ ..] if !d.is_empty() && usize::from(c & 15) + d.len() <= 16 && wants => {
                written = true;
                let at = usize::from(c & 15);
                let of = |odd: usize| -> Vec<(usize, u8)> {
                    (d.iter().enumerate())
                        .filter(|(k, _)| (at + k) % 2 == odd)
                        .map(|(k, x)| ((at + k) / 2 + 1, *x))
                        .collect()
                };
                let (digits, leds) = (of(0), of(1));
                let shown = crate::tm1637::shown(&digits.iter().map(|x| x.1).collect::<Vec<_>>());
                let mut t = vec![];
                match digits.first() {
                    Some(_) if shown.contains('?') => t.push(format!("segments {}", hex(d))),
                    Some((1, _)) if digits.len() > 1 => t.push(format!("\"{shown}\"")),
                    Some((k, _)) => t.push(format!("digit {k}: \"{shown}\"")),
                    None => {}
                }
                let lit: Vec<String> = (leds.iter()).filter(|x| x.1 != 0).map(|x| x.0.to_string()).collect();
                match (&leds[..], lit.is_empty()) {
                    ([(k, _)], true) if digits.is_empty() => t.push(format!("LED {k} off")),
                    ([(k, _)], false) if digits.is_empty() => t.push(format!("LED {k} on")),
                    (_, false) => t.push(format!("LEDs {}", lit.join(" "))),
                    _ => {}
                }
                t.join(", ")
            }
            _ => return None,
        };
        Some((text, vec![]))
    })?;
    written.then_some(told)
}

/// NXP's NFC reader (PN532): what a transfer is (1 written, 2 its state asked, 3 read), then its frames as on a UART;
/// the lowest bit first.
fn nfc(_: &toml::Table, f: &[Vec<u8>], r: &[Vec<u8>]) -> Option<Told> {
    let [f, r] = turned(f, r, |b| (1..=3).contains(&b))?;
    let mut frames = 0;
    let told = Told::each(&f, |i, b| {
        let got = answer(&r, i).get(1..).unwrap_or(&[]);
        let frame = match b[0] {
            2 => {
                let ready = got.first()? & 1 != 0;
                return Some((["not ready", "ready"][usize::from(ready)].into(), vec![]));
            }
            1 => &b[1..],
            _ => got,
        };
        let at = frame.iter().position(|x| *x != 0).unwrap_or(0).saturating_sub(2);
        let Said(_, text, values) = crate::modules::pn532(&frame[at..])?;
        frames += 1;
        Some((text, values))
    })?;
    (frames > 0).then(|| told.identified("crc_passed", json!(frames)))
}

/// Trinamic's stepper motor drivers: a register's number (the highest bit: written) and its 32 bits; what was asked for
/// comes in the next transfer, after a byte of the driver's state.
fn motor_driver(_: &toml::Table, f: &[Vec<u8>], r: &[Vec<u8>]) -> Option<Told> {
    const NAMES: [(u32, &str); 53] = [
        (0x00, "GCONF"),
        (0x01, "GSTAT"),
        (0x02, "IFCNT"),
        (0x03, "SLAVECONF"),
        (0x04, "IOIN"),
        (0x05, "X_COMPARE"),
        (0x06, "OTP_PROG"),
        (0x07, "OTP_READ"),
        (0x08, "FACTORY_CONF"),
        (0x09, "SHORT_CONF"),
        (0x0A, "DRV_CONF"),
        (0x0B, "GLOBAL_SCALER"),
        (0x0C, "OFFSET_READ"),
        (0x10, "IHOLD_IRUN"),
        (0x11, "TPOWERDOWN"),
        (0x12, "TSTEP"),
        (0x13, "TPWMTHRS"),
        (0x14, "TCOOLTHRS"),
        (0x15, "THIGH"),
        (0x20, "RAMPMODE"),
        (0x21, "XACTUAL"),
        (0x22, "VACTUAL"),
        (0x23, "VSTART"),
        (0x24, "A1"),
        (0x25, "V1"),
        (0x26, "AMAX"),
        (0x27, "VMAX"),
        (0x28, "DMAX"),
        (0x2A, "D1"),
        (0x2B, "VSTOP"),
        (0x2C, "TZEROWAIT"),
        (0x2D, "XTARGET"),
        (0x33, "VDCMIN"),
        (0x34, "SW_MODE"),
        (0x35, "RAMP_STAT"),
        (0x36, "XLATCH"),
        (0x38, "ENCMODE"),
        (0x39, "X_ENC"),
        (0x3A, "ENC_CONST"),
        (0x3B, "ENC_STATUS"),
        (0x3C, "ENC_LATCH"),
        (0x68, "MSLUTSEL"),
        (0x69, "MSLUTSTART"),
        (0x6A, "MSCNT"),
        (0x6B, "MSCURACT"),
        (0x6C, "CHOPCONF"),
        (0x6D, "COOLCONF"),
        (0x6E, "DCCTRL"),
        (0x6F, "DRV_STATUS"),
        (0x70, "PWMCONF"),
        (0x71, "PWM_SCALE"),
        (0x72, "PWM_AUTO"),
        (0x73, "LOST_STEPS"),
    ];
    const IOIN: u8 = 0x04;
    /// Those a program sets whatever it does.
    const SET_UP: [u8; 3] = [0x00, 0x10, 0x6C];
    let known = |a: u8| match a {
        0x60..=0x67 => Some(format!("MSLUT[{}]", a & 7)),
        _ => NAMES.iter().find(|x| x.0 == u32::from(a)).map(|x| x.1.to_string()),
    };
    // (what a register's bits are, those that people set and look for)
    let means = |a: u8, v: u32| -> String {
        let bits = |of: &[(u32, &str)]| -> Vec<String> {
            of.iter()
                .filter(|x| v >> x.0 & 1 != 0)
                .map(|x| x.1.to_string())
                .collect()
        };
        let said = match a {
            0x01 => bits(&[(0, "was reset"), (1, "driver error"), (2, "charge pump undervoltage")]),
            0x10 => vec![format!("hold {}/32, run {}/32", (v & 31) + 1, (v >> 8 & 31) + 1)],
            0x6C if v & 15 == 0 => vec!["driver off".into()],
            0x6C if v >> 24 & 15 <= 8 => vec![format!("{} microsteps", 256 >> (v >> 24 & 15))],
            0x6F => bits(&[
                (25, "too hot, off"),
                (26, "hot"),
                (27, "short to ground A"),
                (28, "short to ground B"),
                (29, "open load A"),
                (30, "open load B"),
                (31, "standing still"),
            ]),
            _ => vec![],
        };
        if said.is_empty() {
            String::new()
        } else {
            format!(" ({})", said.join(", "))
        }
    };
    let (mut asked, mut version, mut seen): (Option<u8>, Option<u8>, _) = (None, None, BTreeSet::new());
    let mut told = Told::each(f, |i, b| {
        let &[a, d3, d2, d1, d0] = b else { return None };
        let reg = a & 0x7F;
        let what = known(reg)?;
        seen.insert(reg);
        let mut t = if a & 0x80 != 0 {
            let v = u32::from_be_bytes([d3, d2, d1, d0]);
            format!("write {what}: {v:08x}{}", means(reg, v))
        } else {
            format!("read {what}")
        };
        if let (Some(q), &[_, a3, a2, a1, a0]) = (asked.take(), answer(r, i)) {
            let v = u32::from_be_bytes([a3, a2, a1, a0]);
            if q == IOIN && ![0, 0xFF].contains(&a3) {
                version = Some(a3);
            }
            t += &format!("; {} is {v:08x}{}", known(q)?, means(q, v));
        }
        asked = (a & 0x80 == 0).then_some(reg);
        Some((t, vec![]))
    })?;
    match version {
        Some(v @ (0x11 | 0x30)) => {
            told.device = Some(if v == 0x11 {
                "TMC2130 / TMC5130"
            } else {
                "TMC5160 / TMC2160"
            });
            Some(told.identified("identity", json!([format!("version {v:#04x}")])))
        }
        _ => (seen.len() > SET_UP.len() && SET_UP.iter().all(|x| seen.contains(x))).then_some(told),
    }
}

/// A platinum resistor's temperature from its resistance over that at 0 degrees (IEC 60751), above 0 and, near enough,
/// below.
fn platinum(ratio: f64) -> f64 {
    const A: f64 = 3.9083e-3;
    const B: f64 = -5.775e-7;
    let t = (-A + (A * A - 4.0 * B * (1.0 - ratio)).sqrt()) / (2.0 * B);
    if t >= 0.0 {
        return t;
    }
    let r = ratio * 100.0;
    -242.02 + 2.2228 * r + 2.5859e-3 * r * r - 4.8260e-6 * r.powi(3) - 2.8183e-8 * r.powi(4) + 1.5243e-10 * r.powi(5)
}

/// A platinum thermometer's converter (MAX31865): eight registers, the settings read back as they were written.
fn rtd(_: &toml::Table, f: &[Vec<u8>], r: &[Vec<u8>]) -> Option<Told> {
    /// The reference resistor over the sensor's at 0 degrees, on the common boards (430 and 100 ohms, 4300 and 1000).
    const REFERENCE: f64 = 4.3;
    /// The settings' bits that go back by themselves: one measurement, faults cleared or looked for.
    const PASSING: u8 = 0x2E;
    const BACK: usize = 3;
    let (mut set, mut same, mut measured): (Option<u8>, usize, usize) = (None, 0, 0);
    let config = |v: u8| {
        let mut t = vec![["bias off", "bias on"][usize::from(v >> 7)]];
        t.extend((v & 0x40 != 0).then_some("measuring on"));
        t.extend((v & 0x20 != 0).then_some("measure once"));
        t.push(["2 or 4 wires", "3 wires"][usize::from(v >> 4 & 1)]);
        t.extend((v & 0x02 != 0).then_some("clear faults"));
        t.push(["60 Hz", "50 Hz"][usize::from(v & 1)]);
        t.join(", ")
    };
    let told = Told::each(f, |i, b| {
        let a = answer(r, i);
        let resistance = |hi: u8, lo: u8| {
            let ratio = f64::from(u16::from_be_bytes([hi, lo]) >> 1) / 32768.0;
            let t = platinum(ratio * REFERENCE);
            if lo & 1 != 0 {
                return ("fault".to_string(), vec![]);
            }
            let text = format!("{ratio:.4} of the reference: {t:.1} \u{b0}C at 430 ohm");
            (text, vec![val("temperature", (t * 10.0).round() / 10.0, "\u{b0}C")])
        };
        Some(match (b[0], b.len()) {
            (0x80, 2) => {
                set = Some(b[1] & !PASSING);
                (format!("set: {}", config(b[1])), vec![])
            }
            (0x83 | 0x85, 3) => {
                let which = ["high", "low"][usize::from(b[0] == 0x85)];
                (format!("{which} fault limit {}", hex(&b[1..])), vec![])
            }
            (0x83..=0x86, 2) => (format!("fault limit {}", hex(&b[1..])), vec![]),
            (0x00, 2) => {
                let v = *a.get(1)?;
                match set {
                    Some(s) if s == v & !PASSING => same += 1,
                    Some(_) => return None,
                    None => {}
                }
                (format!("is set: {}", config(v)), vec![])
            }
            (0x01, 3) => {
                measured += 1;
                resistance(*a.get(1)?, *a.get(2)?)
            }
            (0x00, 8 | 9) => {
                measured += 1;
                resistance(*a.get(2)?, *a.get(3)?)
            }
            (0x07, 2) => {
                let v = *a.get(1)?;
                let faults = [
                    (0x80, "above its high limit"),
                    (0x40, "below its low limit"),
                    (0x38, "wiring"),
                    (0x04, "over or under voltage"),
                ];
                let on: Vec<&str> = faults.iter().filter(|x| v & x.0 != 0).map(|x| x.1).collect();
                let t = if on.is_empty() { "none".into() } else { on.join(", ") };
                (format!("faults: {t}"), vec![])
            }
            (0x02..=0x07, 2 | 3) => (format!("register {}: {}", b[0], hex(a.get(1..)?)), vec![]),
            _ => return None,
        })
    })?;
    (same >= BACK && measured > 0).then_some(told)
}

/// An Ethernet controller with its registers in four banks (ENC28J60): three bits of what is done, five of the register.
fn ethernet(_: &toml::Table, f: &[Vec<u8>], r: &[Vec<u8>]) -> Option<Told> {
    const COMMON: [&str; 5] = ["EIE", "EIR", "ESTAT", "ECON2", "ECON1"];
    const ECON1: u8 = 0x1F;
    const BANKS: [&str; 4] = [
        "ERDPTL ERDPTH EWRPTL EWRPTH ETXSTL ETXSTH ETXNDL ETXNDH ERXSTL ERXSTH ERXNDL ERXNDH ERXRDPTL ERXRDPTH \
         ERXWRPTL ERXWRPTH EDMASTL EDMASTH EDMANDL EDMANDH EDMADSTL EDMADSTH EDMACSL EDMACSH",
        "EHT0 EHT1 EHT2 EHT3 EHT4 EHT5 EHT6 EHT7 EPMM0 EPMM1 EPMM2 EPMM3 EPMM4 EPMM5 EPMM6 EPMM7 EPMCSL EPMCSH - - \
         EPMOL EPMOH - - ERXFCON EPKTCNT",
        "MACON1 - MACON3 MACON4 MABBIPG - MAIPGL MAIPGH MACLCON1 MACLCON2 MAMXFLL MAMXFLH - - - - - - MICMD - \
         MIREGADR - MIWRL MIWRH MIRDL MIRDH",
        "MAADR5 MAADR6 MAADR3 MAADR4 MAADR1 MAADR2 EBSTSD EBSTCON EBSTCSL EBSTCSH MISTAT - - - - - - - EREVID - - \
         ECOCON - EFLOCON EPAUSL EPAUSH",
    ];
    const KINDS: usize = 3;
    const SEEN: usize = 5;
    let (mut bank, mut switched): (Option<u8>, usize) = (None, 0);
    let (mut kinds, mut seen) = (BTreeSet::new(), BTreeSet::new());
    let told = Told::each(f, |i, b| {
        let a = answer(r, i);
        let (op, reg) = (b[0] >> 5, b[0] & 31);
        let what = match (reg, bank) {
            // (no register: its memory, or a reset)
            (0x1A, _) => String::new(),
            (0x1B.., _) => COMMON[usize::from(reg - 0x1B)].to_string(),
            (_, Some(k)) => (BANKS[usize::from(k)].split_whitespace().nth(usize::from(reg)))
                .filter(|n| *n != "-")?
                .to_string(),
            _ => format!("register {reg:#04x}"),
        };
        kinds.insert(op);
        let bytes = |d: &[u8]| {
            let more = if d.len() > 8 {
                format!(" ... ({} bytes)", d.len())
            } else {
                String::new()
            };
            crate::serial::spaced(&d[..d.len().min(8)]) + &more
        };
        let text = match (op, b.len()) {
            // (those of the MAC and the PHY after a byte of nothing)
            (0, 2 | 3) => format!("read {what}: {:02x}", a.last()?),
            (1, 2..) if reg == 0x1A => format!("read memory: {}", bytes(&a[1.min(a.len())..])),
            (3, 2..) if reg == 0x1A => format!("write memory: {}", bytes(&b[1..])),
            (2, 2) => format!("write {what}: {:02x}", b[1]),
            (4, 2) => format!("set bits of {what}: {:02x}", b[1]),
            (5, 2) => format!("clear bits of {what}: {:02x}", b[1]),
            (7, 1) if reg == 31 => {
                bank = Some(0);
                return Some(("reset".into(), vec![]));
            }
            _ => return None,
        };
        seen.insert((bank, reg));
        if reg == ECON1 && op != 0 {
            let v = b[1] & 3;
            switched += usize::from(v != 0);
            bank = match (op, bank) {
                (2, _) => Some(v),
                (4, Some(k)) => Some(k | v),
                (5, Some(k)) => Some(k & !v),
                (5, None) if v == 3 => Some(0),
                (_, k) => k,
            };
        }
        Some((text, vec![]))
    })?;
    (switched > 0 && kinds.len() >= KINDS && seen.len() >= SEEN).then_some(told)
}

/// A PlayStation's controller: the lowest bit first, 01 and a command sent, the pad's kind and 5A answered, then its
/// buttons (a zero: pressed) and its sticks.
fn game_pad(_: &toml::Table, f: &[Vec<u8>], r: &[Vec<u8>]) -> Option<Told> {
    const HERE: u8 = 0x5A;
    const BUTTONS: [&str; 16] = [
        "SELECT", "L3", "R3", "START", "up", "right", "down", "left", "L2", "R2", "L1", "R1", "triangle", "circle",
        "cross", "square",
    ];
    let [f, r] = turned(f, r, |b| b == 1)?;
    let mut polls = 0;
    let mut told = Told::each(&f, |i, b| {
        let a = answer(&r, i);
        let command = *b.get(1)?;
        let text = match command {
            0x40 => "which buttons are pressures",
            0x41 => "which answers it gives",
            0x42 => "buttons",
            0x43 if b.get(3) == Some(&1) => "begin to set up",
            0x43 => "buttons",
            0x44 => "set the sticks on or off",
            0x45 => "which kind it is",
            0x46 | 0x47 | 0x4C => "ask what it is",
            0x4D => "set up the motors",
            0x4F => "set up the pressures",
            _ => return None,
        };
        if a.get(2) != Some(&HERE) {
            // (no pad, or one that was not listening)
            return Some((format!("{text}: no answer"), vec![]));
        }
        polls += 1;
        let (2.., Some(&[low, high])) = (b.len(), a.get(3..5).and_then(|x| x.first_chunk::<2>())) else {
            return Some((text.into(), vec![]));
        };
        if text != "buttons" {
            return Some((format!("{text}: {}", crate::serial::spaced(&a[3..])), vec![]));
        }
        let pressed = !u16::from_le_bytes([low, high]);
        let on: Vec<&str> = (0..16).filter(|k| pressed >> k & 1 != 0).map(|k| BUTTONS[k]).collect();
        let mut t = if on.is_empty() {
            "nothing pressed".to_string()
        } else {
            on.join(", ")
        };
        if let Some(&[rx, ry, lx, ly]) = a.get(5..9).and_then(|x| x.first_chunk::<4>()) {
            t += &format!("; left stick {lx} {ly}, right stick {rx} {ry}");
        }
        Some((t, vec![]))
    })?;
    told.evidence.insert("answered".into(), json!(polls));
    (polls > 0).then(|| told.identified("identity", json!([format!("{HERE:#04x} answered")])))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pack(kind: &str) -> toml::Table {
        let text = format!(
            "_file = \"x\"\n[device]\nname = \"X\"\nkind = \"{kind}\"\n[[register]]\naddress = 0\nname = \"IODIRA\"\n\
             [[register]]\naddress = 10\nname = \"IOCON\"\n[[register]]\naddress = 18\nname = \"GPIOA\"\n"
        );
        text.parse().unwrap()
    }

    /// What a part of a kind says of transfers (sent, answered).
    fn told(kind: &str, transfers: &[(&[u8], &[u8])]) -> Option<(String, &'static str, Vec<String>)> {
        let of = |k: usize| -> Vec<Vec<u8>> { (transfers.iter()).map(|t| [t.0, t.1][k].to_vec()).collect() };
        let lines = Lines::from([("MOSI".to_string(), of(0)), ("MISO".to_string(), of(1))]);
        let spans: Vec<(i64, i64)> = (0..transfers.len() as i64).map(|k| (10 * k, 10 * k + 9)).collect();
        let m = read(kind, &pack(kind), &lines, &spans)?;
        assert_eq!(m.evidence["command_pin"], "MOSI");
        let texts = m
            .messages
            .iter()
            .map(|m| m["text"].as_str().unwrap().to_string())
            .collect();
        Some((m.device, m.level, texts))
    }

    #[test]
    fn a_strip_of_leds_with_a_clock() {
        let strip = |leds: &[[u8; 4]]| -> Vec<u8> {
            let mut b = vec![0; 4];
            b.extend(leds.iter().flatten());
            b.extend([0xFF; 4]);
            b
        };
        let (red, off) = ([0xFF, 0, 0, 0xFF], [0xFF, 0, 0, 0]);
        let a = strip(&[red, red, off, [0xFF; 4]]);
        let b = strip(&[off, red, red, red]);
        let (_, level, texts) = told("led_strip", &[(&a, &[]), (&b, &[])]).unwrap();
        assert_eq!(level, "consistent");
        assert_eq!(texts[0], "4 LEDs: 2 x #ff0000, #000000, #ffffff");
        let dim = strip(&[[0xE8, 1, 2, 3]; 9]);
        assert_eq!(
            told("led_strip", &[(&dim, &[])]).unwrap().2,
            ["9 LEDs at 8/31: 9 x #030201"]
        );
        // others: too few, a word that is none, transfers of other lengths
        assert!(told("led_strip", &[(&a, &[])]).is_none());
        let other: (&[u8], &[u8]) = (&[0, 0, 0, 0, 0xFF, 0, 0, 1, 0x20, 0, 0, 1], &[]);
        assert!(told("led_strip", &[other; 4]).is_none());
        assert!(told("led_strip", &[(&a, &[]), (&dim, &[])]).is_none());
    }

    #[test]
    fn a_touch_panel() {
        let v = |x: u16| (x << 3).to_be_bytes();
        let one = |c: u8, x: u16| ([c, 0, 0], [0, v(x)[0], v(x)[1]]);
        let all = [one(0xD0, 1834), one(0x90, 902), one(0xD0, 1840), one(0x90, 899)];
        let t: Vec<(&[u8], &[u8])> = all.iter().map(|x| (&x.0[..], &x.1[..])).collect();
        assert_eq!(told("touch", &t).unwrap().2, ["x 1834", "y 902", "x 1840", "y 899"]);
        // (one after another in a transfer: pressure, then the place, asked twice)
        let f = [0xB1, 0, 0xC1, 0, 0x91, 0, 0xD1, 0, 0xD0, 0, 0];
        let mut r = [0u8; 11];
        for (k, x) in [900, 2500, 700, 1200, 1210].into_iter().enumerate() {
            let [hi, lo] = v(x);
            r[2 * k + 1] = hi;
            r[2 * k + 2] = lo;
        }
        assert_eq!(
            told("touch", &[(&f, &r)]).unwrap().2,
            ["x 1210, y 700, z1 900, z2 2500"]
        );
        assert!(told("touch", &t[..2]).is_none());
    }

    #[test]
    fn a_port_expander() {
        let t: [(&[u8], &[u8]); 3] = [
            (&[0x40, 0x0A, 0x20], &[0, 0, 0]),
            (&[0x42, 0x00, 0xFF], &[0, 0, 0]),
            (&[0x41, 0x12, 0], &[0, 0, 0x5A]),
        ];
        let (_, _, texts) = told("spi_ports", &t).unwrap();
        assert_eq!(texts, ["write IOCON: 20", "chip 1: write IODIRA: ff", "read GPIOA: 5a"]);
        assert!(told("spi_ports", &t[..2]).is_none());
    }

    #[test]
    fn digits_and_keys_the_lowest_bit_first() {
        let t: [&[u8]; 6] = [
            &[0x40],
            &[0xC0, 0x06, 1, 0x5B, 0, 0x4F, 1],
            &[0x8F],
            &[0x42, 1, 0, 0x10, 0],
            &[0x44],
            &[0xC3, 1],
        ];
        let turned: Vec<Vec<u8>> = t.iter().map(|b| b.iter().map(|x| x.reverse_bits()).collect()).collect();
        let t: Vec<(&[u8], &[u8])> = turned.iter().map(|b| (&b[..], &[][..])).collect();
        let (_, _, texts) = told("digits_keys", &t).unwrap();
        assert_eq!(
            texts,
            [
                "write in a row",
                "\"123\", LEDs 1 3",
                "brightness 8/8",
                "keys: 1, 7",
                "write one place",
                "LED 2 on"
            ]
        );
        assert!(told("digits_keys", &t[2..4]).is_none());
    }

    #[test]
    fn an_nfc_reader_a_motor_driver_a_thermometer() {
        let ack = [3u8, 0, 0, 0, 0, 0, 0].map(u8::reverse_bits);
        let r = [0u8, 0, 0, 0xFF, 0, 0xFF, 0].map(u8::reverse_bits);
        let ask = [1u8, 0, 0, 0xFF, 2, 0xFE, 0xD4, 0x02, 0x2A, 0].map(u8::reverse_bits);
        let t: [(&[u8], &[u8]); 3] = [(&ask, &[0; 10]), (&[0x40, 0], &[0, 0x80]), (&ack, &r)];
        let (_, level, texts) = told("nfc_spi", &t).unwrap();
        assert_eq!(
            (level, &texts[..]),
            (
                "identified",
                &["firmware version", "ready", "ACK"].map(String::from)[..]
            )
        );

        let t: [(&[u8], &[u8]); 3] = [
            (&[0x04, 0, 0, 0, 0], &[0; 5]),
            (&[0xEC, 4, 1, 0, 0xC3], &[9, 0x30, 0, 0, 0x40]),
            (&[0x90, 0, 6, 0x1F, 0x0A], &[9, 0, 0, 0, 0]),
        ];
        let (device, level, texts) = told("motor_driver", &t).unwrap();
        assert_eq!((&device[..], level), ("TMC5160 / TMC2160", "identified"));
        assert_eq!(
            texts,
            [
                "read IOIN",
                "write CHOPCONF: 040100c3 (16 microsteps); IOIN is 30000040",
                "write IHOLD_IRUN: 00061f0a (hold 11/32, run 32/32)"
            ]
        );
        assert!(told("motor_driver", &t[1..]).is_none());

        let t: [(&[u8], &[u8]); 6] = [
            (&[0x80, 0x90], &[0, 0]),
            (&[0, 0], &[0, 0x90]),
            (&[0x80, 0xB0], &[0, 0]),
            (&[0, 0], &[0, 0x90]),
            (&[1, 0, 0], &[0, 0x3F, 0xFE]),
            (&[0, 0], &[0, 0x90]),
        ];
        let texts = told("rtd", &t).unwrap().2;
        assert_eq!(texts[0], "set: bias on, 3 wires, 60 Hz");
        assert_eq!(texts[4], "0.2500 of the reference: 19.2 \u{b0}C at 430 ohm");
        assert!((platinum(1.0)).abs() < 0.01 && (platinum(1.3851) - 100.0).abs() < 0.05);
        assert!((platinum(0.6026) + 100.0).abs() < 0.1);
        assert!(told("rtd", &t[..3]).is_none());
    }

    #[test]
    fn a_game_pad() {
        let ask = [1u8, 0x42, 0, 0, 0].map(u8::reverse_bits);
        let up_and_cross = [0xFF, 0x41, 0x5A, 0xEF, 0xBF].map(u8::reverse_bits);
        let none = [0xFF; 5];
        let sticks = [1u8, 0x42, 0, 0, 0, 0, 0, 0, 0].map(u8::reverse_bits);
        let at = [0xFF, 0x73, 0x5A, 0xFF, 0xFF, 128, 127, 0, 255].map(u8::reverse_bits);
        let t: [(&[u8], &[u8]); 3] = [(&ask, &up_and_cross), (&ask, &none), (&sticks, &at)];
        let (_, level, texts) = told("game_pad", &t).unwrap();
        assert_eq!(level, "identified");
        assert_eq!(
            texts,
            [
                "up, cross",
                "buttons: no answer",
                "nothing pressed; left stick 0 255, right stick 128 127"
            ]
        );
        assert!(told("game_pad", &t[1..2]).is_none());
    }

    #[test]
    fn an_ethernet_controller_s_banks() {
        let t: [(&[u8], &[u8]); 7] = [
            (&[0xFF], &[0]),
            (&[0x48, 0], &[0, 0]),
            (&[0xBF, 3], &[0, 0]),
            (&[0x9F, 3], &[0, 0]),
            (&[0x12, 0], &[0, 6]),
            (&[0x7A, 0, 1, 2], &[0; 4]),
            (&[0x1C, 0], &[0, 8]),
        ];
        let (_, _, texts) = told("ethernet_banks", &t).unwrap();
        assert_eq!(
            texts,
            [
                "reset",
                "write ERXSTL: 00",
                "clear bits of ECON1: 03",
                "set bits of ECON1: 03",
                "read EREVID: 06",
                "write memory: 00 01 02",
                "read EIR: 08"
            ]
        );
        assert!(told("ethernet_banks", &t[..2]).is_none());
    }
}
