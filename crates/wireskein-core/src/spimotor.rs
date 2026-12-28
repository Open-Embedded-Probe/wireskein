//! Drivers of motors on SPI, told in words of their own (as `spichips`): ST's L6470 for stepper motors, whose every byte
//! is a transfer, and TI's gate drivers for motors of three phases (DRV8323, DRV8301), whose every transfer is a
//! register's number and eleven bits.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::json;

use crate::modules::val;
use crate::spiframes::{Told, answer};

/// What an L6470's commands tell, in bits: a byte that is one (77 of the 256 are), and each bit of a value that is
/// always 0; and how many at least (a row of LEDs on a shift register is sent bytes by themselves as well).
const A_COMMAND: f64 = 1.7;
const COMMANDS_TELL: f64 = 14.0;

/// A tick of the L6470's clock in its speeds, in seconds.
const TICK: f64 = 250e-9;

/// ST's stepper motor drivers (L6470, L6472): a command's byte, then what goes with it or comes back, the select let go
/// after each byte.
pub(crate) fn stepper_commands(_: &toml::Table, f: &[Vec<u8>], r: &[Vec<u8>]) -> Option<Told> {
    // (each register: its number, its name, how many bits it has)
    const NAMES: [(u8, &str, u32); 25] = [
        (0x01, "ABS_POS", 22),
        (0x02, "EL_POS", 9),
        (0x03, "MARK", 22),
        (0x04, "SPEED", 20),
        (0x05, "ACC", 12),
        (0x06, "DEC", 12),
        (0x07, "MAX_SPEED", 10),
        (0x08, "MIN_SPEED", 13),
        (0x09, "KVAL_HOLD", 8),
        (0x0A, "KVAL_RUN", 8),
        (0x0B, "KVAL_ACC", 8),
        (0x0C, "KVAL_DEC", 8),
        (0x0D, "INT_SPEED", 14),
        (0x0E, "ST_SLP", 8),
        (0x0F, "FN_SLP_ACC", 8),
        (0x10, "FN_SLP_DEC", 8),
        (0x11, "K_THERM", 4),
        (0x12, "ADC_OUT", 5),
        (0x13, "OCD_TH", 4),
        (0x14, "STALL_TH", 7),
        (0x15, "FS_SPD", 10),
        (0x16, "STEP_MODE", 8),
        (0x17, "ALARM_EN", 8),
        (0x18, "CONFIG", 16),
        (0x19, "STATUS", 16),
    ];
    const STATUS: u8 = 0x19;
    let known = |a: u8| NAMES.iter().find(|x| x.0 == a);
    let position = |v: u32| (v << 10) as i32 >> 10;
    let speed = |v: u32| f64::from(v) / f64::from(1 << 28) / TICK;
    let means = |a: u8, v: u32| -> String {
        let x = f64::from(v);
        match a {
            0x01 | 0x03 => position(v).to_string(),
            0x04 => format!("{:.1} steps/s", speed(v)),
            0x05 | 0x06 => format!("{:.0} steps/s\u{b2}", x / 2f64.powi(40) / TICK / TICK),
            0x07 => format!("{:.1} steps/s", x / 2f64.powi(18) / TICK),
            0x08 => format!("{:.1} steps/s", f64::from(v & 0xFFF) / 2f64.powi(24) / TICK),
            0x15 => format!("{:.1} steps/s", (x + 0.5) / 2f64.powi(18) / TICK),
            0x09..=0x0C => format!("{:.1} % of the supply", x / 2.56),
            0x13 => format!("{} mA", 375 * (v + 1)),
            0x16 => match 1 << (v & 7) {
                1 => "full steps".into(),
                n => format!("{n} microsteps"),
            },
            STATUS => status(v),
            _ => format!("{v:#0w$x}", w = 2 + known(a).map_or(2, |x| x.2.div_ceil(4) as usize)),
        }
    };
    if f.iter().any(|b| b.len() > 1) {
        return None;
    }
    let mut told = Told::each(f, |_, _| Some((String::new(), vec![])))?;
    told.said.fill(None);
    let sent: Vec<usize> = (0..f.len()).filter(|&i| !f[i].is_empty()).collect();
    let (mut k, mut tells, mut kinds) = (0, 0.0, BTreeSet::<u8>::new());
    while k < sent.len() {
        let c = f[sent[k]][0];
        let way = if c & 1 == 1 { "forward" } else { "backward" };
        // (how many bits go with it, from the driver or to it)
        let (bits, back) = match c {
            0x01..=0x18 => (known(c)?.2, false),
            0x21..=0x39 => (known(c - 0x20)?.2, true),
            0x40 | 0x41 | 0x60 | 0x68 | 0x69 => (22, false),
            0x50 | 0x51 | 0x82 | 0x83 | 0x8A | 0x8B => (20, false),
            0xD0 => (16, true),
            0x00 | 0x58 | 0x59 | 0x70 | 0x78 | 0x92 | 0x93 | 0x9A | 0x9B | 0xA0 | 0xA8 | 0xB0 | 0xB8 | 0xC0 | 0xD8 => {
                (0, false)
            }
            _ => return None,
        };
        let n = bits.div_ceil(8) as usize;
        let Some(with) = sent.get(k + 1..k + 1 + n) else {
            break; // (cut by the recording's end)
        };
        let v = with.iter().try_fold(0u32, |v, &i| {
            let b = if back { answer(r, i).first()? } else { &f[i][0] };
            Some(v << 8 | u32::from(*b))
        });
        let spare = 8 * n as u32 - bits;
        if !back && v.is_some_and(|v| v >> bits != 0) {
            return None;
        }
        // (what is asked for comes while nothing is sent)
        if back && with.iter().any(|&i| ![0, 0xFF].contains(&f[i][0])) {
            return None;
        }
        // (the same again says no more)
        if c != 0 && kinds.insert(c) {
            tells += A_COMMAND + if back { 0.0 } else { f64::from(spare) };
        }
        let value = |a: u8| v.map_or("no answer".into(), |v| means(a, v));
        let text = match c {
            0x00 => "nothing".to_string(),
            0x01..=0x18 => format!("write {}: {}", known(c)?.1, value(c)),
            0x21..=0x39 => format!("read {}: {}", known(c - 0x20)?.1, value(c - 0x20)),
            0x40 | 0x41 => format!("move {} microsteps {way}", v?),
            0x50 | 0x51 => format!("run {way} at {:.1} steps/s", speed(v?)),
            0x58 | 0x59 => format!("step by the clock pin, {way}"),
            0x60 => format!("go to {}", position(v?)),
            0x68 | 0x69 => format!("go to {}, {way}", position(v?)),
            0x70 => "go home".into(),
            0x78 => "go to the mark".into(),
            0x82 | 0x83 | 0x8A | 0x8B => format!("run {way} at {:.1} steps/s until the switch closes", speed(v?)),
            0x92 | 0x93 | 0x9A | 0x9B => format!("run {way} until the switch opens"),
            0xA0 => "slow down, then bridges off".into(),
            0xA8 => "bridges off".into(),
            0xB0 => "slow down and stop".into(),
            0xB8 => "stop at once".into(),
            0xC0 => "reset".into(),
            0xD0 => format!("status: {}", value(STATUS)),
            _ => "here is 0".into(),
        };
        let end = with.last().copied().unwrap_or(sent[k]);
        told.said[sent[k]] = Some((text, vec![]));
        told.last.insert(sent[k], end);
        k += 1 + n;
    }
    // (something the motor is told, or its driver's settings or state asked for: small numbers alone are any chip's)
    let acts = kinds.iter().any(|&c| c >= 0x38);
    (tells >= COMMANDS_TELL && acts).then_some(told)
}

/// An L6470's status in words: what the motor does, then what is wrong (most of it said by a 0).
fn status(v: u32) -> String {
    if [0, 0xFFFF].contains(&v) {
        return format!("{v:04x}");
    }
    let on = |bit: u32| v >> bit & 1 == 1;
    let way = if on(4) { "forward" } else { "backward" };
    let mut said = vec![match v >> 5 & 3 {
        0 => "stopped".to_string(),
        1 => format!("speeding up {way}"),
        2 => format!("slowing down {way}"),
        _ => format!("running {way}"),
    }];
    let wrong = [
        (on(0), "bridges off"),
        (on(7), "a command not done"),
        (on(8), "an unknown command"),
        (!on(9), "supply too low"),
        (!on(10), "hot"),
        (!on(11), "too hot, off"),
        (!on(12), "overcurrent"),
        (!on(13) || !on(14), "steps lost"),
    ];
    said.extend(wrong.iter().filter(|x| x.0).map(|x| x.1.to_string()));
    said.join(", ")
}

/// The gate drivers' registers read or written at least, and those that agree with what was written or a new driver has.
const GATE_REGISTERS: usize = 3;
const GATE_AGREE: usize = 2;

/// TI's drivers of the transistors of a motor of three phases: a bit (1: read), a register's number in four, eleven of
/// its own. The DRV8323 (and 8353) answers in the same transfer, the DRV8301 (and 8303) in the next, with the number.
pub(crate) fn gate_driver(_: &toml::Table, f: &[Vec<u8>], r: &[Vec<u8>]) -> Option<Told> {
    let words = |of: &[Vec<u8>]| -> Option<Vec<u16>> {
        of.iter()
            .map(|b| match b[..] {
                [a, b] => Some(u16::from_be_bytes([a, b])),
                _ => None,
            })
            .collect()
    };
    let (sent, got) = (words(f)?, words(r)?);
    if got.len() != sent.len() {
        return None;
    }
    // (what goes with a number that is only asked for is nothing, the same each time)
    let mut asks = sent.iter().filter(|&&w| w >> 15 == 1).map(|w| w & 0x7FF);
    let rest = asks.next()?;
    if asks.any(|w| w != rest) {
        return None;
    }
    of_the_same(&sent, &got).or_else(|| of_the_next(&sent, &got))
}

fn list(v: u16, bits: &[(u16, &str)]) -> Vec<String> {
    let set = bits.iter().filter(|x| v >> x.0 & 1 == 1);
    set.map(|x| x.1.to_string()).collect()
}

fn with(name: &str, v: u16, said: Vec<String>) -> String {
    let said = said.join(", ");
    format!(
        "{name}: {v:03x}{}",
        if said.is_empty() { said } else { format!(" ({said})") }
    )
}

/// The DRV8323's kind: read in the same transfer.
fn of_the_same(sent: &[u16], got: &[u16]) -> Option<Told> {
    const NAMES: [&str; 8] = [
        "fault status 1",
        "fault status 2",
        "driver control",
        "gate drive high side",
        "gate drive low side",
        "overcurrent protection",
        "current amplifiers",
        "driver configuration",
    ];
    const FAULTS: [&[(u16, &str)]; 2] = [
        &[
            (10, "fault"),
            (9, "overcurrent"),
            (8, "gate drive fault"),
            (7, "supply too low"),
            (6, "too hot, off"),
            (5, "A high side"),
            (4, "A low side"),
            (3, "B high side"),
            (2, "B low side"),
            (1, "C high side"),
            (0, "C low side"),
        ],
        &[
            (10, "amplifier A overcurrent"),
            (9, "amplifier B overcurrent"),
            (8, "amplifier C overcurrent"),
            (7, "hot"),
            (6, "charge pump too low"),
            (5, "gate of A high side"),
            (4, "gate of A low side"),
            (3, "gate of B high side"),
            (2, "gate of B low side"),
            (1, "gate of C high side"),
            (0, "gate of C low side"),
        ],
    ];
    const CONTROL: u16 = 2;
    // (what a driver just switched on has in the two that set its gates' currents)
    const NEW: [(u16, u16); 2] = [(3, 0x3FF), (4, 0x7FF)];
    let means = |a: u16, v: u16| match a {
        0 | 1 => list(v, FAULTS[usize::from(a)]),
        CONTROL => {
            let mut said = vec![
                ["6 PWM inputs", "3 PWM inputs", "1 PWM input", "independent PWM"][usize::from(v >> 5 & 3)].into(),
            ];
            said.extend(list(v, &[(2, "coast"), (1, "brake"), (0, "clear the faults")]));
            said
        }
        3 => match v >> 8 {
            6 => vec!["locked".into()],
            _ => vec![],
        },
        5 => vec![format!("dead time {} ns", [50, 100, 200, 400][usize::from(v >> 8 & 3)])],
        6 => vec![format!("gain {}", [5, 10, 20, 40][usize::from(v >> 6 & 3)])],
        _ => vec![],
    };
    let (mut has, mut seen, mut agree) = (BTreeMap::from(NEW), BTreeSet::new(), BTreeSet::new());
    let mut said = vec![];
    for (&w, &g) in sent.iter().zip(got) {
        let (a, d) = (w >> 11 & 15, w & 0x7FF);
        let name = NAMES.get(usize::from(a))?;
        seen.insert(a);
        if w >> 15 == 1 {
            let v = g & 0x7FF;
            // (the faults come and go; clearing them is a bit that falls by itself)
            if a >= CONTROL {
                match has.insert(a, v) {
                    Some(x) if a == CONTROL && (x ^ v) & !1 == 0 => _ = agree.insert(a),
                    Some(x) if x == v => _ = agree.insert(a),
                    Some(x) if NEW.contains(&(a, x)) && !agree.contains(&a) => {}
                    Some(_) => return None,
                    None => {}
                }
            }
            said.push(Some((format!("read {}", with(name, v, means(a, v))), vec![])));
        } else {
            if a < CONTROL {
                return None; // (nothing writes the faults)
            }
            // (after its gates' settings are locked nothing is taken but the unlocking)
            has.insert(a, d);
            said.push(Some((format!("write {}", with(name, d, means(a, d))), vec![])));
        }
    }
    (seen.len() >= GATE_REGISTERS && agree.len() >= GATE_AGREE)
        .then(|| Told::of("DRV8323 / DRV8353", said).identified("read_back", json!(agree)))
}

/// The DRV8301's kind: read in the next transfer, the register's number with it.
fn of_the_next(sent: &[u16], got: &[u16]) -> Option<Told> {
    const NAMES: [&str; 4] = ["status 1", "status 2", "control 1", "control 2"];
    const FAULTS: [(u16, &str); 11] = [
        (10, "fault"),
        (9, "gate supply too low"),
        (8, "supply too low"),
        (7, "too hot, off"),
        (6, "hot"),
        (5, "A high side"),
        (4, "A low side"),
        (3, "B high side"),
        (2, "B low side"),
        (1, "C high side"),
        (0, "C low side"),
    ];
    let means = |a: u16, v: u16| match a {
        0 => list(v, &FAULTS),
        1 => list(v, &[(7, "gate supply too high")]),
        2 => vec![["6 PWM inputs", "3 PWM inputs"][usize::from(v >> 3 & 1)].to_string()],
        _ => vec![format!("gain {}", 10 << (v >> 2 & 3))],
    };
    let (mut asked, mut answered, mut said) = (None, BTreeSet::new(), vec![]);
    for (&w, &g) in sent.iter().zip(got) {
        let (a, d) = (w >> 11 & 15, w & 0x7FF);
        let name = NAMES.get(usize::from(a))?;
        let mut t = if w >> 15 == 1 {
            format!("read {name}")
        } else {
            format!("write {}", with(name, d, means(a, d)))
        };
        if let Some(q) = asked.take() {
            // (its number comes with it)
            if g >> 11 & 15 != q {
                return None;
            }
            answered.insert(q);
            t += &format!("; {}", with(NAMES[usize::from(q)], g & 0x7FF, means(q, g & 0x7FF)));
        }
        asked = (w >> 15 == 1).then_some(a);
        said.push(Some((t, vec![])));
    }
    (answered.len() >= GATE_REGISTERS)
        .then(|| Told::of("DRV8301 / DRV8303", said).identified("answered", json!(answered)))
}

/// Microchip's converters of 24 bits (MCP3561, 3562, 3564; the 3461's kind of 16): a chip's number (two bits), a
/// register's or a fast command's (four), what is done (two). Each transfer is answered with the chip's state, which
/// has its number twice.
pub(crate) fn adc_status(_: &toml::Table, f: &[Vec<u8>], r: &[Vec<u8>]) -> Option<Told> {
    const NAMES: [(&str, usize); 16] = [
        ("ADCDATA", 3),
        ("CONFIG0", 1),
        ("CONFIG1", 1),
        ("CONFIG2", 1),
        ("CONFIG3", 1),
        ("IRQ", 1),
        ("MUX", 1),
        ("SCAN", 3),
        ("TIMER", 3),
        ("OFFSETCAL", 3),
        ("GAINCAL", 3),
        ("RESERVED_B", 3),
        ("RESERVED_C", 1),
        ("LOCK", 1),
        ("ID", 2),
        ("CRCCFG", 2),
    ];
    const INPUTS: [&str; 16] = [
        "CH0", "CH1", "CH2", "CH3", "CH4", "CH5", "CH6", "CH7", "AGND", "AVDD", "?", "REFIN+", "REFIN-", "TEMP+",
        "TEMP-", "VCM",
    ];
    const CHIPS: [(u16, &str); 6] = [
        (0x08, "MCP3461"),
        (0x09, "MCP3462"),
        (0x0B, "MCP3464"),
        (0x0C, "MCP3561"),
        (0x0D, "MCP3562"),
        (0x0F, "MCP3564"),
    ];
    const CONFIG3: usize = 4;
    const MUX: usize = 6;
    const ID: usize = 14;
    /// Transfers and different commands at least.
    const MANY: usize = 4;
    const DIFFERENT: usize = 3;
    let (mut chip, mut chosen, mut format) = (None, None, None);
    let mut seen = BTreeSet::new();
    let mut told = Told::each(f, |i, b| {
        let (c, a) = (b[0], answer(r, i));
        let (number, at) = (c >> 6, usize::from(c >> 2 & 15));
        let state = *a.first()?;
        if state >> 3 != number << 1 | !number & 1 || *chosen.get_or_insert(number) != number {
            return None;
        }
        seen.insert(c);
        if c & 3 == 0 {
            let said = match at {
                0xA => "start converting",
                0xB => "stand by",
                0xC => "shut down",
                0xD => "shut down wholly",
                0xE => "reset",
                _ => return None,
            };
            return (b.len() == 1).then(|| (said.to_string(), vec![]));
        }
        let read = c & 1 == 1;
        let bytes = if read { &a[1..] } else { &b[1..] };
        if bytes.is_empty() {
            return read.then(|| ("the state".to_string(), vec![]));
        }
        if read && at == 0 {
            // (24 bits; 32, those with the input's number before them or not, as CONFIG3 has it; 16)
            let whole = |x: &[u8]| x.iter().fold(0i64, |v, &b| v << 8 | i64::from(b));
            let full = match (bytes.len(), format) {
                (2, _) => Some((whole(bytes) << 48 >> 48, 15)),
                (3, _) => Some((whole(bytes) << 40 >> 40, 23)),
                (4, Some(1)) => Some((whole(&bytes[..3]) << 40 >> 40, 23)),
                (4, Some(2)) => Some((whole(bytes) << 32 >> 32, 23)),
                (4, Some(3)) => Some((whole(bytes) << 36 >> 36, 23)),
                _ => None,
            };
            let Some((v, bits)) = full else {
                return Some((format!("result {}", crate::devices::spaced(bytes)), vec![]));
            };
            let percent = v as f64 / f64::from(1 << bits) * 100.0;
            let input = (format == Some(3)).then(|| format!(" of input {}", bytes[0] >> 4));
            return Some((
                format!("result{} {v} ({percent:.3} % of the range)", input.unwrap_or_default()),
                vec![val("result", v as f64, ""), val("of the range", percent, "%")],
            ));
        }
        // (one register after another, or the one read over and over)
        let (mut k, mut n, mut words) = (0, at, vec![]);
        while k < bytes.len() && n < NAMES.len() {
            let (name, w) = NAMES[n];
            let v = bytes.get(k..k + w)?;
            let more = match n {
                CONFIG3 => {
                    format = Some(v[0] >> 4 & 3);
                    String::new()
                }
                MUX => {
                    let of = |x: u8| INPUTS[usize::from(x & 15)];
                    format!(" ({} against {})", of(v[0] >> 4), of(v[0]))
                }
                ID if read => {
                    chip = CHIPS.iter().find(|x| x.0 == u16::from_be_bytes([v[0], v[1]])).or(chip);
                    chip.map_or_else(String::new, |x| format!(" ({})", x.1))
                }
                _ => String::new(),
            };
            words.push(format!("{name} {}{more}", crate::pulse::hex(v)));
            k += w;
            n += usize::from(c & 2 != 0 || !read);
        }
        let what = if read { "read" } else { "write" };
        Some((format!("{what} {}", words.join(", ")), vec![]))
    })?;
    if let Some((number, name)) = chip {
        told.device = Some(name);
        return Some(told.identified("identity", json!([format!("id {number:#06x}")])));
    }
    (f.len() >= MANY && seen.len() >= DIFFERENT).then_some(told)
}
