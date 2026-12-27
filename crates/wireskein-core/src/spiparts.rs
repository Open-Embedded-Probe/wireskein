//! Parts on an SPI bus, by their packs (Python's `_engine/spiparts.py`): a command table (a flash's, a radio's: the first
//! byte a command, or one under a mask with a register's number in its other bits) and a register map (a sensor's: the
//! first byte a register's number and whether it is read). Each transfer in words, where it is.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value, json};

use crate::devices::{Match, be, device, get_i, int, kind, list, name, values};

const TABLE_SELECTIVE: f64 = 0.25; // a command table fitting by chance (its share of the first byte's values) at most for "consistent"
const NAMED: f64 = 0.7; // a register map's: the share of the transfers whose register it names, at least
const SHOWN: usize = 8; // bytes written, at most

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
/// then its bytes, those read after `skip` more.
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
    let mut msgs = vec![];
    for (i, f) in f_of.iter().enumerate().filter(|(_, f)| !f.is_empty()) {
        accesses += 1;
        let read = (f[0] as i64 & way != 0) != (write_bit != 0);
        let reg = (f[0] as i64 & rest) >> shift | high;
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
                // (before the first, a part may still wake up: a Bosch sensor's first read)
                misses += 1;
            }
        }
        let what = if read { "read" } else { "write" };
        let name = known.map_or_else(|| format!("0x{reg:02x}"), String::from);
        let (vals, said) = if read {
            values(p, reg, b, Some(step))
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
    if hits == 0 || misses > 0 || (named as f64) < NAMED * accesses as f64 {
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

/// An SPI bus's transfers, where they are this part's: each line tried as the one it is sent on, the answers on another.
pub fn read(p: &toml::Table, lines: &Lines, spans: &[(i64, i64)], flash: bool) -> Option<Match> {
    let mut best: Option<Got> = None;
    for (sent, f_of) in lines {
        let r_of = lines
            .iter()
            .rfind(|(l, _)| *l != sent)
            .map(|(_, v)| v.as_slice())
            .unwrap_or(&[]);
        let got = if kind(p) == "register_map" {
            register_map(p, sent, f_of, r_of, spans)
        } else {
            table(p, sent, f_of, r_of, spans, flash)
        };
        if let Some(g) = got
            && best.as_ref().is_none_or(|b| g.0 > b.0)
        {
            best = Some(g);
        }
    }
    best.map(|(_, m)| m)
}
