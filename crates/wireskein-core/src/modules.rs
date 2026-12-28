//! What the modules makers join by a UART say: a tag reader, a dust or a CO2 sensor, a music player, a GPS's own
//! frames, servos, a bootloader and the like. Each has a frame of its own that tells it: how it starts, how long it is
//! and a check of what is in it (or its end, where it has no check). Read by a small function each (`READERS`), in
//! words, with the numbers a measurement gives; the frames of the one kind that hold most of a line's bytes are given.

use crate::modules_links as links;
use crate::modules_more as more;
use serde_json::{Value, json};

const SHARE: f64 = 0.6; // the frames hold this share of the line's bytes at least

/// A frame read at the start of some bytes: how many are its own, what it says, the values it gives.
pub(crate) struct Said(pub(crate) usize, pub(crate) String, pub(crate) Vec<Value>);

/// A value a frame gives, as a device's: its name, itself, its unit.
pub(crate) fn val(name: &str, value: impl Into<f64>, unit: &str) -> Value {
    let v = (value.into() * 1e7).round() / 1e7;
    json!({"name": name, "value": v, "unit": unit})
}

type Reader = fn(&[u8]) -> Option<Said>;

/// The kinds, each with the fewest frames that tell it (more where a frame is short or has no check).
const READERS: [(&str, Reader, usize); 49] = [
    ("RDM6300", rdm6300, 1),
    ("PMS5003", pms5003, 1),
    ("SDS011", sds011, 1),
    ("MH-Z19", mhz19, 1),
    ("DFPlayer", dfplayer, 1),
    ("TFmini", tfmini, 2),
    ("WT901", wt901, 2),
    ("u-blox", ublox, 1),
    ("Dynamixel", dynamixel, 2),
    ("R30x", r30x, 1),
    ("PN532", pn532, 1),
    ("XBee", xbee, 1),
    ("LD2410", ld2410, 1),
    ("MAVLink", mavlink, 1),
    ("MSP", msp, 1),
    ("Tuya", tuya, 1),
    ("ESP bootloader", esp, 1),
    ("STK500v2", stk500v2, 2),
    ("STK500", stk500, 4),
    ("TMC2209", tmc2209, 2),
    ("LX-16A", lx16a, 2),
    ("A02YYUW", a02yyuw, 4),
    ("CSE7766", cse7766, 1),
    ("Nextion", more::nextion, 2),
    ("K-line", more::k_line, 2),
    ("UPDI", more::updi, 3),
    ("S.Port", more::s_port, 4),
    ("Pelco-D", more::pelco_d, 1),
    ("VISCA", more::visca, 2),
    ("M-Bus", more::m_bus, 1),
    ("DL/T 645", more::dlt645, 1),
    ("JBD BMS", more::jbd, 1),
    ("Daly BMS", more::daly, 1),
    ("LD2450", more::ld2450, 1),
    ("RTCM 3", links::rtcm3, 1),
    ("SML", links::sml, 1),
    ("EnOcean", links::enocean, 1),
    ("Zigbee (TI)", links::zigbee, 3),
    ("Z-Wave", links::z_wave, 4),
    ("Bluetooth HCI", links::bluetooth, 3),
    ("STM32 bootloader", links::stm32, 4),
    ("SUMD", links::sumd, 1),
    ("SRXL2", links::srxl2, 1),
    ("Spektrum satellite", links::satellite, 3),
    ("PPP", links::ppp, 1),
    ("SWO (ITM)", links::swo, 1),
    ("KNX", links::knx, 1),
    ("Smart card", links::smart_card, 2),
    ("SDI-12", links::sdi12, 2),
];

pub(crate) fn said(n: usize, text: impl Into<String>) -> Option<Said> {
    Some(Said(n, text.into(), vec![]))
}

const DUST: &str = "ug/m3";
pub(crate) const CELSIUS: &str = "\u{b0}C";

fn place(latitude: f64, longitude: f64, height: f64) -> Vec<Value> {
    vec![
        val("latitude", latitude, "\u{b0}"),
        val("longitude", longitude, "\u{b0}"),
        val("height", height, "m"),
    ]
}

fn turned(roll: f64, pitch: f64, yaw: f64) -> Vec<Value> {
    let of = [("roll", roll), ("pitch", pitch), ("yaw", yaw)];
    of.map(|(name, v)| val(name, (v * 100.0).round() / 100.0, "\u{b0}"))
        .into()
}

pub(crate) fn be16(b: &[u8], k: usize) -> u16 {
    u16::from_be_bytes([b[k], b[k + 1]])
}

pub(crate) fn le16(b: &[u8], k: usize) -> u16 {
    u16::from_le_bytes([b[k], b[k + 1]])
}

fn i16le(b: &[u8], k: usize) -> i16 {
    le16(b, k) as i16
}

pub(crate) fn le32(b: &[u8], k: usize) -> u32 {
    u32::from_le_bytes([b[k], b[k + 1], b[k + 2], b[k + 3]])
}

fn f32le(b: &[u8], k: usize) -> f64 {
    f32::from_bits(le32(b, k)) as f64
}

pub(crate) fn sum(b: &[u8]) -> u8 {
    b.iter().fold(0, |s, x| s.wrapping_add(*x))
}

fn sum16(b: &[u8]) -> u16 {
    b.iter().fold(0, |s, x| s.wrapping_add(*x as u16))
}

fn xor(b: &[u8]) -> u8 {
    b.iter().fold(0, |s, x| s ^ x)
}

/// Bytes in hex, the first few of many.
pub(crate) fn hex(b: &[u8]) -> String {
    const MOST: usize = 16;
    if b.len() <= MOST {
        return crate::serial::spaced(b);
    }
    format!("{} ... ({} bytes)", crate::serial::spaced(&b[..MOST]), b.len())
}

pub(crate) fn with(head: impl std::fmt::Display, data: &[u8]) -> String {
    if data.is_empty() {
        head.to_string()
    } else {
        format!("{head}: {}", hex(data))
    }
}

/// The name of a code, or the code.
pub(crate) fn name(k: u32, of: &[(u32, &str)], or: &str) -> String {
    of.iter()
        .find(|x| x.0 == k)
        .map_or_else(|| format!("{or} 0x{k:02x}"), |x| x.1.into())
}

fn ascii(b: &[u8]) -> String {
    let shown = |&x: &u8| if (32..127).contains(&x) { x as char } else { '.' };
    b.iter().map(shown).collect()
}

/// A 125 kHz tag's number (RDM6300, RDM630, ID-12): five bytes as hex digits, and their XOR.
fn rdm6300(b: &[u8]) -> Option<Said> {
    let digits = b.get(1..13).filter(|_| b[0] == 2)?;
    let d: Vec<u8> = (digits.chunks(2))
        .map(|x| u8::from_str_radix(std::str::from_utf8(x).ok()?, 16).ok())
        .collect::<Option<_>>()?;
    let n = match b.get(13..)? {
        [3, ..] => 14,
        [13, 10, 3, ..] => 16,
        _ => return None,
    };
    if xor(&d) != 0 {
        return None;
    }
    let tag = String::from_utf8_lossy(&digits[..10]).to_uppercase();
    let id = u32::from_be_bytes([d[1], d[2], d[3], d[4]]);
    Some(Said(
        n,
        format!("tag {tag} ({id:010})"),
        vec![json!({"name": "tag", "value": tag, "unit": ""})],
    ))
}

/// Plantower's dust sensors (PMS3003, 5003, 7003, A003).
fn pms5003(b: &[u8]) -> Option<Said> {
    if b.len() < 7 || b[..2] != [0x42, 0x4D] {
        return None;
    }
    let ok = |n: usize| b.len() >= n && sum16(&b[..n - 2]) == be16(b, n - 2);
    let asks = |c: u8, v: u8| match (c, v) {
        (0xE2, _) => "read".into(),
        (0xE1, 0) => "send when asked".into(),
        (0xE1, _) => "send by itself".into(),
        (0xE4, 0) => "sleep".into(),
        (0xE4, _) => "wake up".into(),
        _ => format!("command 0x{c:02x}"),
    };
    match be16(b, 2) as usize {
        len @ (20 | 28 | 36) if ok(4 + len) => {
            let [a, c, d] = [10, 12, 14].map(|k| be16(b, k));
            Some(Said(
                4 + len,
                format!("PM1.0 {a}, PM2.5 {c}, PM10 {d} ug/m3"),
                vec![val("PM1.0", a, DUST), val("PM2.5", c, DUST), val("PM10", d, DUST)],
            ))
        }
        4 if ok(8) => said(8, format!("{}: ok", asks(b[4], b[5]))),
        _ if ok(7) => said(7, asks(b[2], b[4])),
        _ => None,
    }
}

/// Nova's dust sensor.
fn sds011(b: &[u8]) -> Option<Said> {
    let whole = |n: usize, z: usize| b.len() >= n && b[n - 1] == 0xAB && sum(&b[2..z]) == b[z];
    if b.len() < 10 || b[0] != 0xAA {
        return None;
    }
    let does = |c: u8, set: u8, v: u8| match (c, set, v) {
        (2, 1, 0) => "send by itself".into(),
        (2, 1, _) => "send when asked".into(),
        (2, ..) => "how it sends".into(),
        (4, ..) => "read".into(),
        (5, ..) => "set its id".into(),
        (6, 1, 0) => "sleep".into(),
        (6, 1, _) => "wake up".into(),
        (6, ..) => "asleep or not".into(),
        (7, ..) => "firmware's date".into(),
        (8, 1, 0) => "measure all the time".into(),
        (8, 1, m) => format!("measure every {m} min"),
        (8, ..) => "how often it measures".into(),
        _ => format!("command 0x{c:02x}"),
    };
    match b[1] {
        0xC0 if whole(10, 8) => {
            let [a, c] = [2, 4].map(|k| le16(b, k) as f64 / 10.0);
            Some(Said(
                10,
                format!("PM2.5 {a:.1}, PM10 {c:.1} ug/m3"),
                vec![val("PM2.5", a, DUST), val("PM10", c, DUST)],
            ))
        }
        0xC5 if whole(10, 8) && b[2] == 7 => said(10, format!("firmware of 20{:02}-{:02}-{:02}", b[3], b[4], b[5])),
        0xC5 if whole(10, 8) => said(10, format!("{}: ok", does(b[2], b[3], b[4]))),
        0xB4 if whole(19, 17) => said(19, does(b[2], b[3], b[4])),
        _ => None,
    }
}

/// Winsen's CO2 sensors (MH-Z14, MH-Z19).
fn mhz19(b: &[u8]) -> Option<Said> {
    if b.len() < 9 || b[0] != 0xFF || sum(&b[1..9]) != 0 {
        return None;
    }
    let text = match (b[1], b[2]) {
        (1, 0x86) => "read the CO2".into(),
        (1, 0x79) => format!("self calibration {}", if b[3] == 0 { "off" } else { "on" }),
        (1, 0x87) => "calibrate at 400 ppm".into(),
        (1, 0x88) => format!("calibrate at {} ppm", be16(b, 3)),
        (1, 0x99) => format!("range: up to {} ppm", be16(b, 6)),
        (1, 0x78) => "how it sends".into(),
        (0x86, _) => {
            let (ppm, t) = (be16(b, 2), b[4] as i32 - 40);
            let mut v = vec![val("CO2", ppm, "ppm")];
            let mut text = format!("CO2 {ppm} ppm");
            if b[4] != 0 {
                v.push(val("temperature", t, CELSIUS));
                text += &format!(", {t} C");
            }
            return Some(Said(9, text, v));
        }
        (c @ (0x79 | 0x87 | 0x88 | 0x99 | 0x78), _) => format!("answer to 0x{c:02x}"),
        _ => return None,
    };
    said(9, text)
}

/// A music player of a card's files (DFPlayer Mini, YX5200).
fn dfplayer(b: &[u8]) -> Option<Said> {
    if b.len() < 8 || b[..3] != [0x7E, 0xFF, 6] {
        return None;
    }
    let check = 0u16.wrapping_sub(sum16(&b[1..7]));
    let n = match b {
        _ if b.len() >= 10 && be16(b, 7) == check && b[9] == 0xEF => 10,
        _ if b[7] == 0xEF => 8, // (its check may be left out)
        _ => return None,
    };
    let (p, hi, lo) = (be16(b, 5), b[5], b[6]);
    let text = match b[3] {
        0x01 => "next".into(),
        0x02 => "previous".into(),
        0x03 => format!("play track {p}"),
        0x04 => "louder".into(),
        0x05 => "quieter".into(),
        0x06 => format!("volume {p}"),
        0x07 => format!("equalizer {p}"),
        0x08 => format!("repeat track {p}"),
        0x09 => format!("source {p}"),
        0x0A => "sleep".into(),
        0x0C => "reset".into(),
        0x0D => "play".into(),
        0x0E => "pause".into(),
        0x0F => format!("play folder {hi}, track {lo}"),
        0x11 => format!("repeat all {}", if p == 0 { "off" } else { "on" }),
        0x12 => format!("play track {p} of the folder MP3"),
        0x13 => format!("play announcement {p}"),
        0x14 => format!("play folder {}, track {}", p >> 12, p & 0xFFF),
        0x15 => "stop the announcement".into(),
        0x16 => "stop".into(),
        0x17 => format!("repeat folder {p}"),
        0x18 => "play in any order".into(),
        0x3A => "a card or a stick put in".into(),
        0x3B => "a card or a stick taken out".into(),
        0x3C..=0x3E => format!("track {p} finished"),
        0x3F => "ready".into(),
        0x40 => {
            let why = [
                (1, "busy"),
                (2, "asleep"),
                (3, "a frame not whole"),
                (4, "a check that failed"),
                (5, "no such track"),
                (6, "track not found"),
            ];
            format!("error: {}", name(p as u32, &why, "code"))
        }
        0x41 => "ok".into(),
        0x42 => format!("status {p}"),
        0x43 => format!("volume {p}"),
        0x44 => format!("equalizer {p}"),
        0x47..=0x49 => format!("{p} tracks"),
        0x4B..=0x4D => format!("at track {p}"),
        0x4E => format!("{p} tracks in the folder"),
        0x4F => format!("{p} folders"),
        c => format!("command 0x{c:02x}, {p}"),
    };
    said(n, text)
}

/// Benewake's distance sensors (TFmini, TF-Luna).
fn tfmini(b: &[u8]) -> Option<Said> {
    if b.len() < 9 || b[..2] != [0x59, 0x59] || sum(&b[..8]) != b[8] {
        return None;
    }
    let (cm, amp, t) = (le16(b, 2), le16(b, 4), le16(b, 6) as f64 / 8.0 - 256.0);
    Some(Said(
        9,
        format!("{cm} cm, strength {amp}, {t:.1} C"),
        vec![
            val("distance", cm, "cm"),
            val("strength", amp, ""),
            val("temperature", t, CELSIUS),
        ],
    ))
}

/// WitMotion's motion sensors (WT901, JY901).
fn wt901(b: &[u8]) -> Option<Said> {
    if b.len() < 11 || b[0] != 0x55 || !(0x50..=0x5F).contains(&b[1]) || sum(&b[..10]) != b[10] {
        return None;
    }
    let of = |full: f64| [2, 4, 6].map(|k| i16le(b, k) as f64 * full / 32768.0);
    let three = |full: f64, digits: usize| of(full).map(|x| format!("{x:.digits$}")).join(" ");
    let values = match b[1] {
        0x51 => {
            let of = ["x", "y", "z"].into_iter().zip(of(16.0));
            of.map(|(axis, v)| val(&format!("acceleration {axis}"), (v * 1e4).round() / 1e4, "g"))
                .collect()
        }
        0x53 => {
            let [roll, pitch, yaw] = of(180.0);
            turned(roll, pitch, yaw)
        }
        0x56 => vec![
            val("pressure", le32(b, 2) as f64 / 100.0, "hPa"),
            val("height", le32(b, 6) as i32 as f64 / 100.0, "m"),
        ],
        _ => vec![],
    };
    let text = match b[1] {
        0x50 => format!(
            "20{:02}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
            b[2],
            b[3],
            b[4],
            b[5],
            b[6],
            b[7],
            le16(b, 8)
        ),
        0x51 => format!("acceleration {} g", three(16.0, 2)),
        0x52 => format!("turning {} deg/s", three(2000.0, 1)),
        0x53 => format!("angle {} deg", three(180.0, 1)),
        0x54 => format!("magnetic {} {} {}", i16le(b, 2), i16le(b, 4), i16le(b, 6)),
        0x56 => format!(
            "{:.1} hPa, height {:.2} m",
            le32(b, 2) as f64 / 100.0,
            le32(b, 6) as i32 as f64 / 100.0
        ),
        k => with(format!("data 0x{k:02x}"), &b[2..10]),
    };
    Some(Said(11, text, values))
}

fn ublox_name(class: u8, id: u8) -> String {
    let of = match class {
        1 => "NAV",
        2 => "RXM",
        4 => "INF",
        5 => "ACK",
        6 => "CFG",
        0x0A => "MON",
        0x0D => "TIM",
        0x13 => "MGA",
        0x27 => "SEC",
        _ => return format!("message {class:02x} {id:02x}"),
    };
    let ids: &[(u8, u8, &str)] = &[
        (1, 0x02, "POSLLH"),
        (1, 0x03, "STATUS"),
        (1, 0x04, "DOP"),
        (1, 0x06, "SOL"),
        (1, 0x07, "PVT"),
        (1, 0x12, "VELNED"),
        (1, 0x20, "TIMEGPS"),
        (1, 0x21, "TIMEUTC"),
        (1, 0x30, "SVINFO"),
        (1, 0x35, "SAT"),
        (1, 0x61, "EOE"),
        (5, 0, "NAK"),
        (5, 1, "ACK"),
        (6, 0x00, "PRT"),
        (6, 0x01, "MSG"),
        (6, 0x04, "RST"),
        (6, 0x08, "RATE"),
        (6, 0x09, "CFG"),
        (6, 0x11, "RXM"),
        (6, 0x16, "SBAS"),
        (6, 0x17, "NMEA"),
        (6, 0x23, "NAVX5"),
        (6, 0x24, "NAV5"),
        (6, 0x31, "TP5"),
        (6, 0x3B, "PM2"),
        (6, 0x3E, "GNSS"),
        (6, 0x8A, "VALSET"),
        (6, 0x8B, "VALGET"),
        (0x0A, 0x04, "VER"),
        (0x0A, 0x09, "HW"),
    ];
    match ids.iter().find(|x| (x.0, x.1) == (class, id)) {
        Some(x) => format!("{of}-{}", x.2),
        None => format!("{of} 0x{id:02x}"),
    }
}

/// u-blox's own frames (UBX), beside its GPS's NMEA.
pub(crate) fn ublox(b: &[u8]) -> Option<Said> {
    if b.len() < 8 || b[..2] != [0xB5, 0x62] {
        return None;
    }
    let n = 8 + le16(b, 4) as usize;
    let (x, y) = (b.get(2..n - 2)?.iter()).fold((0u8, 0u8), |(x, y), v| {
        let x = x.wrapping_add(*v);
        (x, y.wrapping_add(x))
    });
    if b.get(n - 2..n)? != [x, y] {
        return None;
    }
    let (class, id, d) = (b[2], b[3], &b[6..n - 2]);
    let what = ublox_name(class, id);
    if class == 5 && d.len() == 2 {
        return said(n, format!("{what} of {}", ublox_name(d[0], d[1])));
    }
    if (class, id) == (1, 7) && d.len() >= 84 {
        let fix = [
            "no fix",
            "dead reckoning",
            "2D",
            "3D",
            "3D and dead reckoning",
            "time only",
        ];
        let fix = fix.get(d[20] as usize).copied().unwrap_or("fix ?");
        let deg = |k: usize| le32(d, k) as i32 as f64 * 1e-7;
        let (lon, lat, m) = (deg(24), deg(28), le32(d, 36) as i32 as f64 / 1e3);
        let way = |x: f64, a: char, z: char| format!("{:.5} {}", x.abs(), if x < 0.0 { z } else { a });
        let mut text = format!(
            "{what} {}-{:02}-{:02} {:02}:{:02}:{:02}, {fix}, {} satellites",
            le16(d, 4),
            d[6],
            d[7],
            d[8],
            d[9],
            d[10],
            d[23]
        );
        let mut v = vec![val("satellites", d[23], "")];
        if (2..=4).contains(&d[20]) {
            text += &format!(", {} {}, {m:.1} m", way(lat, 'N', 'S'), way(lon, 'E', 'W'));
            v.extend(place(lat, lon, m));
        }
        return Some(Said(n, text, v));
    }
    let asks = if d.is_empty() && class != 5 { " ?" } else { "" };
    said(n, with(format!("{what}{asks}"), d))
}

/// CRC-16 of polynomial 0x8005, the highest bit first.
fn crc8005(b: &[u8]) -> u16 {
    b.iter().fold(0, |c, x| {
        (0..8).fold(c ^ (*x as u16) << 8, |c, _| {
            if c & 0x8000 != 0 { c << 1 ^ 0x8005 } else { c << 1 }
        })
    })
}

const SERVO: [(u32, &str); 11] = [
    (1, "ping"),
    (2, "read"),
    (3, "write"),
    (4, "write later"),
    (5, "do what was written"),
    (6, "factory reset"),
    (8, "restart"),
    (0x55, "answer"),
    (0x82, "read several"),
    (0x83, "write several"),
    (0x92, "read several places"),
];

/// Servos on one line: Dynamixel's two protocols (Feetech's STS and SCS servos speak the first).
fn dynamixel(b: &[u8]) -> Option<Said> {
    if b.len() < 6 || b[..2] != [0xFF, 0xFF] {
        return None;
    }
    let who = |id: u8| {
        if id == 0xFE {
            "all servos".into()
        } else {
            format!("servo {id}")
        }
    };
    if b[2..4] == [0xFD, 0] {
        let n = 7 + le16(b, 5) as usize;
        if b.len() < n.max(10) || n < 10 || crc8005(&b[..n - 2]) != le16(b, n - 2) {
            return None;
        }
        let (id, what, p) = (who(b[4]), b[7], &b[8..n - 2]);
        return said(
            n,
            match (what, p) {
                (2, [a, z, l, m]) => {
                    let (a, l) = (u16::from_le_bytes([*a, *z]), u16::from_le_bytes([*l, *m]));
                    format!("{id}: read {l} bytes at {a}")
                }
                (3 | 4, [a, z, d @ ..]) => {
                    let a = u16::from_le_bytes([*a, *z]);
                    format!("{id}: {} at {a}: {}", name(what as u32, &SERVO, ""), hex(d))
                }
                (0x55, [0, d @ ..]) => with(format!("{id}: answer"), d),
                (0x55, [e, d @ ..]) => with(format!("{id}: answer, error 0x{e:02x}"), d),
                _ => with(format!("{id}: {}", name(what as u32, &SERVO, "command")), p),
            },
        );
    }
    let (id, n) = (b[2], 4 + b[3] as usize);
    if id == 0xFF || !(6..=254).contains(&n) || b.len() < n || !sum(&b[2..n - 1]) != b[n - 1] {
        return None;
    }
    let (id, what, p) = (who(id), b[4], &b[5..n - 1]);
    let text = match (what, p) {
        (0, _) => with(format!("{id}: answer"), p), // (its error byte: none)
        (2, [a, l]) => format!("{id}: read {l} bytes at {a}"),
        (3 | 4, [a, d @ ..]) => format!("{id}: {} at {a}: {}", name(what as u32, &SERVO, ""), hex(d)),
        _ => with(format!("{id}: {}", name(what as u32, &SERVO, "command")), p),
    };
    said(n, text)
}

/// Fingerprint readers (R30x, AS608, ZFM-20).
fn r30x(b: &[u8]) -> Option<Said> {
    if b.len() < 12 || b[..2] != [0xEF, 1] {
        return None;
    }
    let n = 9 + be16(b, 7) as usize;
    if !(12..=9 + 258).contains(&n) || b.len() < n || sum16(&b[6..n - 2]) != be16(b, n - 2) {
        return None;
    }
    let d = &b[9..n - 2];
    let commands = [
        (0x01, "take an image"),
        (0x02, "image to features"),
        (0x03, "compare two"),
        (0x04, "search"),
        (0x05, "make a template"),
        (0x06, "store"),
        (0x07, "load"),
        (0x08, "send a template"),
        (0x09, "take a template"),
        (0x0A, "send the image"),
        (0x0C, "delete"),
        (0x0D, "delete all"),
        (0x0E, "set a parameter"),
        (0x0F, "read its parameters"),
        (0x12, "set the password"),
        (0x13, "check the password"),
        (0x1B, "search fast"),
        (0x1D, "how many are stored"),
        (0x35, "light"),
    ];
    let answers = [
        (0x00, "ok"),
        (0x01, "a frame not whole"),
        (0x02, "no finger"),
        (0x03, "no image taken"),
        (0x06, "image too messy"),
        (0x07, "too few features"),
        (0x08, "no match"),
        (0x09, "not found"),
        (0x0A, "the two do not agree"),
        (0x0B, "no such place"),
        (0x13, "wrong password"),
        (0x18, "flash error"),
    ];
    let text = match b[6] {
        1 => with(name(d[0] as u32, &commands, "command"), &d[1..]),
        7 => with(name(d[0] as u32, &answers, "error"), &d[1..]),
        2 => format!("data: {}", hex(d)),
        8 => format!("last data: {}", hex(d)),
        _ => return None,
    };
    said(n, text)
}

/// NXP's NFC reader on its high speed UART.
pub(crate) fn pn532(b: &[u8]) -> Option<Said> {
    if b.len() < 6 || b[..3] != [0, 0, 0xFF] {
        return None;
    }
    match b[3..6] {
        [0, 0xFF, 0] => return said(6, "ACK"),
        [0xFF, 0, 0] => return said(6, "NACK"),
        _ => {}
    }
    let len = b[3] as usize;
    if len < 2 || b[3].wrapping_add(b[4]) != 0 || b.len() < 6 + len || sum(&b[5..6 + len]) != 0 {
        return None;
    }
    let n = 6 + len + (b.get(6 + len) == Some(&0)) as usize;
    let commands = [
        (0x02, "firmware version"),
        (0x04, "status"),
        (0x06, "read a register"),
        (0x08, "write a register"),
        (0x12, "serial parameters"),
        (0x14, "set up the SAM"),
        (0x32, "set up the radio"),
        (0x40, "exchange"),
        (0x42, "send as it is"),
        (0x44, "deselect"),
        (0x4A, "look for a card"),
        (0x52, "release"),
        (0x60, "keep looking for a card"),
        (0x86, "as a card: get data"),
        (0x8C, "be a card"),
        (0x8E, "as a card: set data"),
    ];
    let (c, d) = (b[6], &b[7..5 + len]);
    match b[5] {
        0xD4 => said(n, with(name(c as u32, &commands, "command"), d)),
        0xD5 if c == 0x4B && d == [0] => said(n, "no card"),
        // (how many, its number, ATQA, SAK, the length of its UID, the UID)
        0xD5 if c == 0x4B && d.len() >= 6 && d.len() >= 6 + d[5] as usize => {
            let uid = crate::serial::spaced(&d[6..6 + d[5] as usize]);
            Some(Said(
                n,
                format!("card {uid}"),
                vec![json!({"name": "UID", "value": uid.replace(' ', ""), "unit": ""})],
            ))
        }
        0xD5 if c == 3 && d.len() == 4 => said(n, format!("PN5{:02x}, firmware {}.{}", d[0], d[1], d[2])),
        0xD5 => said(
            n,
            with(
                format!("answer: {}", name(c.wrapping_sub(1) as u32, &commands, "command")),
                d,
            ),
        ),
        _ => None,
    }
}

/// Digi's radios in API mode.
fn xbee(b: &[u8]) -> Option<Said> {
    if b.len() < 5 || b[0] != 0x7E {
        return None;
    }
    let n = 4 + be16(b, 1) as usize;
    if n < 6 || b.len() < n || sum(&b[3..n]) != 0xFF {
        return None;
    }
    let d = &b[4..n - 1];
    let far = |k: usize| crate::serial::spaced(&d[k..k + 8]).replace(' ', "");
    let net = |k: usize, port: usize| format!("{}.{}.{}.{}:{}", d[k], d[k + 1], d[k + 2], d[k + 3], be16(d, port));
    let text = match (b[3], d.len()) {
        (0x08 | 0x09, 3..) => with(format!("AT {}", ascii(&d[1..3])), &d[3..]),
        (0x88, 4..) => {
            let how = name(
                d[3] as u32,
                &[(0, "ok"), (1, "error"), (2, "no such command"), (3, "bad value")],
                "status",
            );
            with(format!("AT {}: {how}", ascii(&d[1..3])), &d[4..])
        }
        (0x10, 13..) => with(format!("send to {}", far(1)), &d[13..]),
        (0x17, 14..) => with(format!("AT {} to {}", ascii(&d[12..14]), far(1)), &d[14..]),
        (0x8A, 1) => name(
            d[0] as u32,
            &[
                (0, "powered up"),
                (1, "restarted by its watchdog"),
                (2, "joined"),
                (3, "left the network"),
                (6, "network started"),
            ],
            "status",
        ),
        (0x8B, 6) if d[4] == 0 => "sent".into(),
        (0x8B, 6) => format!("not sent (0x{:02x})", d[4]),
        (0x90, 11..) => with(format!("from {}", far(0)), &d[11..]),
        // (a network's: an address and its port)
        (0x20, 11..) => with(format!("send to {}", net(1, 5)), &d[11..]),
        (0xB0, 10..) => with(format!("from {}", net(0, 6)), &d[10..]),
        (0x89, 2) if d[1] == 0 => "sent".into(),
        (0x89, 2) => format!("not sent (0x{:02x})", d[1]),
        (k @ (0x00 | 0x01 | 0x11 | 0x80 | 0x81 | 0x82 | 0x83 | 0x91 | 0x92 | 0x95 | 0x97), _) => {
            with(format!("frame 0x{k:02x}"), d)
        }
        _ => return None,
    };
    said(n, text)
}

/// Hi-Link's 24 GHz presence radar.
fn ld2410(b: &[u8]) -> Option<Said> {
    let (report, end) = match b.get(..4)? {
        [0xF4, 0xF3, 0xF2, 0xF1] => (true, [0xF8, 0xF7, 0xF6, 0xF5]),
        [0xFD, 0xFC, 0xFB, 0xFA] => (false, [4, 3, 2, 1]),
        _ => return None,
    };
    let len = b
        .get(4..6)
        .map(|x| le16(x, 0) as usize)
        .filter(|l| (2..=128).contains(l))?;
    let n = 10 + len;
    if b.get(6 + len..n)? != end {
        return None;
    }
    let d = &b[6..6 + len];
    if !report {
        let (c, d) = (le16(d, 0), &d[2..]);
        let commands = [
            (0xFF, "start of settings"),
            (0xFE, "end of settings"),
            (0x60, "set the distances"),
            (0x61, "read the settings"),
            (0x62, "report in full"),
            (0x63, "report in short"),
            (0x64, "set the sensitivity"),
            (0xA0, "firmware version"),
            (0xA1, "set the baud rate"),
            (0xA2, "factory settings"),
            (0xA3, "restart"),
            (0xA4, "Bluetooth"),
        ];
        let what = name((c & 0xFF) as u32, &commands, "command");
        // (an answer: its command's number with 1 in the high byte, then 0 for done)
        return said(
            n,
            match (c >> 8, d) {
                (1, [0, 0, d @ ..]) => with(format!("{what}: ok"), d),
                (1, _) => format!("{what}: failed"),
                _ => with(what, d),
            },
        );
    }
    if len < 13 || d[1] != 0xAA {
        return None;
    }
    let (moving, still) = (le16(d, 3), le16(d, 6));
    let mut text = match d[2] {
        0 => "nobody".into(),
        1 => format!("moving at {moving} cm"),
        2 => format!("still at {still} cm"),
        3 => format!("moving at {moving} cm, still at {still} cm"),
        k => format!("state {k}"),
    };
    if d[0] == 1 {
        text += " (in full)";
    }
    let of = [(1, "moving", moving), (2, "still", still)];
    let values = of.into_iter().filter(|x| d[2] & x.0 != 0);
    Some(Said(n, text, values.map(|(_, name, cm)| val(name, cm, "cm")).collect()))
}

/// MAVLink's messages by number: each one's name and the byte its definition adds to the check.
const MAVLINK: [(u32, u8, &str); 48] = [
    (0, 50, "HEARTBEAT"),
    (1, 124, "SYS_STATUS"),
    (2, 137, "SYSTEM_TIME"),
    (4, 237, "PING"),
    (11, 89, "SET_MODE"),
    (20, 214, "PARAM_REQUEST_READ"),
    (21, 159, "PARAM_REQUEST_LIST"),
    (22, 220, "PARAM_VALUE"),
    (23, 168, "PARAM_SET"),
    (24, 24, "GPS_RAW_INT"),
    (26, 170, "SCALED_IMU"),
    (27, 144, "RAW_IMU"),
    (29, 115, "SCALED_PRESSURE"),
    (30, 39, "ATTITUDE"),
    (31, 246, "ATTITUDE_QUATERNION"),
    (32, 185, "LOCAL_POSITION_NED"),
    (33, 104, "GLOBAL_POSITION_INT"),
    (34, 237, "RC_CHANNELS_SCALED"),
    (35, 244, "RC_CHANNELS_RAW"),
    (36, 222, "SERVO_OUTPUT_RAW"),
    (42, 28, "MISSION_CURRENT"),
    (43, 132, "MISSION_REQUEST_LIST"),
    (44, 221, "MISSION_COUNT"),
    (47, 153, "MISSION_ACK"),
    (62, 183, "NAV_CONTROLLER_OUTPUT"),
    (65, 118, "RC_CHANNELS"),
    (66, 148, "REQUEST_DATA_STREAM"),
    (69, 243, "MANUAL_CONTROL"),
    (70, 124, "RC_CHANNELS_OVERRIDE"),
    (74, 20, "VFR_HUD"),
    (76, 152, "COMMAND_LONG"),
    (77, 143, "COMMAND_ACK"),
    (83, 22, "ATTITUDE_TARGET"),
    (87, 150, "POSITION_TARGET_GLOBAL_INT"),
    (105, 93, "HIGHRES_IMU"),
    (109, 185, "RADIO_STATUS"),
    (110, 84, "FILE_TRANSFER_PROTOCOL"),
    (111, 34, "TIMESYNC"),
    (116, 76, "SCALED_IMU2"),
    (125, 203, "POWER_STATUS"),
    (132, 85, "DISTANCE_SENSOR"),
    (136, 1, "TERRAIN_REPORT"),
    (137, 195, "SCALED_PRESSURE2"),
    (147, 154, "BATTERY_STATUS"),
    (148, 178, "AUTOPILOT_VERSION"),
    (241, 90, "VIBRATION"),
    (242, 104, "HOME_POSITION"),
    (253, 83, "STATUSTEXT"),
];

/// X.25's CRC, as MAVLink runs it (not turned over at the end).
fn x25(b: impl Iterator<Item = u8>) -> u16 {
    b.fold(0xFFFF, |c, x| {
        let t = x ^ (c as u8);
        let t = (t ^ (t << 4)) as u16;
        (c >> 8) ^ (t << 8) ^ (t << 3) ^ (t >> 4)
    })
}

/// A drone's telemetry, both versions of its frame.
fn mavlink(b: &[u8]) -> Option<Said> {
    let (head, tail) = match b[0] {
        0xFE => (6, 2),
        0xFD => (10, if b.get(2)? & 1 != 0 { 15 } else { 2 }), // (signed: 13 bytes more)
        _ => return None,
    };
    let end = head + *b.get(1)? as usize;
    let n = end + tail;
    if b.len() < n {
        return None;
    }
    let (sys, id) = if head == 6 {
        (b[3], b[5] as u32)
    } else {
        (b[5], u32::from_le_bytes([b[7], b[8], b[9], 0]))
    };
    let known = MAVLINK.iter().find(|m| m.0 == id);
    let what = match known {
        Some((_, extra, name)) => {
            let held = x25(b[1..end].iter().copied().chain([*extra])) == le16(b, end);
            held.then(|| name.to_string())?
        }
        // (a message of a kind not known here: its check cannot be made, the next one's start holds it)
        None if b.get(n).is_none_or(|x| *x == b[0]) => format!("message {id}"),
        None => return None,
    };
    // (the second version leaves out the zeros at a message's end)
    let mut d = b[head..end].to_vec();
    d.resize(64.max(d.len()), 0);
    let deg = |k: usize| f32le(&d, k).to_degrees();
    let mut v = vec![];
    let more = match id {
        1 => {
            let (mv, ca, left) = (le16(&d, 14), i16le(&d, 16), d[30] as i8);
            let mut s = format!(": battery {:.2} V", mv as f64 / 1e3);
            v = vec![val("battery", mv as f64 / 1e3, "V")];
            if ca >= 0 {
                s += &format!(", {:.2} A", ca as f64 / 100.0);
            }
            if left >= 0 {
                s += &format!(", {left} % left");
            }
            s
        }
        30 => {
            let [r, p, y] = [4, 8, 12].map(deg);
            v = turned(r, p, y);
            format!(": roll {r:.1}, pitch {p:.1}, yaw {y:.1} deg")
        }
        33 => {
            let at = |k: usize| le32(&d, k) as i32 as f64;
            let (lat, lon, h) = (at(4) * 1e-7, at(8) * 1e-7, at(16) / 1e3);
            v = place(lat, lon, h);
            format!(": {lat:.5}, {lon:.5}, {h:.1} m up")
        }
        76 => format!(": command {}", le16(&d, 28)),
        77 => format!(": command {}, result {}", le16(&d, 0), d[2]),
        253 => {
            let end = d[1..51].iter().position(|x| *x == 0).unwrap_or(50);
            format!(": {}", ascii(&d[1..1 + end]))
        }
        _ => String::new(),
    };
    Some(Said(n, format!("{what} of {sys}{more}"), v))
}

/// Flight controllers' settings (MultiWii's protocol; Betaflight, INAV).
fn msp(b: &[u8]) -> Option<Said> {
    if b.len() < 6 || b[..2] != *b"$M" || !b"<>!".contains(&b[2]) {
        return None;
    }
    let n = 6 + b[3] as usize;
    if b.len() < n || xor(&b[3..n]) != 0 {
        return None;
    }
    let names = [
        (1, "API_VERSION"),
        (2, "FC_VARIANT"),
        (3, "FC_VERSION"),
        (4, "BOARD_INFO"),
        (5, "BUILD_INFO"),
        (100, "IDENT"),
        (101, "STATUS"),
        (102, "RAW_IMU"),
        (103, "SERVO"),
        (104, "MOTOR"),
        (105, "RC"),
        (106, "RAW_GPS"),
        (108, "ATTITUDE"),
        (109, "ALTITUDE"),
        (110, "ANALOG"),
        (150, "STATUS_EX"),
        (200, "SET_RAW_RC"),
        (214, "SET_MOTOR"),
        (250, "EEPROM_WRITE"),
    ];
    let (what, d) = (name(b[4] as u32, &names, "command"), &b[5..n - 1]);
    let text = match (b[2], b[4], d.len()) {
        (b'!', ..) => format!("{what}: refused"),
        (b'>', 108, 6) => {
            let [r, p] = [0, 2].map(|k| i16le(d, k) as f64 / 10.0);
            let y = i16le(d, 4);
            let v = turned(r, p, y as f64);
            return Some(Said(
                n,
                format!("{what}: roll {r:.1}, pitch {p:.1}, heading {y} deg"),
                v,
            ));
        }
        (b'<', _, 0) => format!("{what} ?"),
        _ => with(what, d),
    };
    said(n, text)
}

/// Tuya's modules in household things, and the controllers beside them.
fn tuya(b: &[u8]) -> Option<Said> {
    if b.len() < 7 || b[..2] != [0x55, 0xAA] || b[2] > 3 {
        return None;
    }
    let n = 7 + be16(b, 4) as usize;
    if b.len() < n || sum(&b[..n - 1]) != b[n - 1] {
        return None;
    }
    let names = [
        (0, "heartbeat"),
        (1, "product"),
        (2, "working mode"),
        (3, "network state"),
        (4, "reset the network"),
        (5, "pair"),
        (6, "set"),
        (7, "report"),
        (8, "what is the state"),
        (0x1C, "time"),
    ];
    let (what, d) = (name(b[3] as u32, &names, "command"), &b[6..n - 1]);
    if !matches!(b[3], 6 | 7) {
        let text = if b[3] == 1 && !d.is_empty() {
            format!("{what}: {}", ascii(d))
        } else {
            with(what, d)
        };
        return said(n, text);
    }
    // (data points: number, type, length, value)
    let (mut k, mut points) = (0, vec![]);
    while k + 4 <= d.len() {
        let z = k + 4 + be16(d, k + 2) as usize;
        let x = d.get(k + 4..z)?;
        let whole = x.iter().take(4).fold(0u32, |s, v| s << 8 | *v as u32);
        points.push(match (d[k + 1], x.len()) {
            (1, 1) => format!("{} = {}", d[k], if x[0] != 0 { "on" } else { "off" }),
            (2, 4) => format!("{} = {}", d[k], whole as i32),
            (3, _) => format!("{} = \"{}\"", d[k], ascii(x)),
            (4 | 5, 1..=4) => format!("{} = {whole}", d[k]),
            _ => format!("{} = {}", d[k], hex(x)),
        });
        k = z;
    }
    said(n, format!("{what}: {}", points.join(", ")))
}

/// Espressif's bootloader, as esptool speaks to it: each frame between two 0xC0.
fn esp(b: &[u8]) -> Option<Said> {
    if b[0] != 0xC0 || !matches!(b.get(1), Some(0 | 1)) {
        return None;
    }
    let end = 1 + b[1..].iter().position(|x| *x == 0xC0)?;
    let (mut d, mut raw) = (vec![], b[1..end].iter());
    while let Some(x) = raw.next() {
        d.push(match x {
            0xDB => match raw.next()? {
                0xDC => 0xC0,
                0xDD => 0xDB,
                _ => return None,
            },
            _ => *x,
        });
    }
    if d.len() < 8 || d.len() != 8 + le16(&d, 2) as usize {
        return None;
    }
    let names = [
        (0x02, "FLASH_BEGIN"),
        (0x03, "FLASH_DATA"),
        (0x04, "FLASH_END"),
        (0x05, "MEM_BEGIN"),
        (0x06, "MEM_END"),
        (0x07, "MEM_DATA"),
        (0x08, "SYNC"),
        (0x09, "WRITE_REG"),
        (0x0A, "READ_REG"),
        (0x0B, "SPI_SET_PARAMS"),
        (0x0D, "SPI_ATTACH"),
        (0x0F, "CHANGE_BAUDRATE"),
        (0x10, "FLASH_DEFL_BEGIN"),
        (0x11, "FLASH_DEFL_DATA"),
        (0x12, "FLASH_DEFL_END"),
        (0x13, "SPI_FLASH_MD5"),
        (0x14, "GET_SECURITY_INFO"),
        (0xD0, "ERASE_FLASH"),
        (0xD1, "ERASE_REGION"),
        (0xD2, "READ_FLASH"),
        (0xD3, "RUN_USER_CODE"),
    ];
    let (answer, k, value, p) = (d[0] == 1, d[1], le32(&d, 4), &d[8..]);
    let what = name(k as u32, &names, "command");
    let w = |i: usize| le32(p, 4 * i);
    let text = match (answer, k, p.len()) {
        // (its last bytes: two, or four of the chip's own, the first of them whether it failed)
        (true, _, 2 | 4) if p[0] != 0 => format!("{what}: failed (0x{:02x})", p[1]),
        (true, 0x0A, _) => format!("READ_REG: 0x{value:08x}"),
        (true, _, 2 | 4) => format!("{what}: ok"),
        (true, ..) => with(format!("{what}: ok"), p),
        (_, 0x08, _) => what,
        (_, 0x0A, 4) => format!("{what} 0x{:08x}", w(0)),
        (_, 0x09, 16) => format!("{what} 0x{:08x} = 0x{:08x}", w(0), w(1)),
        (_, 0x02 | 0x05 | 0x10, 16..) => format!("{what}: {} bytes at 0x{:x}", w(0), w(3)),
        (_, 0x03 | 0x07 | 0x11, 16..) => format!("{what}: block {}, {} bytes", w(1), w(0)),
        (_, 0x0F, 8) => format!("{what}: {} baud", w(0)),
        _ => with(what, p),
    };
    said(end + 1, text)
}

/// AVR programmers and bootloaders of the second protocol (an Arduino Mega's).
fn stk500v2(b: &[u8]) -> Option<Said> {
    if b.len() < 7 || b[0] != 0x1B || b[4] != 0x0E {
        return None;
    }
    let n = 6 + be16(b, 2) as usize;
    if n < 7 || b.len() < n || xor(&b[..n]) != 0 {
        return None;
    }
    let names = [
        (0x01, "sign on"),
        (0x02, "set a parameter"),
        (0x03, "read a parameter"),
        (0x06, "go to an address"),
        (0x10, "start programming"),
        (0x11, "stop programming"),
        (0x12, "erase the chip"),
        (0x13, "write flash"),
        (0x14, "read flash"),
        (0x15, "write EEPROM"),
        (0x16, "read EEPROM"),
        (0x18, "read a fuse"),
        (0x1A, "read the lock bits"),
        (0x1B, "read the signature"),
        (0x1D, "SPI"),
    ];
    let (what, d) = (name(b[5] as u32, &names, "command"), &b[6..n - 1]);
    let text = match (b[5], d) {
        (1, [0, l, name @ ..]) if *l as usize == name.len() => format!("{what}: ok, {}", ascii(name)),
        (_, [0]) => format!("{what}: ok"),
        (6, [_, _, _, _]) => {
            let at = u32::from_be_bytes([d[0], d[1], d[2], d[3]]) & 0x7FFF_FFFF;
            format!("{what}: 0x{:05x}", at * 2)
        }
        _ => with(what, d),
    };
    said(n, text)
}

/// The first protocol, an Arduino Uno's: commands that end in a space, answers between 0x14 and 0x10.
fn stk500(b: &[u8]) -> Option<Said> {
    let ends = |n: usize| (b.get(n - 1) == Some(&0x20)).then_some(n);
    match b[0] {
        0x30 => said(ends(2)?, "sync"),
        0x31 => said(ends(2)?, "sign on"),
        0x41 => said(ends(3)?, format!("read parameter 0x{:02x}", b[1])),
        0x42 => said(ends(22)?, "set up the device"),
        0x45 => said(ends(7).or_else(|| ends(6))?, "set up the device further"),
        0x50 => said(ends(2)?, "start programming"),
        0x51 => said(ends(2)?, "stop programming"),
        0x55 => said(ends(4)?, format!("go to 0x{:04x}", le16(b, 1) as u32 * 2)),
        0x56 => said(ends(6)?, format!("SPI: {}", hex(&b[1..5]))),
        0x75 => said(ends(2)?, "read the signature"),
        c @ (0x64 | 0x74) if b.len() >= 5 && matches!(b[3], b'F' | b'E') => {
            let len = be16(b, 1) as usize;
            let of = if b[3] == b'F' { "flash" } else { "EEPROM" };
            let (n, does) = if c == 0x64 { (5 + len, "write") } else { (5, "read") };
            said(ends(n)?, format!("{does} {len} bytes of {of}"))
        }
        // (as long as what was asked for: what a page, a signature, a parameter and nothing are)
        0x14 => [0, 1, 3, 4, 128, 256].iter().find_map(|len| {
            let after = b.get(len + 2);
            (b.get(len + 1) == Some(&0x10) && after.is_none_or(|x| *x == 0x14))
                .then(|| Said(len + 2, with("ok", &b[1..1 + len]), vec![]))
        }),
        _ => None,
    }
}

/// Trinamic's stepper drivers on one line (TMC2208, TMC2209, TMC2225).
fn tmc2209(b: &[u8]) -> Option<Said> {
    let crc = |b: &[u8]| {
        b.iter().fold(0u8, |c, x| {
            (0..8).fold(c, |c, k| {
                if (c >> 7) ^ (x >> k & 1) != 0 {
                    c << 1 ^ 7
                } else {
                    c << 1
                }
            })
        })
    };
    if b.len() < 4 || b[0] != 5 || !(b[1] < 4 || b[1] == 0xFF) {
        return None;
    }
    let names = [
        (0x00, "GCONF"),
        (0x01, "GSTAT"),
        (0x02, "IFCNT"),
        (0x03, "SLAVECONF"),
        (0x06, "IOIN"),
        (0x10, "IHOLD_IRUN"),
        (0x11, "TPOWERDOWN"),
        (0x12, "TSTEP"),
        (0x13, "TPWMTHRS"),
        (0x14, "TCOOLTHRS"),
        (0x22, "VACTUAL"),
        (0x40, "SGTHRS"),
        (0x41, "SG_RESULT"),
        (0x42, "COOLCONF"),
        (0x6A, "MSCNT"),
        (0x6B, "MSCURACT"),
        (0x6C, "CHOPCONF"),
        (0x6F, "DRV_STATUS"),
        (0x70, "PWMCONF"),
        (0x71, "PWM_SCALE"),
        (0x72, "PWM_AUTO"),
    ];
    let reg = name((b[2] & 0x7F) as u32, &names, "register");
    if b.len() >= 8 && crc(&b[..7]) == b[7] && (b[1] == 0xFF) == (b[2] < 0x80) {
        let v = u32::from_be_bytes([b[3], b[4], b[5], b[6]]);
        let what = if b[1] == 0xFF {
            reg
        } else {
            format!("driver {}: write {reg}", b[1])
        };
        return said(8, format!("{what} = 0x{v:08x}"));
    }
    (b[1] < 4 && b[2] < 0x80 && crc(&b[..3]) == b[3]).then(|| Said(4, format!("driver {}: read {reg}", b[1]), vec![]))
}

/// Hiwonder's bus servos.
fn lx16a(b: &[u8]) -> Option<Said> {
    if b.len() < 6 || b[..2] != [0x55, 0x55] || !(3..=7).contains(&b[3]) {
        return None;
    }
    let n = 3 + b[3] as usize;
    if b.len() < n || !sum(&b[2..n - 1]) != b[n - 1] {
        return None;
    }
    let who = if b[2] == 0xFE {
        "all servos".into()
    } else {
        format!("servo {}", b[2])
    };
    let d = &b[5..n - 1];
    let text = match (b[4], d.len()) {
        (1, 4) => format!("move to {} in {} ms", le16(d, 0), le16(d, 2)),
        (7, 4) => format!("move later to {} in {} ms", le16(d, 0), le16(d, 2)),
        (11, _) => "start".into(),
        (12, _) => "stop".into(),
        (14, _) => "what is your id".into(),
        (26, 0) => "how warm".into(),
        (26, 1) => format!("{} C", d[0]),
        (27, 0) => "what voltage".into(),
        (27, 2) => format!("{:.2} V", le16(d, 0) as f64 / 1e3),
        (28, 0) => "where are you".into(),
        (28, 2) => format!("at {}", i16le(d, 0)),
        (31, 1) => if d[0] == 0 { "let go" } else { "hold" }.into(),
        (c, _) => with(format!("command {c}"), d),
    };
    said(n, format!("{who}: {text}"))
}

/// Ultrasonic distance sensors that send by themselves (A02YYUW, JSN-SR04T in its serial mode).
fn a02yyuw(b: &[u8]) -> Option<Said> {
    const MOST_MM: u16 = 7500;
    if b.len() < 4 || b[0] != 0xFF || sum(&b[..3]) != b[3] || be16(b, 1) > MOST_MM {
        return None;
    }
    let mm = be16(b, 1);
    Some(Said(4, format!("{mm} mm"), vec![val("distance", mm, "mm")]))
}

/// The power meter of a wireless socket (CSE7766, HLW8032).
fn cse7766(b: &[u8]) -> Option<Said> {
    if b.len() < 24 || b[1] != 0x5A || !matches!(b[0], 0x55 | 0xAA | 0xF0..) || sum(&b[2..23]) != b[23] {
        return None;
    }
    if b[0] == 0xAA {
        return said(24, "not calibrated");
    }
    let of = |k: usize| u32::from_be_bytes([0, b[k], b[k + 1], b[k + 2]]) as f64;
    let over = |bit: u8| b[0] >= 0xF0 && b[0] & bit != 0; // (too little of it to measure)
    let ratio = |k: usize, bit: u8| {
        if over(bit) || of(k + 3) == 0.0 {
            0.0
        } else {
            of(k) / of(k + 3)
        }
    };
    let (v, a, w) = (ratio(2, 8), ratio(8, 4), ratio(14, 2));
    Some(Said(
        24,
        format!("{v:.1} V, {a:.3} A, {w:.1} W"),
        vec![val("voltage", v, "V"), val("current", a, "A"), val("power", w, "W")],
    ))
}

/// Where each frame of `reader` starts, and what it says.
fn all(v: &[u8], reader: Reader) -> Vec<(usize, Said)> {
    let (mut out, mut k) = (vec![], 0);
    while k < v.len() {
        match reader(&v[k..]) {
            Some(x) => {
                let n = x.0;
                out.push((k, x));
                k += n;
            }
            None => k += 1,
        }
    }
    out
}

/// Whether the bytes are all text (UTF-8, with the breaks and the escapes a terminal takes).
fn is_text(v: &[u8]) -> bool {
    let shown = |c: char| !c.is_control() || matches!(c, '\t' | '\r' | '\n' | '\u{1b}');
    std::str::from_utf8(v).is_ok_and(|s| s.chars().all(shown))
}

/// Whether the frames of a kind whose check is weak are more than a chance. A line that says the same thing again and
/// again says a chance again and again too, so how many there are is no measure: how many differ is, or one whose
/// check is a good one.
fn no_chance(module: &str, v: &[u8], got: &[(usize, Said)], least: usize) -> bool {
    let differ = || {
        let each: std::collections::BTreeSet<&[u8]> = got.iter().map(|(k, x)| &v[*k..k + x.0]).collect();
        each.len() >= least
    };
    let any = |f: &dyn Fn(&str) -> bool| got.iter().any(|(_, x)| f(&x.1));
    match module {
        // (its data has an XOR alone: a command, itself and its complement, goes before each)
        "STM32 bootloader" => 4 * got.iter().filter(|(_, x)| x.0 <= 2).count() >= got.len(),
        // (a message not known here has no check)
        "MAVLink" => any(&|t| !t.starts_with("message ")),
        "Smart card" => differ() && any(&|t| t.starts_with("the card wakes") || t.contains(": ok")),
        "Bluetooth HCI" | "UPDI" => differ(),
        _ => true,
    }
}

/// The frames in a line's bytes (`st`: their ticks, `cs`: a character's) of the module that says most of them; none
/// where they hold few of the bytes.
pub fn frames(v: &[u8], st: &[i64], cs: f64) -> Vec<Value> {
    let held = |x: &[(usize, Said)]| x.iter().map(|f| f.1.0).sum::<usize>();
    let text = is_text(v);
    let best = READERS
        .iter()
        .filter(|(module, ..)| !text || *module == "SDI-12") // (the only one that talks in text)
        .map(|(module, reader, least)| (module, all(v, *reader), least))
        .filter(|(_, x, least)| x.len() >= **least && held(x) as f64 >= SHARE * v.len() as f64)
        .filter(|(module, x, least)| no_chance(module, v, x, **least))
        .reduce(|a, b| if held(&b.1) > held(&a.1) { b } else { a });
    let Some((module, got, _)) = best else { return vec![] };
    got.into_iter()
        .map(|(k, Said(n, text, values))| {
            let mut m = json!({"module": module, "text": format!("{module}: {text}"), "s": st[k],
                               "e": crate::serial::last(st[k + n - 1], cs)});
            if !values.is_empty() {
                m["values"] = values.into();
            }
            m
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn says(b: &[u8]) -> Vec<String> {
        let st: Vec<i64> = (0..b.len() as i64).map(|k| 10 * k).collect();
        let text = |m: &Value| m["text"].as_str().unwrap_or("").to_string();
        frames(b, &st, 10.0).iter().map(text).collect()
    }

    /// Frames from the makers' own documents.
    #[test]
    fn frames_of_the_documents() {
        assert_eq!(crc8005(&[0xFF, 0xFF, 0xFD, 0, 1, 3, 0, 1]), 0x4E19);
        assert_eq!(x25(b"123456789".iter().copied()), 0x6F91);
        assert_eq!(says(&[0xFF, 1, 0x86, 0, 0, 0, 0, 0, 0x79]), ["MH-Z19: read the CO2"]);
        assert_eq!(
            says(&[0x7E, 0xFF, 6, 6, 0, 0, 0x1E, 0xFE, 0xD7, 0xEF]),
            ["DFPlayer: volume 30"]
        );
        assert_eq!(says(&[5, 0, 0, 0x48].repeat(2)), ["TMC2209: driver 0: read GCONF"; 2]);
        assert_eq!(says(&[0xDD, 0xA5, 3, 0, 0xFF, 0xFD, 0x77]), ["JBD BMS: state?"]);
        assert_eq!(says(&[0xFF, 1, 0, 8, 0, 0x20, 0x29]), ["Pelco-D: camera 1: up 32"]);
        assert_eq!(says(&[0x10, 0x40, 1, 0x41, 0x16]), ["M-Bus: meter 1: reset"]);
        assert_eq!(
            says(&[0x81, 1, 4, 0, 2, 0xFF, 0x90, 0x41, 0xFF, 0x90, 0x51, 0xFF]),
            [
                "VISCA: camera 1: power on",
                "VISCA: from camera 1: taken",
                "VISCA: from camera 1: done"
            ]
        );
        assert_eq!(
            says(&[
                0x68, 0x6A, 0xF1, 1, 0x0C, 0xD0, 0x48, 0x6B, 0x10, 0x41, 0x0C, 0x1A, 0xF8, 0x22
            ]),
            ["K-line: to 33: engine speed?", "K-line: from 10: engine speed 1726 rpm"]
        );
        assert!(says(b"Hello, world! Nothing of a module here.\r\n").is_empty());
    }

    /// Whatever comes, cut anywhere: no reader reads past the end.
    #[test]
    fn any_bytes_at_all() {
        let mut x = 0x2545_F491u32;
        let mut next = || {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x as u8
        };
        let heads: [&[u8]; 40] = [
            b"page 1\xFF\xFF",
            &[0x71],
            &[0x68, 0x6A, 0xF1, 1],
            &[0x82, 0xF1, 0x11],
            &[0x80, 0xF1, 0x11, 9],
            &[0x55, 0xA0, 9, 0x55, 0x24],
            &[0x55, 0x44],
            &[0x55, 0xE5],
            &[0x7E, 0xA1, 0x10],
            &[0xFF, 1, 0],
            &[0x81, 1, 4],
            &[0x68, 20, 20, 0x68, 8, 1, 0x72],
            &[0xFE, 0xFE, 0x68, 1, 1, 1, 1, 1, 1, 0x68, 0x91, 4],
            &[0xDD, 3, 0, 27],
            &[0xA5, 1, 0x90, 8],
            &[0xAA, 0xFF, 3, 0],
            &[2],
            &[0x42, 0x4D, 0, 28],
            &[0xAA, 0xC0],
            &[0xFF, 1],
            &[0x7E, 0xFF, 6],
            &[0x59, 0x59],
            &[0x55, 0x51],
            &[0xB5, 0x62, 1, 7, 4, 0],
            &[0xFF, 0xFF, 1, 4],
            &[0xFF, 0xFF, 0xFD, 0, 1, 7, 0],
            &[0xEF, 1],
            &[0, 0, 0xFF, 5, 0xFB],
            &[0x7E, 0, 9],
            &[0xF4, 0xF3, 0xF2, 0xF1, 13, 0],
            &[0xFE, 9],
            &[0xFD, 9, 1],
            b"$M<",
            &[0x55, 0xAA, 0, 7, 0, 5],
            &[0xC0, 0, 10, 4, 0],
            &[0x1B, 1, 0, 1, 0x0E],
            &[0x64, 0, 8, b'F'],
            &[5, 0],
            &[0x55, 0x55, 1, 7],
            &[0x55, 0x5A],
        ];
        for h in heads {
            for n in 0..60 {
                let mut b = h.to_vec();
                b.extend((0..n).map(|_| next()));
                for (_, reader, _) in READERS {
                    if let Some(Said(k, ..)) = reader(&b) {
                        assert!(0 < k && k <= b.len());
                    }
                }
                frames(&b, &vec![0; b.len()], 1.0);
            }
        }
    }

    /// How often a frame of no module at all, sent again and again, is taken for one.
    #[test]
    fn a_frame_of_no_module_sent_again_and_again() {
        const FRAMES: u32 = 200;
        let mut x = 0x1234_5678_9ABC_DEF1u64;
        let mut next = move || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 32) as u32
        };
        let mut n: std::collections::BTreeMap<(String, String), u32> = Default::default();
        for kind in ["text", "binary", "counted", "small"] {
            for _ in 0..FRAMES {
                let len = 5 + next() as usize % 50;
                let mut f: Vec<u8> = (0..len)
                    .map(|_| match kind {
                        "text" => b" etaoinshrdlu0123456789ETAOIN:=,."[next() as usize % 33],
                        "small" => (next() % 16) as u8,
                        _ => next() as u8,
                    })
                    .collect();
                if kind == "text" {
                    f.extend(b"\r\n");
                }
                let mut v = vec![];
                for k in 0..12u8 {
                    if kind == "counted" {
                        f[2] = k;
                    }
                    v.extend(&f);
                }
                let st: Vec<i64> = (0..v.len() as i64).map(|k| 10 * k).collect();
                if let Some(m) = frames(&v, &st, 10.0).first() {
                    *n.entry((kind.into(), m["module"].as_str().unwrap().into()))
                        .or_default() += 1;
                }
            }
        }
        assert!(!n.keys().any(|k| k.0 == "text"), "{n:?}");
        assert!(n.values().sum::<u32>() <= FRAMES * 3 * 2 / 100, "{n:?}"); // (2 % of the binary ones at most)
        let hello = b"Hello, wireskein!\r\n".repeat(200);
        assert!(says(&hello).is_empty());
    }
}
