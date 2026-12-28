//! Parts and modules used without a step their program should have taken: a sensor read before it ever measured, a
//! current monitor without its calibration, a display or a driver never turned on, a sensor asked again too soon, an AT
//! command without its line end. The bus itself is right in all of them, and nothing works.

use super::{Bus, Found, NOTE, WARN, items, tick};
use serde_json::{Value, json};

/// A part drawn on or set while it is off may be turned on just after: said where it stays off for so long, in seconds.
const STAYS_OFF: f64 = 0.2;
/// What is sent to it one after another, no farther apart than this, is one finding.
const TOGETHER: f64 = 10e-3;

/// The displays that say so when they are turned on (an e-paper is refreshed instead).
const DISPLAYS: [&str; 6] = ["SSD1306", "SH1106", "SSD1351", "MIPI display", "ILI9341", "ST7789"];

/// What the known parts of an I2C or an SPI bus of `n` ticks tell.
pub(super) fn parts(b: &Bus, rate: f64, n: i64, out: &mut Vec<Found>) {
    for d in items(b.lay, "devices") {
        let name = d["device"].as_str().unwrap_or("");
        let messages = || d["messages"].as_array().into_iter().flatten();
        let mut say = |kind, level, at: (i64, i64), more: Value| {
            let mut more = more;
            more["device"] = d["device"].clone();
            if !d["evidence"]["address"].is_null() {
                more["addr"] = d["evidence"]["address"].clone();
            }
            out.push(Found {
                kind,
                level,
                claim: b.i,
                lines: b.roles.values().cloned().collect(),
                s: at.0,
                e: at.1,
                more,
            })
        };
        let one = |m: &Value| (tick(m, "s"), tick(m, "e"));
        // (all that is sent in vain, from its first on)
        let run = |m: &Value| {
            let mut at = one(m);
            for (s, e) in messages().map(one).skip_while(|x| x.0 <= at.0) {
                if (s - at.1) as f64 > TOGETHER * rate {
                    break;
                }
                at.1 = at.1.max(e);
            }
            at
        };
        let lasts = |m: &Value| (n - tick(m, "s")) as f64 >= STAYS_OFF * rate;
        if name.starts_with("BME280") || name.starts_with("BMP280") {
            for (m, what) in never_measured(messages()) {
                let level = if what == "all" { WARN } else { NOTE };
                say("not_measured", level, one(m), json!({"what": what}));
            }
        } else if name.starts_with("INA219") || name.starts_with("INA226") {
            if let Some(m) = no_calibration(messages()) {
                say("not_calibrated", WARN, one(m), json!({}));
            }
        } else if DISPLAYS.iter().any(|d| name.starts_with(d)) {
            match dark_display(messages()) {
                Some((m, "off")) if lasts(m) => say("still_off", WARN, run(m), json!({"why": "off"})),
                Some((m, "pump")) => say("still_off", NOTE, one(m), json!({"why": "pump"})),
                _ => {}
            }
        } else if name.starts_with("MAX7219") {
            if let Some(m) = dark_digits(messages()).filter(|m| lasts(m)) {
                say("still_off", WARN, run(m), json!({"why": "off"}));
            }
        } else if name.starts_with("PCA9685")
            && let Some(m) = sleeping_driver(messages()).filter(|m| lasts(m))
        {
            say("still_off", WARN, run(m), json!({"why": "off"}));
        }
    }
}

/// The bytes of a message ("80 00 00" as `800000`).
fn bytes(m: &Value) -> Vec<u8> {
    let hex = m["value"].as_str().unwrap_or("").as_bytes();
    (hex.as_chunks::<2>().0.iter())
        .filter_map(|x| u8::from_str_radix(std::str::from_utf8(x).ok()?, 16).ok())
        .collect()
}

/// Of a BME280 or a BMP280: the readings that hold the values its registers have before the first measurement (0x80000,
/// the humidity's 0x8000), and whether that is all of them (`all`) or one it is not told to measure. Each once, until
/// it is written to.
fn never_measured<'a>(messages: impl Iterator<Item = &'a Value>) -> Vec<(&'a Value, &'static str)> {
    let mut out = vec![];
    let mut told: Vec<&str> = vec![];
    for m in messages {
        if !m["write"].is_null() {
            told.clear();
        }
        let b = bytes(m);
        let none = |at: usize| b.get(at..at + 3) == Some(&[0x80, 0, 0]);
        let what = match m["read"].as_str() {
            Some("press") if b.len() >= 6 && none(3) => "all",
            Some("temp") if none(0) => "all",
            // (read by itself, or while the temperature is measured: nobody asked for it)
            Some("press") if none(0) => "pressure",
            Some("press") if b.get(6..8) == Some(&[0x80, 0]) => "humidity",
            Some("temp") if b.get(3..5) == Some(&[0x80, 0]) => "humidity",
            Some("hum") if b.get(..2) == Some(&[0x80, 0]) => "humidity",
            _ => continue,
        };
        // (all of it said: each of them too)
        if !told.contains(&what) && !told.contains(&"all") {
            told.push(what);
            out.push((m, what));
        }
    }
    out
}

/// Of an INA219 or an INA226: the first current read as 0 while the voltage across its shunt is not. Its calibration was
/// never written, or is lost: the part started again (said where two readings say so).
fn no_calibration<'a>(messages: impl Iterator<Item = &'a Value>) -> Option<&'a Value> {
    const ACROSS: i32 = 100; // (steps of the shunt's voltage: more than rounding makes 0 of)
    const LEAST: i32 = 8; // (steps of the current, as the calibration makes them)
    let (mut calibration, mut shunt, mut first, mut zeros) = (0i32, 0i32, None, 0);
    for m in messages {
        let Some(name) = m["read"].as_str().or(m["write"].as_str()) else {
            continue;
        };
        let b = bytes(m);
        let Some(&[hi, lo]) = b.first_chunk::<2>() else {
            continue;
        };
        let word = u16::from_be_bytes([hi, lo]);
        match name.replace('_', " ").to_lowercase().as_str() {
            "calibration" => (calibration, first, zeros) = (word as i32, None, 0),
            "shunt voltage" => shunt = (word as i16 as i32).abs(),
            "current" if word == 0 && shunt >= ACROSS => {
                let known = calibration != 0;
                if known && shunt as i64 * calibration as i64 / 4096 < LEAST as i64 {
                    continue;
                }
                first = first.or(Some(m));
                zeros += 1;
                if zeros >= if known { 2 } else { 1 } {
                    return first;
                }
                shunt = 0; // (measured anew for the next)
            }
            "current" => (first, zeros) = (None, 0),
            _ => {}
        }
    }
    None
}

/// Of a display: what is drawn while it is off and never on after (`off`), or its turning on with its charge pump off
/// (`pump`, an OLED: dark, unless its voltage comes from outside). A colour display of the MIPI command set is off after
/// its reset until it is both woken and turned on; one that is woken here is set up here.
fn dark_display<'a>(messages: impl Iterator<Item = &'a Value>) -> Option<(&'a Value, &'static str)> {
    let (mut awake, mut on, mut pump) = (true, None, true);
    let (mut drawn, mut unfed) = (None, None);
    for m in messages {
        match (m["command"].as_str(), m["text"].as_str().unwrap_or("")) {
            (Some("RESET"), _) => (awake, on) = (false, Some(false)),
            (Some("SLEEP"), t) => {
                awake = t == "wakes up";
                on = on.or(Some(false));
            }
            (Some("DISPLAY"), t) => {
                on = Some(t == "display on");
                unfed = (on == Some(true) && !pump).then_some(m);
            }
            (Some("PUMP"), t) => {
                pump = t != "charge pump off";
                unfed = unfed.filter(|_| !pump);
            }
            (Some("PIXELS"), _) => drawn = drawn.or(Some(m)),
            _ => continue,
        }
        if awake && on != Some(false) {
            drawn = None;
        }
    }
    drawn.map(|m| (m, "off")).or(unfed.map(|m| (m, "pump")))
}

/// Of a MAX7219 or a chain of them: the first digit or row lit after it was shut down, or set up and never turned on
/// (it is shut down at power-on), where it is not turned on after.
fn dark_digits<'a>(messages: impl Iterator<Item = &'a Value>) -> Option<&'a Value> {
    const SET_UP: u32 = 3;
    // (each chip: told off, what of its set-up was seen, the first it was to show since)
    #[derive(Clone, Default)]
    struct Chip<'a> {
        on: Option<bool>,
        set: u32,
        lit: Option<&'a Value>,
    }
    let mut chips: Vec<Chip> = vec![];
    for m in messages {
        let b = bytes(m);
        let pairs = b.as_chunks::<2>().0;
        if chips.len() < pairs.len() {
            chips.resize(pairs.len(), Chip::default());
        }
        for (c, &[register, value]) in chips.iter_mut().zip(pairs) {
            match register {
                0x0C => (c.on, c.lit) = (Some(value & 1 == 1), None),
                0x09..=0x0B | 0x0F => c.set |= 1 << register,
                1..=8 if value != 0 && c.on != Some(true) => c.lit = c.lit.or(Some(m)),
                _ => {}
            }
        }
    }
    let dark = |c: &&Chip| c.on == Some(false) || (c.on.is_none() && c.set.count_ones() >= SET_UP);
    chips.iter().filter(dark).find_map(|c| c.lit)
}

/// Of a PCA9685: the first of its outputs set after it was put to sleep, where it is not woken after.
fn sleeping_driver<'a>(messages: impl Iterator<Item = &'a Value>) -> Option<&'a Value> {
    const SLEEP: u8 = 0x10;
    let (mut asleep, mut set) = (false, None);
    for m in messages {
        if m["write"].as_str().or(m["read"].as_str()) == Some("MODE1")
            && let Some(mode) = bytes(m).first()
        {
            let now = mode & SLEEP != 0;
            (asleep, set) = (now, set.filter(|_| now));
        } else if asleep && m["write"].as_str().is_some_and(|w| w.contains("LED")) {
            set = set.or(Some(m));
        }
    }
    set
}

/// A DHT11 or a DHT22 asked again sooner than it measures (`too_early`, once): it gives the values before, or none.
pub(super) fn dht(b: &Bus, rate: f64, out: &mut Vec<Found>) {
    const ROOM: f64 = 0.9;
    let (device, takes) = match b.params.get("model").and_then(|x| x.as_str()) {
        Some("dht11") => ("DHT11", 1.0),
        Some("dht22") => ("DHT22", 2.0),
        _ => return,
    };
    let readings = items(b.lay, "readings");
    let waited = |w: &[Value]| (tick(&w[1], "s") - tick(&w[0], "s")) as f64 / rate;
    if let Some(w) = readings.windows(2).find(|w| waited(w) < takes * ROOM) {
        out.push(Found {
            kind: "too_early",
            level: NOTE,
            claim: b.i,
            lines: b.roles.values().cloned().collect(),
            s: tick(&w[1], "s"),
            e: tick(&w[1], "e"),
            more: json!({"device": device, "waited_s": waited(w), "takes_s": takes}),
        });
    }
}

/// The AT commands sent without the line end a module waits for (`no_line_end`), or with an LF alone: said where nobody
/// answers on another of the recording's UARTs within a second, and nothing follows for half of one.
pub(super) fn at_commands(buses: &[Bus], rate: f64, n: i64, out: &mut Vec<Found>) {
    const ANSWERS: f64 = 1.0;
    const QUIET: f64 = 0.5;
    const TOGETHER: f64 = 5.0; // (characters: a command is sent in one go)
    let uarts = || buses.iter().filter(|b| b.protocol == "uart");
    for b in uarts() {
        let chars = items(b.lay, "chars");
        let baud = b.params.get("baud").and_then(|x| x.as_f64()).filter(|x| *x > 0.0);
        let Some(one) = baud.map(|baud| b.params.get("L").and_then(|x| x.as_f64()).unwrap_or(10.0) * rate / baud)
        else {
            continue;
        };
        let end = |c: &Value| tick(c, "s") + one as i64;
        let together = |a: &Value, z: &Value| ((tick(z, "s") - end(a)) as f64) < TOGETHER * one;
        let mut at = 0;
        for sent in chars.chunk_by(together) {
            at += sent.len();
            let text: String = sent
                .iter()
                .map(|c| c["value"].as_u64().unwrap_or(0) as u8 as char)
                .collect();
            let ends = if text.ends_with('\n') { "LF" } else { "" };
            if text.contains('\r') || !is_command(text.trim_end()) {
                continue;
            }
            let last = end(&sent[sent.len() - 1]);
            let next = chars.get(at).map_or(n, |c| tick(c, "s"));
            let answered = uarts().filter(|o| o.i != b.i).any(|o| {
                let c = items(o.lay, "chars");
                let k = c.partition_point(|c| tick(c, "s") < tick(&sent[0], "s"));
                c.get(k)
                    .is_some_and(|c| ((tick(c, "s") - last) as f64) < ANSWERS * rate)
            });
            if answered || ((next - last) as f64) < QUIET * rate {
                continue;
            }
            out.push(Found {
                kind: "no_line_end",
                level: if ends.is_empty() { WARN } else { NOTE },
                claim: b.i,
                lines: b.roles.values().cloned().collect(),
                s: tick(&sent[0], "s"),
                e: last,
                more: json!({"ends": ends}),
            });
            if out.iter().filter(|f| f.kind == "no_line_end").count() >= super::MOST {
                return;
            }
        }
    }
}

/// "AT", "AT+GMR", "ATE0", "AT&F": no word that begins so.
fn is_command(t: &str) -> bool {
    let Some(rest) = t.strip_prefix("AT") else {
        return false;
    };
    let plain = rest.bytes().all(|c| (0x20..0x7F).contains(&c));
    plain
        && (rest.is_empty() || rest.starts_with(['+', '&', '$', '%']) || matches!(rest, "E0" | "E1" | "I" | "Z" | "H"))
}
