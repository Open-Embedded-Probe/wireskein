//! Device packs (Python's `_engine/devices.py`): declarative descriptions of devices (`decl/devices/<bus>/...toml`)
//! matched against an I2C bus's transactions and an SPI bus's transfers.
//!
//! - register_map: a pointer write then a read; identity registers whose value names the chip.
//! - command_table: command codes with their response lengths and checks (SHT30's CRC, SPI NOR's JEDEC ID).
//!
//! Evidence levels: identified (an identity matched, or checks passed), consistent (the traffic fits the table),
//! address_only (only the bus address: never a claim, a candidate list). Only the packs' [device] headers are read up
//! front; a pack's tables are parsed when its bus address (or its bus) is first seen.

use serde_json::{Map, Value, json};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

macro_rules! built_in {
    ($($rel:literal),* $(,)?) => {
        &[$(($rel, include_str!(concat!("../../../src/wireskein/decl/devices/", $rel)))),*]
    };
}

/// WireSkein's own packs (src/wireskein/decl/devices), built in: every one there (a test looks).
const BUILTIN: &[(&str, &str)] = built_in![
    "i2c/analog/adxl345.toml",
    "i2c/aosong/aht20.toml",
    "i2c/bosch/bme280.toml",
    "i2c/bosch/bme680.toml",
    "i2c/bosch/bmp180.toml",
    "i2c/bosch/bmp280.toml",
    "i2c/bosch/bmp388.toml",
    "i2c/bosch/bmp390.toml",
    "i2c/bosch/bno055.toml",
    "i2c/broadcom/apds9960.toml",
    "i2c/hitachi/hd44780.toml",
    "i2c/honeywell/hmc5883l.toml",
    "i2c/invensense/mpu6050.toml",
    "i2c/invensense/mpu6500.toml",
    "i2c/invensense/mpu9250.toml",
    "i2c/maxim/ds3231.toml",
    "i2c/maxim/max30102.toml",
    "i2c/microchip/mcp9808.toml",
    "i2c/nxp/pcf8563.toml",
    "i2c/qst/qmp6988.toml",
    "i2c/rohm/bh1750.toml",
    "i2c/sensirion/scd4x.toml",
    "i2c/sensirion/sgp30.toml",
    "i2c/sensirion/sht30.toml",
    "i2c/sensirion/sht4x.toml",
    "i2c/sensirion/shtc3.toml",
    "i2c/silabs/si7021.toml",
    "i2c/solomon/ssd1306.toml",
    "i2c/st/lis3dh.toml",
    "i2c/st/lps22hb.toml",
    "i2c/st/lsm6ds3.toml",
    "i2c/st/lsm6dsl.toml",
    "i2c/st/lsm6dso.toml",
    "i2c/st/vl53l0x.toml",
    "i2c/ti/ads1115.toml",
    "i2c/ti/hdc1080.toml",
    "i2c/ti/ina226.toml",
    "i2c/ti/tmp117.toml",
    "i2c/titan/tm1637.toml",
    "spi/display/displays.toml",
    "spi/flash/spi_nor.toml",
    "spi/radio/cc1101.toml",
];

const FORMAT: &str = "wireskein-device/1";

#[derive(Debug, Clone)]
struct Header {
    bus: String,
    addresses: Vec<i64>,
}

enum Source {
    Text(&'static str),
    File(PathBuf),
    /// a pack's text given in memory (`device_packs`: the web app's definitions read in the browser)
    Owned(String),
}

struct Entry {
    rel: String,
    header: Header,
    source: Source,
}

/// The packs selected (by path patterns relative to their root: "i2c/**", "!i2c/qst/**"), their tables parsed when
/// first needed.
pub struct PackSet {
    entries: Vec<Entry>,
    full: RefCell<BTreeMap<usize, toml::Table>>,
}

fn int(v: &toml::Value) -> Option<i64> {
    v.as_integer()
}

/// The [device] header of a pack's text, read alone (the tables after it are not parsed).
fn header_of(text: &str) -> Option<Header> {
    let mut sect = String::new();
    let mut inside = false;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            if inside {
                break;
            }
            inside = t == "[device]";
        }
        if inside || t.starts_with("format") {
            sect.push_str(line);
            sect.push('\n');
        }
    }
    let d: toml::Table = toml::from_str(&sect).ok()?;
    if d.get("format").and_then(|v| v.as_str()) != Some(FORMAT) {
        return None;
    }
    let dev = d.get("device")?.as_table()?;
    Some(Header {
        bus: dev.get("bus")?.as_str()?.to_string(),
        addresses: dev
            .get("addresses")
            .and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(int).collect())
            .unwrap_or_default(),
    })
}

/// A path pattern matching a relative path: "**" any number of folders, "*" and "?" inside one name; "x/**"
/// everything below x.
fn glob(pat: &str, path: &str) -> bool {
    fn seg(p: &[u8], s: &[u8]) -> bool {
        match (p.first(), s.first()) {
            (None, None) => true,
            (Some(b'*'), _) => seg(&p[1..], s) || (!s.is_empty() && s[0] != b'/' && seg(p, &s[1..])),
            (Some(b'?'), Some(&c)) if c != b'/' => seg(&p[1..], &s[1..]),
            (Some(&a), Some(&b)) if a == b => seg(&p[1..], &s[1..]),
            _ => false,
        }
    }
    fn parts(p: &[&str], s: &[&str]) -> bool {
        match p.first() {
            None => s.is_empty(),
            Some(&"**") => (0..=s.len()).any(|k| parts(&p[1..], &s[k..])),
            Some(x) => !s.is_empty() && seg(x.as_bytes(), s[0].as_bytes()) && parts(&p[1..], &s[1..]),
        }
    }
    if let Some(dir) = pat.strip_suffix("/**")
        && path.starts_with(&format!("{dir}/"))
    {
        return true;
    }
    let p: Vec<&str> = pat.split('/').collect();
    let s: Vec<&str> = path.split('/').collect();
    parts(&p, &s)
}

fn selected(rel: &str, select: &[String]) -> bool {
    let inc: Vec<&str> = select
        .iter()
        .filter(|x| !x.starts_with('!'))
        .map(|x| x.as_str())
        .collect();
    let inc = if inc.is_empty() { vec!["**"] } else { inc };
    inc.iter().any(|g| glob(g, rel)) && !select.iter().filter_map(|x| x.strip_prefix('!')).any(|g| glob(g, rel))
}

impl PackSet {
    /// WireSkein's own packs, selected.
    pub fn builtin(select: &[String]) -> PackSet {
        let entries = BUILTIN
            .iter()
            .filter(|(rel, _)| selected(rel, select))
            .filter_map(|&(rel, text)| {
                Some(Entry {
                    rel: rel.into(),
                    header: header_of(text)?,
                    source: Source::Text(text),
                })
            })
            .collect();
        PackSet::in_order(entries)
    }

    /// One root's packs in the order Python's `PackSet` tries them: by their paths, folder by folder (Python's
    /// `sorted` of `Path`s: "i2c/a/x.toml" before "i2c/a-b/x.toml").
    fn in_order(mut entries: Vec<Entry>) -> PackSet {
        entries.sort_by(|a, b| a.rel.split('/').cmp(b.rel.split('/')));
        PackSet {
            entries,
            full: Default::default(),
        }
    }

    /// The packs under a directory (<bus>/.../<pack>.toml), selected: their headers read now, their tables later.
    pub fn from_dir(root: &Path, select: &[String]) -> PackSet {
        fn walk(d: &Path, out: &mut Vec<PathBuf>) {
            let Ok(rd) = std::fs::read_dir(d) else { return };
            let mut es: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
            es.sort();
            for p in es {
                if p.is_dir() {
                    walk(&p, out);
                } else if p.extension().is_some_and(|x| x == "toml") {
                    out.push(p);
                }
            }
        }
        let mut files = vec![];
        walk(root, &mut files);
        let entries = files
            .into_iter()
            .filter_map(|p| {
                let rel = p.strip_prefix(root).ok()?.to_string_lossy().replace('\\', "/");
                if !selected(&rel, select) {
                    return None;
                }
                let header = header_of(&std::fs::read_to_string(&p).ok()?)?;
                // the bus must be the top folder's
                (rel.split('/').next() == Some(header.bus.as_str())).then_some(Entry {
                    rel,
                    header,
                    source: Source::File(p),
                })
            })
            .collect();
        PackSet::in_order(entries)
    }

    /// The packs a caller picks (Python's `_upper._device_packs`): WireSkein's own and those under each directory
    /// (a definitions directory's `devices/`), all selected by the same patterns; no patterns (or none given) is
    /// "**", every pack. They are tried as Python's `PackSets` tries them: WireSkein's first, then each directory's
    /// in the order given, each root's by its paths.
    pub fn chosen<P: AsRef<Path>>(select: &[String], dirs: &[P]) -> PackSet {
        let all = ["**".to_string()];
        let select = if select.is_empty() { &all[..] } else { select };
        let mut set = PackSet::builtin(select);
        for d in dirs {
            set.entries.extend(PackSet::from_dir(d.as_ref(), select).entries);
        }
        set
    }

    /// Packs given as texts by their paths relative to a root (`<bus>/.../<pack>.toml`), selected, in the order
    /// [`PackSet::from_dir`] tries a directory's: a definitions directory read somewhere without a disk (the web app).
    /// A text that is no pack, or whose bus is not its top folder's, is left out.
    pub fn from_texts(files: &[(String, String)], select: &[String]) -> PackSet {
        let entries = files
            .iter()
            .filter(|(rel, _)| rel.ends_with(".toml") && selected(rel, select))
            .filter_map(|(rel, text)| {
                let header = header_of(text)?;
                (rel.split('/').next() == Some(header.bus.as_str())).then(|| Entry {
                    rel: rel.clone(),
                    header,
                    source: Source::Owned(text.clone()),
                })
            })
            .collect();
        PackSet::in_order(entries)
    }

    /// The packs a hints object names (`analyze`'s): `devices` the patterns (Python's `hints["devices"]`),
    /// `device_dirs` the directories of packs beside WireSkein's (each definitions directory's `devices/`),
    /// `device_packs` packs given as texts after those (`[{"rel": "i2c/acme/x.toml", "text": ...}]`, each list
    /// of them a root of its own: `[[...], [...]]` or one list). None given: every built-in pack, as before.
    pub fn from_hints(hints: &Value) -> PackSet {
        let strs = |x: &Value| -> Vec<String> {
            x.as_array()
                .map(|a| a.iter().filter_map(|s| s.as_str().map(String::from)).collect())
                .unwrap_or_default()
        };
        let select = strs(&hints["devices"]);
        let mut set = PackSet::chosen(&select, &strs(&hints["device_dirs"]));
        let all = ["**".to_string()];
        let select = if select.is_empty() { &all[..] } else { &select[..] };
        for root in device_pack_roots(&hints["device_packs"]) {
            set.entries.extend(PackSet::from_texts(&root, select).entries);
        }
        set
    }

    /// The packs' paths (relative to their roots), in the order they are tried.
    pub fn names(&self) -> Vec<&str> {
        self.entries.iter().map(|e| e.rel.as_str()).collect()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn pack(&self, k: usize) -> Option<toml::Table> {
        let e = &self.entries[k];
        if let Some(t) = self.full.borrow().get(&k) {
            return Some(t.clone());
        }
        let text = match &e.source {
            Source::Text(t) => t.to_string(),
            Source::File(p) => std::fs::read_to_string(p).ok()?,
            Source::Owned(t) => t.clone(),
        };
        let mut t: toml::Table = toml::from_str(&text).ok()?;
        t.insert("_file".into(), toml::Value::String(e.rel.clone()));
        self.full.borrow_mut().insert(k, t.clone());
        Some(t)
    }

    /// The I2C packs of any of these addresses, in the order the packs are tried.
    fn i2c(&self, addresses: &BTreeSet<i64>) -> Vec<toml::Table> {
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.header.bus == "i2c" && e.header.addresses.iter().any(|a| addresses.contains(a)))
            .filter_map(|(k, _)| self.pack(k))
            .collect()
    }

    fn bus(&self, bus: &str) -> Vec<toml::Table> {
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.header.bus == bus)
            .filter_map(|(k, _)| self.pack(k))
            .collect()
    }
}

/// `device_packs` of a hints object as its roots, each its packs' (path, text).
fn device_pack_roots(v: &Value) -> Vec<Vec<(String, String)>> {
    let one = |a: &Value| -> Option<(String, String)> {
        Some((a["rel"].as_str()?.to_string(), a["text"].as_str()?.to_string()))
    };
    let Some(list) = v.as_array() else { return vec![] };
    if list.iter().all(|x| x.is_array()) {
        list.iter()
            .map(|r| r.as_array().into_iter().flatten().filter_map(one).collect())
            .collect()
    } else {
        vec![list.iter().filter_map(one).collect()]
    }
}

/// The bus a device pack's text says it is for (its [device] header), or None when it is not a pack.
pub fn pack_bus(text: &str) -> Option<String> {
    header_of(text).map(|h| h.bus)
}

/// A device pack's match.
#[derive(Debug, Clone)]
pub struct Match {
    pub device: String,
    pub level: &'static str,
    pub evidence: Map<String, Value>,
    pub messages: Vec<Value>,
}

fn crc8(data: &[u8], poly: u8, init: u8) -> u8 {
    let mut c = init;
    for &b in data {
        c ^= b;
        for _ in 0..8 {
            c = if c & 0x80 != 0 { (c << 1) ^ poly } else { c << 1 };
        }
    }
    c
}

/// An I2C transaction as the packs read it.
pub struct Tx {
    pub s: Value,
    pub e: Value,
    pub addr: i64,
    pub read: Option<bool>,
    pub ack: bool,
    pub bytes: Vec<u8>,
}

fn device(p: &toml::Table) -> &toml::Table {
    p.get("device").and_then(|v| v.as_table()).expect("a pack's [device]")
}

fn list<'a>(p: &'a toml::Table, k: &str) -> Vec<&'a toml::Table> {
    p.get(k)
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_table()).collect())
        .unwrap_or_default()
}

fn get_i(t: &toml::Table, k: &str, d: i64) -> i64 {
    t.get(k).and_then(int).unwrap_or(d)
}

fn be(b: &[u8]) -> i64 {
    b.iter().fold(0i64, |a, &x| (a << 8) | x as i64)
}

fn addresses(d: &toml::Table) -> Vec<i64> {
    d.get("addresses")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(int).collect())
        .unwrap_or_default()
}

fn name(d: &toml::Table) -> String {
    d.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string()
}

fn get_f(t: &toml::Table, k: &str, d: f64) -> f64 {
    let v = t.get(k);
    v.and_then(|v| v.as_float().or(int(v).map(|i| i as f64))).unwrap_or(d)
}

/// A number written at so many bytes ([[value]]'s `type`).
fn raw(kind: &str, b: &[u8]) -> Option<i64> {
    let two = || Some([*b.first()?, *b.get(1)?]);
    Some(match kind {
        "u8" => *b.first()? as i64,
        "s8" => *b.first()? as i8 as i64,
        "u16" => u16::from_be_bytes(two()?) as i64,
        "s16" => i16::from_be_bytes(two()?) as i64,
        "u16le" => u16::from_le_bytes(two()?) as i64,
        "s16le" => i16::from_le_bytes(two()?) as i64,
        // (twenty bits, at the top or at the bottom of three bytes)
        "u20" => be(b.get(..3)?) >> 4,
        "u20low" => be(b.get(..3)?) & 0xF_FFFF,
        "u24le" => be(&[*b.get(2)?, b[1], b[0]]),
        // (the lowest thirteen bits, signed)
        "s13" => ((u16::from_be_bytes(two()?) << 3) as i16 >> 3) as i64,
        _ => return None,
    })
}

/// What an answer's bytes are worth ([[value]]: raw * scale / per + offset, in its unit), and in words; of: the command
/// answered, or the register read from, `step` bytes each (a read goes on into the next ones).
fn values(p: &toml::Table, of: i64, b: &[u8], step: Option<i64>) -> (Vec<Value>, String) {
    let (mut out, mut said) = (vec![], vec![]);
    for v in list(p, "value") {
        let text = |k: &str, d: &'static str| v.get(k).and_then(|x| x.as_str()).unwrap_or(d).to_string();
        let ats = v
            .get("of")
            .and_then(|x| x.as_array())
            .into_iter()
            .flatten()
            .filter_map(int);
        let at = ats.filter_map(|x| match step {
            Some(step) => Some((x - of) * step),
            None => (x == of).then_some(0),
        });
        let kind = text("type", "u16");
        let read = |at: i64| raw(&kind, b.get(usize::try_from(at + get_i(v, "at", 0)).ok()?..)?);
        let Some(n) = at.filter_map(read).next() else { continue };
        let got = n as f64 * get_f(v, "scale", 1.0) / get_f(v, "per", 1.0) + get_f(v, "offset", 0.0);
        let shown = format!("{got:.0$}", get_i(v, "digits", 0).clamp(0, 9) as usize);
        let (name, unit) = (text("name", ""), text("unit", ""));
        said.push(format!("{name} {shown} {unit}").trim_end().to_string());
        out.push(json!({"name": name, "value": shown.parse::<f64>().unwrap_or(got), "unit": unit}));
    }
    (out, said.join(", "))
}

/// A clock's register, binary coded decimal ([clock]'s `order`): the bits that count, the least and the most.
fn clock_range(k: &str) -> Option<(u8, u8, u8)> {
    Some(match k {
        "second" | "minute" => (0x7F, 0, 59),
        "hour" => (0x3F, 0, 23),
        "weekday" => (0x07, 0, 7),
        "day" => (0x3F, 1, 31),
        "month" => (0x1F, 1, 12),
        "year" => (0xFF, 0, 99),
        _ => return None,
    })
}

/// The time a clock's registers tell; None where one of them tells none.
fn time(b: &[u8], order: &[&str]) -> Option<String> {
    let mut got = BTreeMap::new();
    for (&x, &k) in b.iter().zip(order) {
        let (bits, least, most) = clock_range(k)?;
        let half = k == "hour" && x & 0x40 != 0; // (of twelve hours: bit 5 is the afternoon's)
        let v = x & if half { 0x1F } else { bits };
        let n = (v >> 4) * 10 + (v & 15);
        if v & 15 > 9 || !(least..=most).contains(&n) || half && !(1..=12).contains(&n) {
            return None;
        }
        let afternoon = if x & 0x20 != 0 { 12 } else { 0 };
        got.insert(k, if half { n % 12 + afternoon } else { n });
    }
    let at = |k: &str| got.get(k).copied();
    Some(format!(
        "20{:02}-{:02}-{:02} {:02}:{:02}:{:02}",
        at("year")?,
        at("month")?,
        at("day")?,
        at("hour")?,
        at("minute")?,
        at("second")?
    ))
}

/// Bytes as they are written in a sentence.
pub(crate) fn spaced(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect::<Vec<_>>().join(" ")
}

fn i2c_command_table(p: &toml::Table, addr: i64, txs: &[Tx]) -> Option<Match> {
    let d = device(p);
    let cb = get_i(d, "command_bytes", 2) as usize;
    let table: BTreeMap<i64, &toml::Table> = list(p, "command")
        .into_iter()
        .map(|c| (get_i(c, "code", -1), c))
        .collect();
    let crc = d.get("crc").and_then(|v| v.as_table());
    let (mut known, mut unknown, mut passed, mut failed, mut again) = (0, 0, 0, 0, 0);
    let mut msgs = vec![];
    let mut pending: Option<&toml::Table> = None;
    for t in txs.iter().filter(|t| t.addr == addr) {
        let b = &t.bytes;
        if t.read == Some(false) && b.len() >= cb {
            let code = be(&b[..cb]);
            // (where words go with a check, a command's own do too: other bytes after it are another chip's)
            let args = b.len() - cb;
            let whole = |c: &toml::Table| match c.get("args").and_then(int) {
                Some(n) => args as i64 == n,
                None => crc.is_none_or(|c| args.is_multiple_of(get_i(c, "word", 2) as usize + 1)),
            };
            match table.get(&code).filter(|c| whole(c)) {
                None => {
                    unknown += 1;
                    let name = format!("0x{code:0w$x}", w = 2 * cb);
                    let text = format!("unknown command {name}");
                    msgs.push(json!({"s": t.s, "e": t.e, "command": name, "known": false, "text": text}));
                    pending = None;
                }
                Some(c) => {
                    known += 1;
                    let mut text = name(c);
                    if b.len() > cb {
                        text += &format!(": {}", spaced(&b[cb..]));
                    }
                    msgs.push(json!({"s": t.s, "e": t.e, "command": name(c), "text": text}));
                    pending = (get_i(c, "response", 0) > 0).then_some(*c);
                }
            }
        } else if t.read == Some(true)
            && !b.is_empty()
            && let Some(c) = pending
        {
            let want = get_i(c, "response", 0) as usize;
            let mut crc_ok = Value::Null;
            // (one may stop before the end: what came is checked and read)
            let mut checked = false;
            if let Some(cr) = crc.filter(|_| b.len() <= want) {
                let w = get_i(cr, "word", 2).max(1) as usize;
                let (poly, init) = (get_i(cr, "poly", 0x31) as u8, get_i(cr, "init", 0xFF) as u8);
                let words = b.chunks_exact(w + 1);
                let (n, good) = (words.len(), words.filter(|x| crc8(&x[..w], poly, init) == x[w]).count());
                if n > 0 {
                    checked = true;
                    passed += good;
                    failed += n - good;
                    crc_ok = json!(good == n);
                }
            }
            let bad = crc_ok == json!(false);
            let (vals, said) = if bad {
                Default::default()
            } else {
                values(p, get_i(c, "code", -1), b, None)
            };
            // (it measures on: each read, one more answer; else it was asked whether it is ready)
            if c.get("again").and_then(|v| v.as_bool()) == Some(true) {
                again += usize::from(b.len() == want);
            } else if !vals.is_empty() || checked || b.len() >= want {
                pending = None;
            }
            let said = if vals.is_empty() { spaced(b) } else { said };
            let text = format!("{}: {said}{}", name(c), if bad { ", wrong CRC" } else { "" });
            let mut m = json!({"s": t.s, "e": t.e, "response_to": name(c), "bytes": crate::pulse::hex(b),
                               "crc_ok": crc_ok, "text": text});
            if !vals.is_empty() {
                m["values"] = vals.into();
            }
            msgs.push(m);
        }
    }
    if known + unknown == 0 {
        return None;
    }
    let level = if passed >= 2 && failed == 0 {
        "identified"
    } else if passed == 0 && failed >= 3 {
        // (answers whose checks fail, every one: another chip's, its command the same)
        "address_only"
    } else if (known + again >= 3 || passed > 0 && failed == 0) && known as f64 / (known + unknown) as f64 >= 0.8 {
        "consistent"
    } else {
        "address_only"
    };
    let ev = json!({"known_commands": known, "unknown_commands": unknown, "crc_passed": passed, "crc_failed": failed});
    Some(Match {
        device: name(d),
        level,
        evidence: ev.as_object().unwrap().clone(),
        messages: msgs,
    })
}

fn i2c_register_map(p: &toml::Table, addr: i64, txs: &[Tx]) -> Option<Match> {
    let d = device(p);
    let pb = get_i(d, "pointer_bytes", 1) as usize;
    let ident: BTreeSet<(i64, i64)> = list(p, "identify")
        .iter()
        .map(|i| (get_i(i, "register", -1), get_i(i, "value", -1)))
        .collect();
    let regs: BTreeMap<i64, String> = list(p, "register")
        .iter()
        .map(|r| {
            (
                get_i(r, "address", -1),
                r.get("name").and_then(|v| v.as_str()).unwrap_or("").into(),
            )
        })
        .collect();
    let step = get_i(d, "register_bytes", 1);
    let clock = p.get("clock").and_then(|v| v.as_table());
    let order: Vec<&str> = (clock.and_then(|c| c.get("order")?.as_array()).into_iter().flatten())
        .filter_map(|x| x.as_str())
        .collect();
    let (mut times, mut strange) = (0, 0);
    // the time, where this access ends with it (a longer one is no clock's: a memory's page)
    let mut told = |m: &mut Value, reg: i64, b: &[u8], what: &str| {
        let at = clock.and_then(|c| usize::try_from(get_i(c, "first", 0) - reg).ok());
        let Some(at) = at.filter(|at| b.len() == at + order.len()) else {
            return;
        };
        match time(&b[at..], &order) {
            Some(got) => {
                times += 1;
                m["text"] = format!("{what}: {got}").into();
                m["time"] = got.into();
            }
            None => strange += 1,
        }
    };
    let reg_name = |r: i64| regs.get(&r).cloned().unwrap_or_else(|| format!("0x{r:02x}"));
    let (mut hits, mut misses, mut accesses) = (0, 0, 0);
    let mut msgs = vec![];
    let mut ptr: Option<i64> = None;
    for t in txs.iter().filter(|t| t.addr == addr) {
        let b = &t.bytes;
        if t.read == Some(false) && b.len() == pb {
            ptr = Some(be(b));
        } else if t.read == Some(false) && b.len() > pb {
            let reg = be(&b[..pb]);
            accesses += 1;
            let (name, b) = (reg_name(reg), &b[pb..]);
            let text = format!("write {name}: {}", spaced(b));
            let mut m = json!({"s": t.s, "e": t.e, "write": name, "value": crate::pulse::hex(b), "text": text});
            told(&mut m, reg, b, "set the time");
            msgs.push(m);
        } else if t.read == Some(true)
            && !b.is_empty()
            && let Some(pt) = ptr
        {
            accesses += 1;
            for &(reg, val) in &ident {
                // (its whole register: a maker's many parts begin alike)
                if reg == pt
                    && let Some(b) = b.get(..step as usize)
                {
                    if be(b) == val {
                        hits += 1;
                    } else {
                        misses += 1;
                    }
                }
            }
            let (name, (vals, said)) = (reg_name(pt), values(p, pt, b, Some(step)));
            let mut text = format!("read {name}: {}", spaced(b));
            if !vals.is_empty() {
                text += &format!(" ({said})");
            }
            let mut m = json!({"s": t.s, "e": t.e, "read": name, "value": crate::pulse::hex(b), "text": text});
            if !vals.is_empty() {
                m["values"] = vals.into();
            }
            told(&mut m, pt, b, "read the time");
            msgs.push(m);
            ptr = None;
        }
    }
    if accesses == 0 {
        return None;
    }
    let level = if hits >= 1 && misses == 0 {
        "identified"
    } else if times > 0 && strange == 0 {
        "consistent"
    } else {
        "address_only"
    };
    let mut ev = json!({"identity_hits": hits, "identity_misses": misses, "accesses": accesses});
    if clock.is_some() {
        ev["times"] = times.into();
        ev["not_times"] = strange.into();
    }
    Some(Match {
        device: name(d),
        level,
        evidence: ev.as_object().unwrap().clone(),
        messages: msgs,
    })
}

/// Identified packs whose evidence is the same (SHT30 / SHT31) are one claim, "one of these".
fn merge_indistinguishable(ms: Vec<Match>) -> Vec<Match> {
    let (ident, mut keep): (Vec<Match>, Vec<Match>) = ms.into_iter().partition(|m| m.level == "identified");
    let mut groups: Vec<(String, Vec<Match>)> = vec![];
    for m in ident {
        let key: Vec<(String, String)> = m
            .evidence
            .iter()
            .filter(|(k, _)| *k != "pack")
            .map(|(k, v)| (k.clone(), v.to_string()))
            .collect();
        let key = format!("{key:?}");
        match groups.iter_mut().find(|g| g.0 == key) {
            Some(g) => g.1.push(m),
            None => groups.push((key, vec![m])),
        }
    }
    for (_, g) in groups {
        if g.len() == 1 {
            keep.extend(g);
        } else {
            let mut names: Vec<String> = g.iter().map(|m| m.device.clone()).collect();
            names.sort();
            let mut ev = g[0].evidence.clone();
            ev.insert("indistinguishable".into(), json!(names));
            ev.insert(
                "pack".into(),
                json!(g.iter().map(|m| m.evidence["pack"].clone()).collect::<Vec<_>>()),
            );
            keep.push(Match {
                device: names.join(" | "),
                level: "identified",
                evidence: ev,
                messages: g[0].messages.clone(),
            });
        }
    }
    keep
}

/// How much of what was asked at an address a part has (its registers, its commands); None: it is not this part, its
/// identity was read and is another.
fn fit(m: &Match) -> Option<f64> {
    if m.evidence.get("identity_misses").and_then(|v| v.as_i64()).unwrap_or(0) > 0 {
        return None;
    }
    let asked: Vec<&str> = (m.messages.iter())
        .filter_map(|x| ["read", "write", "command"].iter().find_map(|k| x.get(k)?.as_str()))
        .collect();
    let has = asked.iter().filter(|n| !n.starts_with("0x")).count();
    Some(has as f64 / asked.len().max(1) as f64)
}

/// The packs on an I2C bus's transactions: identified / consistent ones are claims; packs that only share an address
/// one candidate list per address.
pub fn match_i2c(txs: &[Tx], packs: &PackSet) -> Vec<Match> {
    // (a chip framed as I2C is, with no address: what it says is its own, whether the chip answers or not)
    for p in packs.i2c(&txs.iter().map(|t| t.addr).collect()) {
        if kind(&p) == TM1637
            && let Some(mut m) = crate::tm1637::read(&name(device(&p)), txs)
        {
            m.evidence.insert("pack".into(), json!(p["_file"].as_str()));
            return vec![m];
        }
    }
    let seen: BTreeSet<i64> = txs.iter().filter(|t| t.ack).map(|t| t.addr).collect();
    let mut claims = vec![];
    let mut cands: BTreeMap<i64, Vec<(f64, String)>> = BTreeMap::new();
    for p in packs.i2c(&seen) {
        let d = device(&p);
        let (kind, addrs) = (kind(&p), addresses(d));
        if [HD44780, OLED, ADS1115].contains(&kind) {
            for &a in seen.iter().filter(|a| addrs.contains(a)) {
                let m = match kind {
                    OLED => crate::oled::read(a, txs),
                    ADS1115 => crate::ads1115::read(&name(d), a, txs),
                    _ => crate::lcd::read(&name(d), a, txs),
                };
                if let Some(mut m) = m {
                    m.evidence.insert("pack".into(), json!(p["_file"].as_str()));
                    claims.push(m);
                } else if kind == ADS1115 {
                    cands.entry(a).or_default().push((0.0, name(d)));
                }
            }
            continue;
        }
        if kind == TM1637 {
            continue;
        }
        // (each address by itself: two of a part on one bus are two)
        for &a in seen.iter().filter(|a| addrs.contains(a)) {
            let m = if kind == "command_table" {
                i2c_command_table(&p, a, txs)
            } else {
                i2c_register_map(&p, a, txs)
            };
            let Some(mut m) = m else { continue };
            if m.level == "address_only" {
                if let Some(fit) = fit(&m) {
                    cands.entry(a).or_default().push((fit, m.device.clone()));
                }
                continue;
            }
            m.evidence.insert("address".into(), json!(a));
            m.evidence.insert("pack".into(), json!(p["_file"].as_str()));
            claims.push(m);
        }
    }
    let mut out = merge_indistinguishable(claims);
    let known: BTreeSet<Option<i64>> = out.iter().map(|m| m.evidence["address"].as_i64()).collect();
    // (what it is, is told: no list of what else has its address)
    for a in seen.into_iter().filter(|a| !known.contains(&Some(*a))) {
        // (what fits best first)
        let mut names = cands.remove(&a).unwrap_or_default();
        names.sort_by(|x, y| y.0.total_cmp(&x.0).then_with(|| x.1.cmp(&y.1)));
        let names: Vec<String> = names.into_iter().map(|x| x.1).collect();
        if !names.is_empty() {
            out.push(Match {
                device: "candidates".into(),
                level: "address_only",
                evidence: json!({"address": a, "chips": names}).as_object().unwrap().clone(),
                messages: vec![],
            });
        }
    }
    out
}

const SPI_TABLE_SELECTIVE: f64 = 0.25; // a command table fitting by chance at most this for "consistent"

/// The kinds of the packs that have a reader of their own (`tm1637`, `lcd`, `oled`, `ads1115`, `display`).
const TM1637: &str = "tm1637";
const HD44780: &str = "hd44780";
const OLED: &str = "oled";
const ADS1115: &str = "ads1115";
const DISPLAY: &str = "display";

fn kind(p: &toml::Table) -> &str {
    device(p).get("kind").and_then(|v| v.as_str()).unwrap_or("")
}

/// A display on an SPI bus, by what it is told (`display`), where its pack is wanted.
pub fn displays(layers: &Map<String, Value>, params: &Map<String, Value>, packs: &PackSet) -> Option<Match> {
    let wanted = packs.bus("spi").iter().any(|p| kind(p) == DISPLAY);
    crate::display::read(layers, params).filter(|_| wanted)
}

/// The packs on an SPI bus's transfers ({pin: bytes of each transfer}), each pin tried as the command line.
/// `flash`: a bus read as a serial flash's (`flash`), whose commands that a pack does not name are known all the same.
pub fn match_spi(lines: &BTreeMap<String, Vec<Vec<u8>>>, packs: &PackSet, flash: bool) -> Vec<Match> {
    let mut out = vec![];
    for p in packs.bus("spi").into_iter().filter(|p| kind(p) != DISPLAY) {
        let d = device(&p);
        let cmds = list(&p, "command");
        let makers: BTreeMap<i64, String> = p
            .get("jedec_manufacturers")
            .and_then(|v| v.as_table())
            .map(|t| {
                t.iter()
                    .filter_map(|(k, v)| {
                        Some((
                            i64::from_str_radix(k.trim_start_matches("0x").trim_start_matches("0X"), 16).ok()?,
                            v.as_str()?.to_string(),
                        ))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let lookup = |b0: u8| -> Option<&toml::Table> {
            cmds.iter()
                .copied()
                .find(|c| (b0 as i64 & get_i(c, "mask", 0xFF)) == get_i(c, "code", -1))
        };
        let cover = (0..=255u8).filter(|&b| lookup(b).is_some()).count() as f64 / 256.0;
        let pins: Vec<&String> = lines.keys().collect();
        let mut best: Option<((u8, usize), Match)> = None;
        for &cmd_pin in &pins {
            let resp: Vec<&String> = pins.iter().copied().filter(|p| *p != cmd_pin).collect();
            let (mut known, mut unknown, mut consistent) = (0usize, 0usize, 0usize);
            let mut ident: BTreeSet<String> = BTreeSet::new();
            let mut msgs = vec![];
            for (i, f) in lines[cmd_pin].iter().enumerate() {
                if f.is_empty() {
                    continue;
                }
                let Some(c) = lookup(f[0]) else {
                    unknown += usize::from(!(flash && crate::flash::command(f[0]).is_some()));
                    continue;
                };
                known += 1;
                let ab = get_i(c, "address_bytes", 0) as usize;
                let need = 1 + ab + get_i(c, "dummy_bytes", 0) as usize;
                let ok = match c.get("length").and_then(int) {
                    Some(l) => f.len() == l as usize,
                    None => f.len() >= need + c.get("response").is_some() as usize,
                };
                consistent += ok as usize;
                let mut rec = json!({"frame": i, "command": c.get("name").and_then(|v| v.as_str()), "length_ok": ok});
                if let Some(m) = c.get("mask").and_then(int) {
                    let arg = c.get("arg").and_then(|v| v.as_str()).unwrap_or("arg");
                    rec[arg] = json!(f[0] as i64 & !m & 0xFF);
                }
                if ab > 0 && f.len() >= need {
                    rec["address"] = json!(be(&f[1..1 + ab]));
                }
                for rp in &resp {
                    let r: &[u8] = lines[*rp].get(i).map(|v| v.as_slice()).unwrap_or(&[]);
                    let idf = c.get("identify").and_then(|v| v.as_str());
                    if idf == Some("jedec") && r.len() >= 4 {
                        let mid = r[1] as i64;
                        if let Some(mk) = makers.get(&mid)
                            && r[2..4] != [0, 0]
                            && r[2..4] != [0xFF, 0xFF]
                        {
                            ident.insert(format!("{mk} {}", crate::pulse::hex(&r[1..4])));
                            rec["jedec_id"] = json!(crate::pulse::hex(&r[1..4]));
                        }
                    }
                    if idf == Some("sfdp") && r.len() >= need + 4 && &r[need..need + 4] == b"SFDP" {
                        ident.insert("SFDP signature".into());
                    }
                    for idr in list(&p, "identify_read") {
                        let at = get_i(idr, "at", 1) as usize;
                        let vals: Vec<i64> = idr
                            .get("values")
                            .and_then(|v| v.as_array())
                            .map(|a| a.iter().filter_map(int).collect())
                            .unwrap_or_default();
                        if f[0] as i64 == get_i(idr, "byte", -1) && r.len() > at && vals.contains(&(r[at] as i64)) {
                            let nm = idr.get("name").and_then(|v| v.as_str()).unwrap_or("");
                            ident.insert(format!("{nm} {:#04x}", r[at]));
                            rec["identity"] = json!(nm);
                        }
                    }
                }
                msgs.push(rec);
            }
            if known + unknown == 0 {
                continue;
            }
            let ratio = known as f64 / (known + unknown) as f64;
            let level = if !ident.is_empty() && ratio >= 0.5 {
                "identified"
            } else if known >= 3
                && ratio >= 0.8
                && consistent as f64 >= 0.8 * known as f64
                && cover <= SPI_TABLE_SELECTIVE
            {
                "consistent"
            } else {
                "none"
            };
            let rank = (
                match level {
                    "identified" => 2,
                    "consistent" => 1,
                    _ => 0,
                },
                known,
            );
            let ev = json!({"known_commands": known, "unknown_commands": unknown, "length_consistent": consistent,
                            "identity": ident.into_iter().collect::<Vec<_>>(), "command_pin": cmd_pin});
            if best.as_ref().is_none_or(|b| rank > b.0) {
                best = Some((
                    rank,
                    Match {
                        device: name(d),
                        level,
                        evidence: ev.as_object().unwrap().clone(),
                        messages: msgs,
                    },
                ));
            }
        }
        if let Some((_, m)) = best
            && m.level != "none"
        {
            out.push(m);
        }
    }
    out
}

/// The matches as the analysis exports them (candidates too).
pub fn exported(ms: &[Match]) -> Vec<Value> {
    ms.iter()
        .map(|m| {
            let mut o = json!({"device": m.device, "level": m.level, "evidence": m.evidence});
            if m.level != "address_only" {
                o["messages"] = json!(m.messages);
            }
            o
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tx(addr: i64, read: bool, bytes: &[u8]) -> Tx {
        Tx {
            e: Value::Null,
            s: json!(0),
            addr,
            read: Some(read),
            ack: true,
            bytes: bytes.to_vec(),
        }
    }

    #[test]
    fn an_sht30_by_its_crc_and_a_qmp6988_by_its_id() {
        let packs = PackSet::builtin(&["**".into()]);
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../src/wireskein/decl/devices");
        assert_eq!(packs.names(), PackSet::from_dir(&dir, &["**".into()]).names());
        let (t, h) = ([0x66u8, 0x4C], [0x5Au8, 0x10]);
        let mut r = t.to_vec();
        r.push(crc8(&t, 0x31, 0xFF));
        r.extend(h);
        r.push(crc8(&h, 0x31, 0xFF));
        let txs = vec![
            tx(0x44, false, &[0x24, 0x00]),
            tx(0x44, true, &r),
            tx(0x70, false, &[0xD1]),
            tx(0x70, true, &[0x5C]),
        ];
        let ms = match_i2c(&txs, &packs);
        let names: Vec<(&str, &str)> = ms.iter().map(|m| (m.device.as_str(), m.level)).collect();
        assert!(names.contains(&("SHT30", "identified")), "{names:?}");
        let sht = ms.iter().find(|m| m.device == "SHT30").unwrap();
        let said = "temperature 24.93 \u{b0}C, humidity 35.18 %RH";
        assert!(
            sht.messages[1]["text"].as_str().unwrap().ends_with(said),
            "{}",
            sht.messages[1]
        );
        assert!(names.contains(&("QMP6988", "identified")), "{names:?}");
        assert!(glob("i2c/**", "i2c/qst/qmp6988.toml") && !glob("spi/*", "spi/flash/spi_nor.toml"));
        let i2c = packs.names().iter().filter(|x| x.starts_with("i2c/")).count();
        assert_eq!(
            PackSet::builtin(&["i2c/**".into(), "!i2c/qst/**".into()]).len(),
            i2c - 1
        );
    }
}
