//! Parts on an SPI bus, by their packs (Python's `_engine/spiparts.py`): a command table (a flash's, a radio's: the first
//! byte a command, or one under a mask with a register's number in its other bits) and a register map (a sensor's: the
//! first byte a register's number and whether it is read), several blocks of registers and memory (an Ethernet
//! controller's) and readings of one length (a thermocouple's, a converter's). Each transfer in words, where it is.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value, json};

use crate::devices::{Match, be, device, get_i, int, kind, list, name, values};

const TABLE_SELECTIVE: f64 = 0.25; // a command table fitting by chance (its share of the first byte's values) at most for "consistent"
const NAMED: f64 = 0.7; // a register map's: the share of the transfers whose register it names, at least
const SHOWN: usize = 8; // bytes written, at most
const BLOCK_REGISTERS: usize = 3; // a part of several blocks: so many of its registers, at least, where none names it
const READINGS: usize = 3; // a part of readings alone: so many, at least
/// And so many bits of them as they must be: those of different answers, and of what is sent once.
const READING_BITS: u32 = 16;

/// Each line's transfers, their bytes.
pub type Lines = BTreeMap<String, Vec<Vec<u8>>>;
type Named<'a> = BTreeMap<i64, &'a toml::Table>;
/// A part's reading of one line, and how good it is.
type Got = ((u8, usize), Match);

fn hex(b: &[u8]) -> String {
    let shown: Vec<String> = b.iter().take(SHOWN).map(|x| format!("{x:02x}")).collect();
    let more = if b.len() > SHOWN {
        format!(" ... ({} bytes)", b.len())
    } else {
        String::new()
    };
    shown.join(" ") + &more
}

fn all_hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn text<'a>(t: &'a toml::Table, k: &str) -> Option<&'a str> {
    t.get(k)?.as_str()
}

fn own(t: &toml::Table) -> bool {
    t.get("own").and_then(|v| v.as_bool()).unwrap_or(false)
}

fn names<'a>(p: &'a toml::Table, of: &str) -> Named<'a> {
    list(p, of).into_iter().map(|r| (get_i(r, "address", -1), r)).collect()
}

/// The command a first byte is: an exact code, or a code under its mask (the rest of the byte its argument).
fn lookup<'a>(cmds: &[&'a toml::Table], b0: u8) -> Option<&'a toml::Table> {
    let is = |c: &&&toml::Table| b0 as i64 & get_i(c, "mask", 0xFF) == get_i(c, "code", -1);
    cmds.iter().find(is).copied()
}

fn arg(c: &toml::Table, b0: u8) -> i64 {
    b0 as i64 & !get_i(c, "mask", 0xFF) & 0xFF
}

/// A flash's size as its ID tells it: a power of two.
fn size(code: u8) -> String {
    let kb = 1u32 << (code - 10);
    if kb >= 1024 {
        format!("{} MB", kb >> 10)
    } else {
        format!("{kb} KB")
    }
}

/// A status byte's bits that are set, in words.
fn state(v: u8, bits: &toml::Table) -> String {
    let bit = |k: &str| i64::from_str_radix(k.trim_start_matches("0x"), 16).unwrap_or(0);
    let mut of: Vec<(i64, &str)> = bits.iter().filter_map(|(k, w)| Some((bit(k), w.as_str()?))).collect();
    of.sort();
    let on: Vec<&str> = of.iter().filter(|(b, _)| v as i64 & b != 0).map(|(_, w)| *w).collect();
    if on.is_empty() {
        format!("0x{v:02x}")
    } else {
        format!("0x{v:02x} ({})", on.join(", "))
    }
}

/// A command table's command read in a transfer: its bytes sent and answered, those before what it carries.
struct Command<'a> {
    c: &'a toml::Table,
    f: &'a [u8],
    r: &'a [u8],
    need: usize,
}

impl Command<'_> {
    /// What it says: what was asked, of which register (`reg`) or address (`at`, by its name `place`), the bytes sent or
    /// answered.
    fn says(&self, reg: Option<&str>, at: Option<i64>, place: Option<&str>, maker: Option<&str>) -> String {
        let c = self.c;
        let mut t = match text(c, "says") {
            Some(s) => s.to_string(),
            None => name(c).replace('_', " ").to_lowercase(),
        };
        if let Some(reg) = reg {
            t = format!("{t} {reg}").trim().to_string();
        }
        if let Some(at) = at {
            let digits = 2 * get_i(c, "address_bytes", 0) as usize;
            t += &match place {
                Some(p) => format!(" {p}"),
                None => format!(" 0x{at:0digits$x}"),
            };
        } else if c.contains_key("mask") && reg.is_none() {
            t += &format!(" {}", arg(c, self.f[0]));
        }
        let answers = c.contains_key("response") || c.get("answers").and_then(|v| v.as_bool()) == Some(true);
        let b = if answers { self.r } else { self.f };
        let b = b.get(self.need..).unwrap_or(&[]);
        if let Some(maker) = maker {
            let of = match b[2] {
                n @ 0x10..=0x19 => format!(", {}", size(n)),
                _ => String::new(),
            };
            return format!("{t}: {maker}{of} ({})", hex(&b[..3]));
        }
        match (c.get("bits").and_then(|v| v.as_table()), b.last()) {
            (_, None) => t,
            (Some(bits), Some(&v)) => format!("{t}: {}", state(v, bits)),
            _ => format!("{t}: {}", hex(b)),
        }
    }
}

/// flash: the bus was read as a serial flash's (`flash`), whose commands that a pack does not name are known all the same.
fn table(
    p: &toml::Table,
    sent: &str,
    f_of: &[Vec<u8>],
    r_of: &[Vec<u8>],
    spans: &[(i64, i64)],
    flash: bool,
) -> Option<Got> {
    let cmds = list(p, "command");
    let named: BTreeMap<&str, Named> = cmds
        .iter()
        .flat_map(|c| ["names", "address_names"].map(|k| text(c, k)))
        .flatten()
        .map(|k| (k, names(p, k)))
        .collect();
    let makers = p.get("jedec_manufacturers").and_then(|v| v.as_table());
    let maker_of = |id: u8| {
        let hex = |k: &str| i64::from_str_radix(k.trim_start_matches("0x").trim_start_matches("0X"), 16).ok();
        let of = makers?.iter().find(|(k, _)| hex(k) == Some(id as i64))?;
        of.1.as_str()
    };
    let reg_of = |c: &toml::Table, b0: u8| named.get(text(c, "names")?)?.get(&arg(c, b0)).copied();
    // (a command or a register that is this part's alone is wanted too)
    let owned = cmds.iter().any(|c| own(c)) || named.values().flat_map(|m| m.values()).any(|r| own(r));
    let (mut known, mut unknown, mut consistent, mut owns, mut other) = (0usize, 0usize, 0usize, 0usize, 0usize);
    let mut ident: BTreeSet<String> = BTreeSet::new();
    // what was asked, each counted once: a command, a memory's by the place it is of as well. One transfer sent again and
    // again fits a table by chance as often as its first byte is in it
    let mut asked: BTreeSet<(u8, i64)> = BTreeSet::new();
    let mut msgs = vec![];
    for (i, f) in f_of.iter().enumerate().filter(|(_, f)| !f.is_empty()) {
        let (s, e) = spans[i];
        let c = lookup(&cmds, f[0]);
        let reg = c.and_then(|c| reg_of(c, f[0]));
        let Some(c) = c.filter(|c| reg.is_some() || !c.contains_key("names")) else {
            if flash && crate::flash::command(f[0]).is_some() {
                continue;
            }
            unknown += 1;
            let code = format!("0x{:02x}", f[0]);
            msgs.push(json!({"s": s, "e": e, "frame": i, "command": code, "known": false,
                             "text": format!("unknown command {code}")}));
            continue;
        };
        known += 1;
        let ab = get_i(c, "address_bytes", 0) as usize;
        let need = 1 + ab + get_i(c, "dummy_bytes", 0) as usize;
        let ok = match (
            reg.and_then(|r| r.get("bytes")).and_then(int),
            c.get("length").and_then(int),
        ) {
            (Some(n), _) => f.len() == need + n as usize,
            (_, Some(n)) => f.len() == n as usize,
            _ => f.len() >= need + c.contains_key("response") as usize,
        };
        let ok = ok && f.len() as i64 <= get_i(c, "most", i64::MAX);
        consistent += ok as usize;
        owns += (ok && (own(c) || reg.is_some_and(own))) as usize;
        let mut rec = json!({"s": s, "e": e, "frame": i, "command": name(c), "length_ok": ok});
        if c.contains_key("mask") {
            rec[text(c, "arg").unwrap_or("arg")] = json!(arg(c, f[0]));
        }
        let at = (ab > 0 && f.len() >= need).then(|| be(&f[1..1 + ab]));
        if let Some(at) = at {
            rec["address"] = json!(at);
        }
        if ok {
            asked.insert((f[0], at.filter(|_| ab > 1).unwrap_or(-1)));
        }
        let r: &[u8] = r_of.get(i).map(Vec::as_slice).unwrap_or(&[]);
        let mut maker = None;
        match text(c, "identify") {
            Some("jedec") if r.len() >= 4 && r[2..4] != [0, 0] && r[2..4] != [0xFF, 0xFF] => {
                maker = maker_of(r[1]);
                if let Some(m) = maker {
                    ident.insert(format!("{m} {}", all_hex(&r[1..4])));
                    rec["jedec_id"] = json!(all_hex(&r[1..4]));
                }
            }
            Some("sfdp") if r.get(need..need + 4) == Some(b"SFDP") => {
                ident.insert("SFDP signature".into());
            }
            _ => {}
        }
        // a register whose value names the chip, read: [[identify_read]] first byte, the answer's byte after it (`at`, 1
        // by default) among `values`; another one there is another chip's
        for idr in list(p, "identify_read") {
            let Some(&v) = r
                .get(get_i(idr, "at", 1) as usize)
                .filter(|_| f[0] as i64 == get_i(idr, "byte", -1))
            else {
                continue;
            };
            let vals = idr.get("values").and_then(|v| v.as_array());
            if vals.into_iter().flatten().filter_map(int).any(|x| x == v as i64) {
                ident.insert(format!("{} {v:#04x}", name(idr)));
                rec["identity"] = json!(name(idr));
            } else {
                other += 1;
            }
        }
        let place = at.and_then(|a| text(named.get(text(c, "address_names")?)?.get(&a)?, "name"));
        let reg = reg.and_then(|r| text(r, "name"));
        rec["text"] = json!(Command { c, f, r, need }.says(reg, at, place, maker));
        msgs.push(rec);
    }
    if known == 0 {
        return None;
    }
    let ratio = known as f64 / (known + unknown) as f64;
    // (how much of the first byte's 256 values the table takes: a table of registers in its low bits takes most, and any
    // SPI traffic fits it)
    let cover = || {
        let takes = |b: &u8| lookup(&cmds, *b).is_some_and(|c| !c.contains_key("names") || reg_of(c, *b).is_some());
        (0..=255u8).filter(takes).count() as f64 / 256.0
    };
    let level = if !ident.is_empty() && ratio >= 0.5 && other == 0 {
        "identified"
    } else if known >= 3
        && ratio >= 0.8
        && consistent as f64 >= 0.8 * known as f64
        && (owns > 0 || !owned)
        && asked.len() > 1
        && cover() <= TABLE_SELECTIVE
    {
        "consistent"
    } else {
        return None;
    };
    let found = Match {
        device: name(device(p)),
        level,
        evidence: crate::pulse::obj(vec![
            ("known_commands", json!(known)),
            ("unknown_commands", json!(unknown)),
            ("length_consistent", json!(consistent)),
            ("identity", json!(ident)),
            ("command_pin", json!(sent)),
        ]),
        messages: msgs,
    };
    Some(((if level == "identified" { 2 } else { 1 }, known), found))
}

/// A register map: a transfer's first byte is a register's number (`shift`ed, with `high` set in it), a bit of it whether
/// it is read (`read_bit`; `write_bit` where it is set in a writing) and perhaps one that more bytes come (`burst_bit`);
/// then its bytes, those read after `skip` more. `high` goes while `page_bit` is set in `page_register`, which is in both
/// halves.
fn register_map(p: &toml::Table, sent: &str, f_of: &[Vec<u8>], r_of: &[Vec<u8>], spans: &[(i64, i64)]) -> Option<Got> {
    let d = device(p);
    let write_bit = get_i(d, "write_bit", 0);
    let way = if write_bit != 0 {
        write_bit
    } else {
        get_i(d, "read_bit", 0x80)
    };
    let rest = 0xFF & !(way | get_i(d, "burst_bit", 0));
    let (shift, high, skip) = (get_i(d, "shift", 0), get_i(d, "high", 0), get_i(d, "skip", 0) as usize);
    let (regs, step) = (names(p, "register"), get_i(d, "register_bytes", 1));
    let ident: BTreeSet<(i64, i64)> = list(p, "identify")
        .into_iter()
        .map(|i| (get_i(i, "register", -1), get_i(i, "value", -1)))
        .collect();
    let (mut hits, mut misses, mut accesses, mut named) = (0usize, 0usize, 0usize, 0usize);
    let (page_register, page_bit) = (get_i(d, "page_register", -1), get_i(d, "page_bit", 0));
    let mut half = high;
    // (what was read before the first that is its own: a part may still wake up, a Bosch sensor's first read, and says
    // nothing or one thing by then; two are another part's)
    let mut early: BTreeSet<Vec<u8>> = BTreeSet::new();
    let mut msgs = vec![];
    for (i, f) in f_of.iter().enumerate().filter(|(_, f)| !f.is_empty()) {
        accesses += 1;
        let read = (f[0] as i64 & way != 0) != (write_bit != 0);
        let at = (f[0] as i64 & rest) >> shift;
        let reg = if at == page_register { at } else { at | half };
        if let (true, false, Some(&v)) = (at == page_register, read, f.get(1)) {
            half = if v as i64 & page_bit != 0 { 0 } else { high };
        }
        let r: &[u8] = r_of.get(i).map(Vec::as_slice).unwrap_or(&[]);
        let b = if read {
            r.get(1 + skip..).unwrap_or(&[])
        } else {
            &f[1..]
        };
        let known = regs.get(&reg).and_then(|r| text(r, "name"));
        named += (known.is_some() && f.len() > 1 + if read { skip } else { 0 }) as usize;
        if read && ident.iter().any(|x| x.0 == reg) && b.len() >= step as usize {
            if ident.contains(&(reg, be(&b[..step as usize]))) {
                hits += 1;
            } else if hits > 0 {
                misses += 1;
            } else if !b[..step as usize].iter().all(|x| [0, 0xFF].contains(x)) {
                early.insert(b[..step as usize].to_vec());
            }
        }
        let what = if read { "read" } else { "write" };
        let name = known.map_or_else(|| format!("0x{reg:02x}"), String::from);
        let (vals, said) = if read {
            values(p, reg, b, Some(step), false)
        } else {
            Default::default()
        };
        let mut t = format!("{what} {name}");
        if !b.is_empty() {
            t += &format!(": {}", hex(b));
        }
        if !said.is_empty() {
            t += &format!(" ({said})");
        }
        let mut m: Map<String, Value> = crate::pulse::obj(vec![("s", json!(spans[i].0)), ("e", json!(spans[i].1))]);
        m.insert("frame".into(), json!(i));
        m.insert(what.into(), json!(name));
        m.insert("value".into(), json!(all_hex(b)));
        if !vals.is_empty() {
            m.insert("values".into(), json!(vals));
        }
        m.insert("text".into(), json!(t));
        msgs.push(Value::Object(m));
    }
    if hits == 0 || misses > 0 || early.len() > 1 || (named as f64) < NAMED * accesses as f64 {
        return None;
    }
    let found = Match {
        device: name(d),
        level: "identified",
        evidence: crate::pulse::obj(vec![
            ("identity_hits", json!(hits)),
            ("identity_misses", json!(misses)),
            ("accesses", json!(accesses)),
            ("command_pin", json!(sent)),
        ]),
        messages: msgs,
    };
    Some(((2, named), found))
}

/// The bits [highest, lowest] of a number (`bits`: the key that tells them).
fn field(v: u64, t: &toml::Table, bits: &str, signed: bool) -> i64 {
    let bits: Vec<i64> = t
        .get(bits)
        .and_then(|b| b.as_array())
        .into_iter()
        .flatten()
        .filter_map(int)
        .collect();
    let &[hi, lo] = bits.as_slice() else { return 0 };
    if lo < 0 || hi < lo || hi > 62 {
        return 0;
    }
    let x = (v >> lo & ((1u64 << (hi - lo + 1)) - 1)) as i64;
    x - if signed && x >> (hi - lo) != 0 {
        1 << (hi - lo + 1)
    } else {
        0
    }
}

/// The number that bytes are, the first the highest.
fn number(b: &[u8]) -> u64 {
    b.iter().fold(0, |v, &x| v << 8 | x as u64)
}

/// A register's bytes as it is written: an address, a number, a value by its name.
fn shown(b: &[u8], reg: &toml::Table) -> String {
    let each = |sep: &str, f: fn(&u8) -> String| b.iter().map(f).collect::<Vec<_>>().join(sep);
    match text(reg, "show") {
        Some("ip") => each(".", |x| x.to_string()),
        Some("mac") => each(":", |x| format!("{x:02x}")),
        Some("number") => number(b).to_string(),
        _ => {
            let is = |k: &str| u64::from_str_radix(k.trim_start_matches("0x"), 16).ok() == Some(number(b));
            let names = reg.get("names").and_then(|n| n.as_table());
            let name = names.and_then(|n| n.iter().find(|(k, _)| is(k))?.1.as_str());
            hex(b) + &name.map(|n| format!(" ({n})")).unwrap_or_default()
        }
    }
}

/// A part of several blocks of registers and memory: a header of `header` bytes says the `address`, the `block` and
/// whether it is written (`write_bit`), then its bytes, those of the registers one after another.
fn blocks(p: &toml::Table, sent: &str, f_of: &[Vec<u8>], r_of: &[Vec<u8>], spans: &[(i64, i64)]) -> Option<Got> {
    let d = device(p);
    let (n, write_bit) = (
        get_i(d, "header", 0).clamp(1, 7) as usize,
        get_i(d, "write_bit", 0) & 63,
    );
    let clear = u64::from_str_radix(text(d, "clear").unwrap_or("0"), 16).unwrap_or(0);
    let of = list(p, "block");
    let numbered = |x: i64| {
        of.iter().find_map(|b| {
            let (k, every) = (x - get_i(b, "number", 0), get_i(b, "every", 1).max(1));
            (k >= 0 && k % every == 0 && k / every < get_i(b, "count", 1)).then_some((*b, k / every))
        })
    };
    let kinds: BTreeSet<&str> = of.iter().filter_map(|b| text(b, "registers")).collect();
    let regs: BTreeMap<&str, Named> = kinds.into_iter().map(|k| (k, names(p, k))).collect();
    let ident = list(p, "identify");
    let (mut messages, mut hits, mut named, mut seen) = (vec![], 0, 0, BTreeSet::new());
    for (i, f) in f_of.iter().enumerate() {
        // (every transfer is one)
        if f.len() <= n {
            return None;
        }
        let head = number(&f[..n]);
        let (b, k) = numbered(field(head, d, "block", false))?;
        if head & clear != 0 {
            return None;
        }
        let (at, write) = (field(head, d, "address", false), head >> write_bit & 1 != 0);
        let body = if write {
            &f[n..]
        } else {
            r_of.get(i).and_then(|r| r.get(n..)).unwrap_or(&[])
        };
        let what = if write { "write" } else { "read" };
        let mut m = crate::pulse::obj(vec![
            ("s", json!(spans[i].0)),
            ("e", json!(spans[i].1)),
            ("frame", json!(i)),
        ]);
        let mut place = String::new();
        if let Some(a) = text(b, "arg") {
            m.insert(a.into(), json!(k));
            place = format!("{a} {k}: ");
        }
        let colon = |t: String| if t.is_empty() { t } else { format!(": {t}") };
        let (name, words);
        if let Some(kind) = text(b, "registers") {
            let table = &regs[kind];
            name = text(table.get(&at)?, "name").unwrap_or("");
            let (mut parts, mut x) = (vec![], 0);
            // (those that follow it in the same transfer)
            while x < f.len() - n {
                let to = at + x as i64;
                let reg = table.get(&to);
                let size = reg.map_or(1, |r| get_i(r, "bytes", 1)).max(1) as usize;
                let v = &body[x.min(body.len())..(x + size).min(body.len())];
                let label = reg
                    .and_then(|r| text(r, "name"))
                    .map_or_else(|| format!("0x{to:04x}"), String::from);
                let whole = reg.filter(|_| v.len() == size && size > 0);
                parts.push(label + &colon(whole.map_or_else(|| hex(v), |r| shown(v, r))));
                for q in &ident {
                    let this = text(q, "of") == Some(kind) && get_i(q, "address", -1) == to;
                    if reg.is_some() && !write && !v.is_empty() && this {
                        if number(v) as i64 != get_i(q, "value", -1) {
                            return None;
                        }
                        hits += 1;
                    }
                }
                x += size;
            }
            words = parts.join(", ");
            named += 1;
            seen.insert((kind, at));
        } else {
            name = text(b, "says").unwrap_or("");
            words = format!("{name} at 0x{at:04x}") + &colon(hex(body));
        }
        m.insert(what.into(), json!(name));
        m.insert("value".into(), json!(all_hex(body)));
        m.insert("address".into(), json!(at));
        m.insert("text".into(), json!(format!("{place}{what} {words}")));
        messages.push(Value::Object(m));
    }
    if hits == 0 && seen.len() < BLOCK_REGISTERS {
        return None;
    }
    let evidence = crate::pulse::obj(vec![
        ("identity_hits", json!(hits)),
        ("identity_misses", json!(0)),
        ("accesses", json!(messages.len())),
        ("command_pin", json!(sent)),
    ]);
    let m = Match {
        device: self::name(d),
        level: if hits > 0 { "identified" } else { "consistent" },
        evidence,
        messages,
    };
    Some(((if hits > 0 { 2 } else { 1 }, named), m))
}

/// Readings, each of `length` bytes and nothing else: the bits of an answer that are never set (`clear`), one that is
/// set where any of others is (`together`), what is sent for one (`sent` under `sent_mask`; none given: nothing, a line
/// at rest), the values and faults its bits are.
fn readings(p: &toml::Table, f_of: Option<&[Vec<u8>]>, r_of: &[Vec<u8>], spans: &[(i64, i64)]) -> Option<Match> {
    let d = device(p);
    let of = |k: &str| u64::from_str_radix(text(d, k).unwrap_or("0"), 16).unwrap_or(0);
    let (n, clear, mask, sent) = (get_i(d, "length", 0) as usize, of("clear"), of("sent_mask"), of("sent"));
    let fits = r_of.len() >= READINGS && r_of.iter().all(|r| r.len() == n) && (1..=8).contains(&n);
    if !fits || mask != 0 && f_of.is_none() {
        return None;
    }
    let got: Vec<u64> = r_of.iter().map(|b| number(b)).collect();
    let ask: Vec<u64> = f_of.map_or_else(|| vec![0; got.len()], |f| f.iter().map(|b| number(b)).collect());
    let rest = [0, u64::MAX >> (64 - 8 * n)];
    let still = ask.iter().all(|a| *a == ask[0]) && rest.contains(&ask[0]);
    if ask.iter().any(|a| a & mask != sent) || mask == 0 && !still {
        return None;
    }
    if got.iter().any(|v| v & clear != 0) || got.iter().all(|v| rest.contains(v)) {
        return None;
    }
    // [a bit, the mask of the others]
    let both = d.get("together").and_then(|b| b.as_array()).and_then(|b| {
        let others = u64::from_str_radix(b.get(1)?.as_str()?, 16).ok()?;
        Some((int(b.first()?)? & 63, others))
    });
    if both.is_some_and(|(bit, others)| got.iter().any(|v| (v >> bit & 1 != 0) != (v & others != 0))) {
        return None;
    }
    let different = got.iter().collect::<BTreeSet<_>>().len();
    let each = clear.count_ones() + both.is_some() as u32;
    if mask.count_ones() + different as u32 * each < READING_BITS {
        return None;
    }
    let mut messages = vec![];
    for (i, (&a, &v)) in ask.iter().zip(&got).enumerate() {
        let mut m = crate::pulse::obj(vec![
            ("s", json!(spans[i].0)),
            ("e", json!(spans[i].1)),
            ("frame", json!(i)),
        ]);
        let mut before = String::new();
        if let Some(arg) = d.get("arg").and_then(|x| x.as_table()) {
            let (k, n) = (text(arg, "name").unwrap_or("arg"), field(a, arg, "bits", false));
            m.insert(k.into(), json!(n));
            before = format!("{k} {n}: ");
        }
        let faults = list(p, "fault").into_iter();
        let faults = faults.filter(|x| v >> (get_i(x, "bit", 0) & 63) & 1 != 0);
        let faults: Vec<&str> = faults.filter_map(|x| text(x, "text")).collect();
        let (mut vals, mut said) = (vec![], vec![]);
        for x in list(p, "value").into_iter().filter(|_| faults.is_empty()) {
            let scale = x
                .get("scale")
                .map_or(1.0, |s| s.as_float().or(int(s).map(|i| i as f64)).unwrap_or(1.0));
            let signed = x.get("signed").and_then(|s| s.as_bool()).unwrap_or(false);
            let shown = format!(
                "{:.1$}",
                field(v, x, "bits", signed) as f64 * scale,
                get_i(x, "digits", 0).clamp(0, 9) as usize
            );
            let (name, unit) = (text(x, "name").unwrap_or(""), text(x, "unit").unwrap_or(""));
            said.push(format!("{name} {shown} {unit}").trim_end().to_string());
            vals.push(json!({"name": name, "value": shown.parse::<f64>().unwrap_or(0.0), "unit": unit}));
        }
        if !vals.is_empty() {
            m.insert("values".into(), json!(vals));
        }
        let words = if faults.is_empty() {
            said.join(", ")
        } else {
            faults.join(", ")
        };
        m.insert("text".into(), json!(before + &words));
        messages.push(Value::Object(m));
    }
    Some(Match {
        device: name(d),
        level: "consistent",
        evidence: crate::pulse::obj(vec![("readings", json!(got.len())), ("different", json!(different))]),
        messages,
    })
}

/// The same of a bus's lines: the one the answers are on, the one it is asked on where there are two.
fn reading(p: &toml::Table, lines: &Lines, spans: &[(i64, i64)]) -> Option<Match> {
    for (answered, r_of) in lines.iter().rev() {
        let others: Vec<Option<&String>> = lines.keys().filter(|l| *l != answered).map(Some).collect();
        for sent in if others.is_empty() { vec![None] } else { others } {
            let f_of = sent.map(|l| lines[l].as_slice());
            if let Some(mut m) = readings(p, f_of, r_of, spans) {
                if let Some(l) = sent {
                    m.evidence.insert("command_pin".into(), json!(l));
                }
                m.evidence.insert("answer_pin".into(), json!(answered));
                return Some(m);
            }
        }
    }
    None
}

/// An SPI bus's transfers, where they are this part's: each line tried as the one it is sent on, the answers on another.
pub fn read(p: &toml::Table, lines: &Lines, spans: &[(i64, i64)], flash: bool) -> Option<Match> {
    if kind(p) == "reading" {
        return reading(p, lines, spans);
    }
    let mut best: Option<Got> = None;
    for (sent, f_of) in lines {
        let r_of = lines
            .iter()
            .rfind(|(l, _)| *l != sent)
            .map(|(_, v)| v.as_slice())
            .unwrap_or(&[]);
        let got = match kind(p) {
            "register_map" => register_map(p, sent, f_of, r_of, spans),
            "blocks" => blocks(p, sent, f_of, r_of, spans),
            _ => table(p, sent, f_of, r_of, spans, flash),
        };
        if let Some(g) = got
            && best.as_ref().is_none_or(|b| g.0 > b.0)
        {
            best = Some(g);
        }
    }
    best.map(|(_, m)| m)
}
