//! Protocols of one's own declared as tables (Python's `wireskein/_declared.py`, docs/protocols.md), and the tables
//! run on an analysis' buses (Python's `wireskein/tables.py`: `wireskein-tables/1`).
//!
//! A declaration reads what the analysis exports (the bus's layers), never the wire. Two shapes:
//!
//! - **frames** (`[frame]`): byte frames on a UART's byte stream, an SPI transfer or an I2C transaction (searched,
//!   resynchronizing on the next start that checks), or one frame each in a CAN, LIN or DMX512 frame's data (whole).
//!   Fields in order, a check (a CRC or a sum, by name) over some of them; an optional sequence counted per frame
//!   identifier.
//! - **lines** (`[lines]`): text lines on a UART pair, a command and its answer. Patterns (regular expressions with
//!   named groups) for a command, an answer and an unasked event; an answer belongs to the command just before it
//!   (with the same value of the group `pair` names, when it names one).
//!
//! Python's is the reference: the same request gives the same answer (tests/test_tables.py compares the two). Where
//! they differ: the patterns are the `regex` crate's (no look-around, no back-references: a table with one is refused
//! with why); a CRC is at most 64 bits wide; a host chosen among lines with as many commands each is the first to
//! send one (Python's is the first of a set); a format spec (`{x:#04x}`) is Python's for numbers and text, without
//! `n`, `e` and `g`.
//!
//! The request and its answer:
//!
//! ```text
//! {"format": "wireskein-tables/1", "tables": [{"path", "text"}], "tick_hz": HZ,
//!  "claims": [{"protocol", "roles", "params", "score", "layers"}]}
//! -> {"tables": [{"path", "name"} | {"path", "error"}],
//!     "claims": [{NAME: {"messages", "checks_passed", "checks_failed", "score"[, "error"]}}],   one a bus given
//!     "relations": [{"protocol", "roles", "score", "messages", "user": true, "checks_*"}],      on UART pairs
//!     "scores": [the claim's score raised by its tables]}                                       (not Python's)
//! or {"error": "why"}
//! ```

use regex::{Captures, Regex};
use serde_json::{Map, Value, json};

/// A declaration's format.
pub const FORMAT: &str = "wireskein-protocol/1";
/// The request's and answer's format.
pub const REQUEST: &str = "wireskein-tables/1";
/// Byte streams (searched).
pub const STREAM: [&str; 3] = ["uart", "spi", "i2c"];
/// Frames of their own (each one whole).
pub const FRAMED: [&str; 3] = ["can", "lin", "dmx512"];
/// A UART pair.
pub const PAIR: &str = "uart_pair";
/// A table's reading at this score or more is shown (Python's `_upper.SHOWN`).
pub const SHOWN: f64 = 0.3;

type R<T> = Result<T, String>;

// ---------------- Python's values ----------------

/// Python's `int(x)` of a table's or a frame's value.
fn py_int(v: &Value) -> R<i128> {
    match v {
        Value::Bool(b) => Ok(*b as i128),
        Value::Number(n) => n
            .as_i64()
            .map(i128::from)
            .or_else(|| n.as_u64().map(i128::from))
            .or_else(|| n.as_f64().filter(|f| f.is_finite()).map(|f| f.trunc() as i128))
            .ok_or_else(|| format!("ValueError: cannot convert {n} to integer")),
        Value::String(s) => s
            .trim()
            .replace('_', "")
            .parse::<i128>()
            .map_err(|_| format!("ValueError: invalid literal for int() with base 10: {}", repr(v))),
        _ => Err(format!(
            "TypeError: int() argument must be a string or a real number, not '{}'",
            type_name(v)
        )),
    }
}

/// An integer as a value (as JSON has it).
fn int_value(n: i128) -> Value {
    if let Ok(x) = i64::try_from(n) {
        json!(x)
    } else if let Ok(x) = u64::try_from(n) {
        json!(x)
    } else {
        json!(n as f64)
    }
}

/// An integer value (an int or a bool: Python's `isinstance(v, int)`).
fn as_int(v: &Value) -> Option<i128> {
    match v {
        Value::Bool(b) => Some(*b as i128),
        Value::Number(n) => n.as_i64().map(i128::from).or_else(|| n.as_u64().map(i128::from)),
        _ => None,
    }
}

/// Python's `bool(x)`.
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

fn type_name(v: &Value) -> &'static str {
    match v {
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Number(n) if n.is_f64() => "float",
        Value::Number(_) => "int",
        Value::String(_) => "str",
        Value::Array(_) => "list",
        Value::Object(_) => "dict",
    }
}

/// Python's `repr(float)`.
fn py_float(x: f64) -> String {
    if x.is_nan() {
        return "nan".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "inf" } else { "-inf" }.into();
    }
    let e = format!("{x:e}");
    let (m, exp) = e.split_once('e').unwrap_or((&e, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    if (-4..16).contains(&exp) {
        let s = format!("{x}");
        if s.contains('.') { s } else { s + ".0" }
    } else {
        let sign = if exp < 0 { '-' } else { '+' };
        format!("{m}e{sign}{:02}", exp.abs())
    }
}

/// Python's `repr(x)`.
fn repr(v: &Value) -> String {
    match v {
        Value::String(s) => {
            let q = if s.contains('\'') && !s.contains('"') {
                '"'
            } else {
                '\''
            };
            let mut out = String::from(q);
            for c in s.chars() {
                match c {
                    '\\' => out.push_str("\\\\"),
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\t' => out.push_str("\\t"),
                    c if c == q => {
                        out.push('\\');
                        out.push(c);
                    }
                    c if (c as u32) < 0x20 || c as u32 == 0x7F => out.push_str(&format!("\\x{:02x}", c as u32)),
                    c => out.push(c),
                }
            }
            out.push(q);
            out
        }
        _ => py_str(v),
    }
}

/// Python's `str(x)`.
fn py_str(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Bool(b) => if *b { "True" } else { "False" }.into(),
        Value::Number(n) => match as_int(v) {
            Some(i) => i.to_string(),
            None => py_float(n.as_f64().unwrap_or(f64::NAN)),
        },
        Value::String(s) => s.clone(),
        Value::Array(a) => format!("[{}]", a.iter().map(repr).collect::<Vec<_>>().join(", ")),
        Value::Object(o) => format!(
            "{{{}}}",
            o.iter()
                .map(|(k, x)| format!("{}: {}", repr(&Value::String(k.clone())), repr(x)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

/// A format spec of Python's mini-language: [[fill]align][sign][#][0][width][,|_][.precision][type].
#[derive(Default)]
struct Spec {
    fill: Option<char>,
    align: Option<char>,
    sign: Option<char>,
    alt: bool,
    zero: bool,
    width: usize,
    group: Option<char>,
    precision: Option<usize>,
    kind: Option<char>,
}

fn parse_spec(s: &str) -> R<Spec> {
    let c: Vec<char> = s.chars().collect();
    let mut sp = Spec::default();
    let mut i = 0;
    let is_align = |x: char| matches!(x, '<' | '>' | '^' | '=');
    if c.len() >= 2 && is_align(c[1]) {
        sp.fill = Some(c[0]);
        sp.align = Some(c[1]);
        i = 2;
    } else if !c.is_empty() && is_align(c[0]) {
        sp.align = Some(c[0]);
        i = 1;
    }
    if i < c.len() && matches!(c[i], '+' | '-' | ' ') {
        sp.sign = Some(c[i]);
        i += 1;
    }
    if i < c.len() && c[i] == '#' {
        sp.alt = true;
        i += 1;
    }
    if i < c.len() && c[i] == '0' {
        sp.zero = true;
        i += 1;
    }
    let digits = |i: &mut usize| -> Option<usize> {
        let st = *i;
        while *i < c.len() && c[*i].is_ascii_digit() {
            *i += 1;
        }
        (*i > st).then(|| c[st..*i].iter().collect::<String>().parse().unwrap_or(0))
    };
    sp.width = digits(&mut i).unwrap_or(0);
    if i < c.len() && matches!(c[i], ',' | '_') {
        sp.group = Some(c[i]);
        i += 1;
    }
    if i < c.len() && c[i] == '.' {
        i += 1;
        sp.precision = Some(digits(&mut i).ok_or("ValueError: Format specifier missing precision")?);
    }
    if i < c.len() {
        sp.kind = Some(c[i]);
        i += 1;
    }
    if i < c.len() {
        return Err("ValueError: Invalid format specifier".into());
    }
    Ok(sp)
}

/// Digits grouped by `g` every `n` from the right.
fn grouped(d: &str, g: char, n: usize) -> String {
    let c: Vec<char> = d.chars().collect();
    let mut out = String::new();
    for (k, x) in c.iter().enumerate() {
        if k > 0 && (c.len() - k).is_multiple_of(n) {
            out.push(g);
        }
        out.push(*x);
    }
    out
}

/// A body padded to the spec's width: `sign`+`prefix` before it (after the fill for `=`).
fn pad(sp: &Spec, sign: &str, prefix: &str, body: &str, numeric: bool) -> String {
    let (fill, align) = match (sp.fill, sp.align, sp.zero) {
        (f, Some(a), z) => (f.unwrap_or(if z { '0' } else { ' ' }), a),
        (_, None, true) if numeric => ('0', '='),
        (_, None, _) => (' ', if numeric { '>' } else { '<' }),
    };
    let len = sign.chars().count() + prefix.chars().count() + body.chars().count();
    let n = sp.width.saturating_sub(len);
    let f = |k: usize| fill.to_string().repeat(k);
    match align {
        '<' => format!("{sign}{prefix}{body}{}", f(n)),
        '^' => format!("{}{sign}{prefix}{body}{}", f(n / 2), f(n - n / 2)),
        '=' => format!("{sign}{prefix}{}{body}", f(n)),
        _ => format!("{}{sign}{prefix}{body}", f(n)),
    }
}

/// Python's `format(v, spec)` for the values a table's message has: numbers and text.
fn py_format(v: &Value, spec: &str) -> R<String> {
    let sp = parse_spec(spec)?;
    let unknown = |k: char| {
        format!(
            "ValueError: Unknown format code '{k}' for object of type '{}'",
            type_name(v)
        )
    };
    let sign_of = |neg: bool| match (neg, sp.sign) {
        (true, _) => "-",
        (false, Some('+')) => "+",
        (false, Some(' ')) => " ",
        _ => "",
    };
    let float = |x: f64, kind: char| -> R<String> {
        let p = sp.precision.unwrap_or(6);
        let (x, pct) = if kind == '%' { (x * 100.0, "%") } else { (x, "") };
        let mut d = format!("{:.p$}", x.abs());
        if kind == 'F' {
            d = d.to_uppercase();
        }
        if let Some(g) = sp.group {
            let (i, f) = d.split_once('.').map_or((d.as_str(), None), |(a, b)| (a, Some(b)));
            d = grouped(i, g, 3) + &f.map(|f| format!(".{f}")).unwrap_or_default();
        }
        Ok(pad(&sp, sign_of(x < 0.0), "", &(d + pct), true))
    };
    match v {
        Value::Bool(_) | Value::Number(_) if as_int(v).is_some() => {
            let n = as_int(v).unwrap_or(0);
            let a = n.unsigned_abs();
            let (body, prefix) = match sp.kind {
                None | Some('d') => (a.to_string(), ""),
                Some('x') => (format!("{a:x}"), "0x"),
                Some('X') => (format!("{a:X}"), "0X"),
                Some('o') => (format!("{a:o}"), "0o"),
                Some('b') => (format!("{a:b}"), "0b"),
                Some('c') => {
                    let ch = u32::try_from(n)
                        .ok()
                        .and_then(char::from_u32)
                        .ok_or("OverflowError: %c arg not in range(0x110000)")?;
                    return Ok(pad(&sp, "", "", &ch.to_string(), false));
                }
                Some(k @ ('f' | 'F' | '%')) => return float(n as f64, k),
                Some(k) => return Err(unknown(k)),
            };
            let body = match (sp.group, sp.kind) {
                (Some(g), None | Some('d')) => grouped(&body, g, 3),
                (Some('_'), Some(_)) => grouped(&body, '_', 4),
                (Some(_), Some(_)) => return Err("ValueError: Cannot specify ',' with this format code".into()),
                (None, _) => body,
            };
            Ok(pad(&sp, sign_of(n < 0), if sp.alt { prefix } else { "" }, &body, true))
        }
        Value::Number(x) => {
            let x = x.as_f64().unwrap_or(f64::NAN);
            match sp.kind {
                None if sp.precision.is_none() => Ok(pad(&sp, sign_of(x < 0.0), "", &py_float(x.abs()), true)),
                None => Err("ValueError: a float's format without a type: give f".into()),
                Some(k @ ('f' | 'F' | '%')) => float(x, k),
                Some(k) => Err(unknown(k)),
            }
        }
        Value::String(s) => match sp.kind {
            None | Some('s') if sp.sign.is_none() && !sp.alt && sp.group.is_none() => {
                let body: String = match sp.precision {
                    Some(p) => s.chars().take(p).collect(),
                    None => s.clone(),
                };
                Ok(pad(&sp, "", "", &body, false))
            }
            None | Some('s') => Err("ValueError: Sign not allowed in string format specifier".into()),
            Some(k) => Err(unknown(k)),
        },
        _ => Err(format!(
            "TypeError: unsupported format string passed to {}.__format__",
            type_name(v)
        )),
    }
}

/// Python's `bytes.fromhex`: pairs of hex digits, whitespace between them.
fn fromhex(s: &str) -> R<Vec<u8>> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len() / 2);
    let mut i = 0;
    let digit = |c: u8| (c as char).to_digit(16);
    while i < b.len() {
        if b[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let hi = digit(b[i]);
        let lo = b.get(i + 1).and_then(|&c| digit(c));
        match (hi, lo) {
            (Some(h), Some(l)) => out.push((h * 16 + l) as u8),
            _ => {
                let at = if hi.is_none() { i } else { i + 1 };
                return Err(format!(
                    "ValueError: non-hexadecimal number found in fromhex() arg at position {at}"
                ));
            }
        }
        i += 2;
    }
    Ok(out)
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

// ---------------- checks ----------------

/// name: (width, poly, init, refin, refout, xorout)
pub const CRC: [(&str, u32, u64, u64, bool, bool, u64); 8] = [
    ("crc8", 8, 0x07, 0x00, false, false, 0x00),
    ("crc8_maxim", 8, 0x31, 0x00, true, true, 0x00),
    ("crc8_sae_j1850", 8, 0x1D, 0xFF, false, false, 0xFF),
    ("crc16_modbus", 16, 0x8005, 0xFFFF, true, true, 0x0000),
    ("crc16_ccitt_false", 16, 0x1021, 0xFFFF, false, false, 0x0000),
    ("crc16_xmodem", 16, 0x1021, 0x0000, false, false, 0x0000),
    ("crc16_kermit", 16, 0x1021, 0x0000, true, true, 0x0000),
    ("crc32", 32, 0x04C1_1DB7, 0xFFFF_FFFF, true, true, 0xFFFF_FFFF),
];
/// The sums a check may be.
pub const SUMS: [&str; 3] = ["sum8", "xor8", "sum16"];

fn bit_length(v: i128) -> u32 {
    128 - v.unsigned_abs().leading_zeros()
}

/// Python's `int(f"{v:0{n}b}"[::-1], 2)`.
fn reflect(v: i128, n: u32) -> R<i128> {
    if v < 0 {
        return Err("ValueError: a negative value reflected".into());
    }
    let l = n.max(bit_length(v));
    let mut out = 0i128;
    for k in 0..l {
        if v >> k & 1 == 1 {
            out |= 1 << (l - 1 - k);
        }
    }
    Ok(out)
}

/// A CRC as Python's `_declared.crc` makes it.
pub fn crc(data: &[u8], width: i128, poly: i128, init: i128, refin: bool, refout: bool, xorout: i128) -> R<i128> {
    if width < 8 {
        return Err("ValueError: negative shift count".into());
    }
    if width > 64 {
        return Err(format!("a CRC of {width} bits: 64 at most"));
    }
    let w = width as u32;
    let (top, mask) = (1i128 << (w - 1), (1i128 << w) - 1);
    let mut c = init;
    for &b in data {
        let b = if refin { reflect(b as i128, 8)? } else { b as i128 };
        c ^= b << (w - 8);
        for _ in 0..8 {
            c = if c & top != 0 {
                ((c << 1) ^ poly) & mask
            } else {
                (c << 1) & mask
            };
        }
    }
    Ok((if refout { reflect(c, w)? } else { c }) ^ xorout)
}

fn check_value(spec: &Map<String, Value>, data: &[u8], attrs: &Map<String, Value>) -> R<i128> {
    let num = |v: &Value| -> R<i128> {
        match v.as_str().and_then(|s| s.strip_prefix('@')) {
            Some(k) => py_int(attrs.get(k).ok_or_else(|| format!("KeyError: '{k}'"))?),
            None => py_int(v),
        }
    };
    let kind = spec.get("kind").and_then(|k| k.as_str()).unwrap_or("");
    let get_int = |k: &str, d: i128| spec.get(k).map_or(Ok(d), py_int);
    let get_bool = |k: &str, d: bool| spec.get(k).map_or(d, truthy);
    if let Some(&(_, w, poly, init, refin, refout, xorout)) = CRC.iter().find(|c| c.0 == kind) {
        let init = spec.get("init").map_or(Ok(init as i128), num)?;
        return crc(
            data,
            w as i128,
            get_int("poly", poly as i128)?,
            init,
            get_bool("refin", refin),
            get_bool("refout", refout),
            get_int("xorout", xorout as i128)?,
        );
    }
    if kind == "crc" {
        let need = |k: &str| spec.get(k).ok_or_else(|| format!("KeyError: '{k}'")).and_then(py_int);
        return crc(
            data,
            need("width")?,
            need("poly")?,
            spec.get("init").map_or(Ok(0), num)?,
            get_bool("refin", false),
            get_bool("refout", false),
            get_int("xorout", 0)?,
        );
    }
    let mut v = spec.get("init").map_or(Ok(0), num)?;
    let xorout = get_int("xorout", 0)?;
    if kind == "xor8" {
        for &b in data {
            v ^= b as i128;
        }
        return Ok((v & 0xFF) ^ xorout);
    }
    let w = if kind == "sum8" { 0xFF } else { 0xFFFF };
    Ok(((v + data.iter().map(|&b| b as i128).sum::<i128>()) & w) ^ xorout)
}

// ---------------- text of a message ----------------

fn field_re() -> &'static Regex {
    static RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\{([@\w]+)(?:\|([^}:]*))?(?::([^}]*))?\}").expect("the field pattern"))
}

/// A message's text: {name}, {name:spec} (Python's spec: x, 02x, #x, d), {name|default} for an empty value.
pub fn text(template: &str, values: &Map<String, Value>) -> R<String> {
    let mut out = String::new();
    let mut last = 0;
    for m in field_re().captures_iter(template) {
        let all = m.get(0).expect("a match");
        out.push_str(&template[last..all.start()]);
        last = all.end();
        let empty = Value::String(String::new());
        let v = values.get(m[1].trim_start_matches('@')).unwrap_or(&empty);
        if (v.is_null() || v.as_str() == Some("")) && m.get(2).is_some() {
            out.push_str(&m[2]);
            continue;
        }
        match m.get(3).map(|s| s.as_str()).filter(|s| !s.is_empty()) {
            Some(spec) => out.push_str(&py_format(v, spec)?),
            None => out.push_str(&py_str(v)),
        }
    }
    out.push_str(&template[last..]);
    Ok(out)
}

// ---------------- frames ----------------

type Vals = Map<String, Value>;
/// The frames found in a byte unit (start, values), the checks passed and failed.
type Found = (Vec<(usize, Vals)>, u64, u64);

struct Frames {
    fields: Vec<Map<String, Value>>,
    names: Vec<String>,
    show: Vec<String>,
    text: Option<Value>,
    seq: Option<Map<String, Value>>,
    fixed_after: Vec<Option<i128>>,
}

/// What a frame tried at a place gives: none there, or (its end, its values, its check: passed, failed or none).
type At = Option<(usize, Vals, Option<bool>)>;

impl Frames {
    fn new(spec: &Value, at: &str) -> R<Frames> {
        let fields: Vec<Map<String, Value>> = match spec.get("fields") {
            Some(Value::Array(a)) => a
                .iter()
                .map(|f| {
                    f.as_object()
                        .cloned()
                        .ok_or_else(|| format!("{at}: a field is a table"))
                })
                .collect::<R<_>>()?,
            Some(_) => return Err(format!("{at}: [frame] fields is a list")),
            None => return Err("KeyError: 'fields'".into()),
        };
        let mut names: Vec<String> = vec![];
        let mut fnames = vec![];
        for f in &fields {
            let Some(name) = f.get("name").and_then(|n| n.as_str()) else {
                return Err(format!("{at}: a field without a name"));
            };
            if let Some(of) = f.get("of") {
                if !of.as_str().is_some_and(|o| names.iter().any(|n| n == o)) {
                    return Err(format!("{at}: field {name} is of {}, not a field before it", repr(of)));
                }
            } else {
                let size = f.get("size").cloned().unwrap_or(json!(1));
                let ok = as_int(&size).is_some()
                    || size
                        .as_str()
                        .is_some_and(|s| s == "rest" || names.iter().any(|n| n == s));
                if !ok {
                    return Err(format!(
                        "{at}: field {name}: size is a number, a field before it, or \"rest\""
                    ));
                }
            }
            if let Some(c) = f.get("check") {
                let k = c.get("kind").and_then(|k| k.as_str());
                if !k.is_some_and(|k| CRC.iter().any(|c| c.0 == k) || SUMS.contains(&k) || k == "crc") {
                    let all: Vec<&str> = CRC.iter().map(|c| c.0).chain(SUMS).chain(["crc"]).collect();
                    let k = c.get("kind").map_or("None".into(), repr);
                    return Err(format!(
                        "{at}: field {name}: check kind {k} (one of {})",
                        all.join(", ")
                    ));
                }
                for o in c.get("over").and_then(|o| o.as_array()).into_iter().flatten() {
                    if !o.as_str().is_some_and(|o| names.iter().any(|n| n == o)) {
                        return Err(format!(
                            "{at}: field {name}: the check is over {}, not a field before it",
                            repr(o)
                        ));
                    }
                }
            }
            names.push(name.into());
            fnames.push(name.to_string());
        }
        let size_of = |g: &Map<String, Value>| g.get("size").map_or(Some(1), as_int);
        let fixed_after = (0..fields.len())
            .map(|i| {
                fields[i + 1..]
                    .iter()
                    .filter(|g| !g.contains_key("of"))
                    .map(size_of)
                    .sum::<Option<i128>>()
            })
            .collect();
        let show = match spec.get("show").filter(|s| truthy(s)) {
            Some(Value::Array(a)) => a.iter().map(py_str).collect(),
            Some(s) => return Err(format!("{at}: show is a list, not {}", repr(s))),
            None => fields
                .iter()
                .filter(|f| !f.contains_key("check"))
                .filter_map(|f| f["name"].as_str().map(String::from))
                .collect(),
        };
        Ok(Frames {
            fields,
            names: fnames,
            show,
            text: spec.get("text").cloned(),
            seq: spec
                .get("sequence")
                .and_then(|s| s.as_object().cloned())
                .filter(|s| !s.is_empty()),
            fixed_after,
        })
    }

    fn from_bytes(b: &[u8], f: &Map<String, Value>) -> R<Option<i128>> {
        if b.is_empty() || b.len() > 8 {
            return Ok(None);
        }
        let little = match f.get("endian") {
            None => false,
            Some(Value::String(s)) if s == "big" => false,
            Some(Value::String(s)) if s == "little" => true,
            Some(_) => return Err("ValueError: byteorder must be either 'little' or 'big'".into()),
        };
        let mut n = 0i128;
        for k in 0..b.len() {
            let x = if little { b[b.len() - 1 - k] } else { b[k] };
            n = n << 8 | x as i128;
        }
        Ok(Some(n))
    }

    fn value(f: &Map<String, Value>, b: &[u8], n: Option<i128>) -> R<Value> {
        let as_ = f.get("as").and_then(|a| a.as_str());
        if let Some(m) = f.get("mask") {
            let m = py_int(m)?;
            let n = n.ok_or("TypeError: unsupported operand type(s) for &: 'NoneType' and 'int'")?;
            if m == 0 {
                return Err("ValueError: negative shift count".into());
            }
            let v = (n & m) >> (bit_length(m & -m) - 1);
            return Ok(if as_ == Some("bool") {
                json!(v != 0)
            } else {
                int_value(v)
            });
        }
        Ok(match (as_, n) {
            (Some("hex"), _) | (_, None) => json!(hex(b)),
            (Some("bool"), Some(n)) => json!(n != 0),
            (_, Some(n)) => int_value(n),
        })
    }

    fn at(&self, data: &[u8], i: usize, whole: bool, attrs: &Vals) -> R<At> {
        let mut raw: Vec<(String, Vec<u8>)> = vec![];
        let mut vals = Vals::new();
        let (mut pos, mut ok) = (i as i128, None);
        let raw_of = |raw: &[(String, Vec<u8>)], k: &str| -> R<Vec<u8>> {
            raw.iter()
                .find(|(n, _)| n == k)
                .map(|(_, b)| b.clone())
                .ok_or_else(|| format!("KeyError: '{k}'"))
        };
        for (k, f) in self.fields.iter().enumerate() {
            let name = &self.names[k];
            if let Some(of) = f.get("of") {
                let b = raw_of(&raw, of.as_str().unwrap_or(""))?;
                let n = Self::from_bytes(&b, f)?;
                vals.insert(name.clone(), Self::value(f, &b, n)?);
                continue;
            }
            let size_v = f.get("size").cloned().unwrap_or(json!(1));
            let size: i128 = if size_v.as_str() == Some("rest") {
                match self.fixed_after[k] {
                    None => return Ok(None),
                    Some(after) => data.len() as i128 - pos - after,
                }
            } else if let Some(s) = size_v.as_str() {
                match vals.get(s) {
                    Some(v) if as_int(v).is_some() => as_int(v).unwrap_or(0),
                    Some(_) => {
                        let b = raw_of(&raw, s)?;
                        b.iter()
                            .fold(0i128, |a, &x| a.saturating_mul(256).saturating_add(x as i128))
                    }
                    None => return Err(format!("KeyError: '{s}'")),
                }
            } else {
                as_int(&size_v).unwrap_or(1)
            };
            if size < 0 || pos + size > data.len() as i128 {
                return Ok(None);
            }
            let b = data[pos as usize..(pos + size) as usize].to_vec();
            pos += size;
            raw.push((name.clone(), b.clone()));
            let n = Self::from_bytes(&b, f)?;
            if let Some(e) = f.get("equals") {
                let e = py_int(e)?;
                if n != Some(e) {
                    return Ok(None);
                }
            }
            if let Some(m) = f.get("max") {
                match n {
                    None => return Ok(None),
                    Some(n) if n > py_int(m)? => return Ok(None),
                    _ => {}
                }
            }
            if let Some(m) = f.get("min") {
                match n {
                    None => return Ok(None),
                    Some(n) if n < py_int(m)? => return Ok(None),
                    _ => {}
                }
            }
            if let Some(c) = f.get("check") {
                let c = c.as_object().ok_or("TypeError: a check is a table")?;
                let mut over = vec![];
                for o in c.get("over").and_then(|o| o.as_array()).into_iter().flatten() {
                    over.extend(raw_of(&raw, o.as_str().unwrap_or(""))?);
                }
                let good = Some(check_value(c, &over, attrs)?) == n;
                ok = Some(good);
                if !good {
                    return Ok(Some((pos as usize, vals, Some(false))));
                }
                continue;
            }
            vals.insert(name.clone(), Self::value(f, &b, n)?);
        }
        if whole && pos != data.len() as i128 {
            return Ok(None);
        }
        Ok(Some((pos as usize, vals, ok)))
    }

    /// (frames (start, values), passed, failed) in a byte unit: the whole of it, or searched.
    fn read(&self, data: &[u8], whole: bool, attrs: &Vals) -> R<Found> {
        if whole {
            return Ok(match self.at(data, 0, true, attrs)? {
                None => (vec![], 0, 0),
                Some((_, vals, ok)) => (
                    if ok != Some(false) { vec![(0, vals)] } else { vec![] },
                    (ok == Some(true)) as u64,
                    (ok == Some(false)) as u64,
                ),
            });
        }
        let (mut out, mut ok, mut bad, mut i) = (vec![], 0, 0, 0);
        while i < data.len() {
            let Some((end, vals, good)) = self.at(data, i, false, attrs)? else {
                i += 1;
                continue;
            };
            if good == Some(false) {
                bad += 1;
                i += 1;
                continue;
            }
            ok += (good == Some(true)) as u64;
            out.push((i, vals));
            i = end.max(i + 1);
        }
        Ok((out, ok, bad))
    }

    fn message(&self, vals: &Vals, attrs: &Vals, s: Value, extra: &Vals) -> Vals {
        let mut m = Vals::new();
        m.insert("s".into(), s);
        for k in &self.show {
            let k = k.trim_start_matches('@');
            let v = vals.get(k).or_else(|| attrs.get(k)).cloned().unwrap_or(Value::Null);
            m.insert(k.into(), v);
        }
        m.extend(extra.clone());
        m
    }
}

// ---------------- a declared protocol ----------------

struct Lines {
    spec: Map<String, Value>,
    command: Regex,
    answer: Regex,
    event: Option<Regex>,
}

/// A protocol declared as a table.
pub struct Declared {
    pub name: String,
    pub over: Vec<String>,
    pub path: String,
    frames: Option<Frames>,
    lines: Option<Lines>,
}

/// A pattern as Python's `re.match` takes it: at the start of the text.
fn pattern(p: &Value, at: &str, k: &str) -> R<Regex> {
    let p = p
        .as_str()
        .ok_or_else(|| format!("{at}: [lines] {k} is a regular expression"))?;
    Regex::new(&format!(r"\A(?:{p})")).map_err(|e| {
        format!(
            "{at}: [lines] {k}: {}",
            e.to_string().lines().last().unwrap_or("not a regular expression")
        )
    })
}

/// A protocol's name: owner.name (Python's `plugins._name`).
fn owner_name(s: &str) -> bool {
    let word = |w: &str| {
        let mut c = w.chars();
        c.next().is_some_and(|x| x.is_ascii_lowercase())
            && c.all(|x| x.is_ascii_lowercase() || x.is_ascii_digit() || x == '_')
    };
    s.split_once('.').is_some_and(|(a, b)| word(a) && word(b))
}

impl Declared {
    /// A table read (its TOML as a value); `at` says where it is in what is refused.
    pub fn new(doc: &Value, at: &str) -> R<Declared> {
        if doc.get("format").and_then(|f| f.as_str()) != Some(FORMAT) {
            return Err(format!("{at}: format must be '{FORMAT}'"));
        }
        let name = doc.get("name").cloned().unwrap_or(Value::Null);
        if !name.as_str().is_some_and(owner_name) {
            return Err(format!(
                "a protocol's name is its owner's namespace and its own, owner.name (lowercase letters, digits and \
                 _): {}",
                repr(&name)
            ));
        }
        let over_v = doc.get("over").filter(|o| truthy(o));
        let over: Vec<String> = match over_v {
            Some(Value::Array(a)) => a.iter().map(py_str).collect(),
            _ => vec![],
        };
        let known = |b: &str| STREAM.contains(&b) || FRAMED.contains(&b) || b == PAIR;
        if over.is_empty()
            || !over_v.is_some_and(|o| o.as_array().is_some_and(|a| a.iter().all(|x| x.is_string())))
            || !over.iter().all(|b| known(b))
        {
            let mut k: Vec<&str> = STREAM.iter().chain(FRAMED.iter()).copied().chain([PAIR]).collect();
            k.sort();
            let said = match over_v {
                None => "()".into(),
                Some(Value::Array(a)) if a.len() == 1 => format!("({},)", repr(&a[0])),
                Some(Value::Array(a)) => format!("({})", a.iter().map(repr).collect::<Vec<_>>().join(", ")),
                Some(v) => repr(v),
            };
            return Err(format!("{at}: over names buses among {}, not {said}", k.join(", ")));
        }
        let frames = doc.get("frame").map(|f| Frames::new(f, at)).transpose()?;
        let lines_v = doc.get("lines").filter(|l| !l.is_null());
        if frames.is_none() == lines_v.is_none() {
            return Err(format!("{at}: one of [frame] and [lines]"));
        }
        let mut lines = None;
        if let Some(l) = lines_v {
            if over.iter().any(|b| b != PAIR) {
                return Err(format!("{at}: [lines] rides on uart_pair"));
            }
            let spec = l
                .as_object()
                .cloned()
                .ok_or_else(|| format!("{at}: [lines] is a table"))?;
            let get = |k: &str| spec.get(k).map(|p| pattern(p, at, k)).transpose();
            let (command, answer, event) = (get("command")?, get("answer")?, get("event")?);
            let (Some(command), Some(answer)) = (command, answer) else {
                return Err(format!("{at}: [lines] has a command and an answer"));
            };
            lines = Some(Lines {
                spec,
                command,
                answer,
                event,
            });
        } else if over.iter().any(|b| b == PAIR) {
            return Err(format!("{at}: [frame] rides on byte streams and frames, not uart_pair"));
        }
        Ok(Declared {
            name: name.as_str().unwrap_or_default().into(),
            over,
            path: at.into(),
            frames,
            lines,
        })
    }

    /// A table read from its TOML text.
    pub fn parse(text: &str, at: &str) -> R<Declared> {
        let doc: Value = toml::from_str(text).map_err(|e| format!("TOMLDecodeError: {}", e.message()))?;
        Declared::new(&doc, at)
    }

    /// What the table finds on a bus as the analysis exports it: `{"messages", "checks_passed", "checks_failed"}`.
    pub fn decode(&self, bus: &Map<String, Value>) -> R<Value> {
        match (&self.frames, &self.lines) {
            (_, Some(l)) => self.pairs(l, bus),
            (Some(f), None) => self.frames(f, bus),
            (None, None) => Err("no shape".into()),
        }
    }

    fn frames(&self, fr: &Frames, bus: &Map<String, Value>) -> R<Value> {
        let mut msgs: Vec<Value> = vec![];
        let (mut ok, mut bad) = (0u64, 0u64);
        let mut last: Vec<(Value, Value)> = vec![];
        let mut add = |vals: &Vals, attrs: &Vals, s: Value, extra: &Vals| -> R<()> {
            let mut m = fr.message(vals, attrs, s, extra);
            let mut gap = false;
            if let Some(seq) = &fr.seq {
                let key = match seq.get("per").filter(|p| truthy(p)) {
                    Some(p) => attrs
                        .get(py_str(p).trim_start_matches('@'))
                        .cloned()
                        .unwrap_or(Value::Null),
                    None => Value::Null,
                };
                let field = seq.get("field").ok_or("KeyError: 'field'")?;
                let v = vals.get(&py_str(field)).cloned().unwrap_or(Value::Null);
                let modulo = seq.get("modulo").map_or(Ok(256), py_int)?;
                if let Some((_, before)) = last.iter().find(|(k, _)| *k == key) {
                    let b = as_int(before).ok_or_else(|| {
                        format!(
                            "TypeError: unsupported operand type(s) for +: '{}' and 'int'",
                            type_name(before)
                        )
                    })?;
                    if modulo == 0 {
                        return Err("ZeroDivisionError: integer modulo by zero".into());
                    }
                    let r = (b + 1) % modulo;
                    let r = if r != 0 && (r < 0) != (modulo < 0) {
                        r + modulo
                    } else {
                        r
                    };
                    gap = as_int(&v) != Some(r);
                }
                match last.iter_mut().find(|(k, _)| *k == key) {
                    Some(x) => x.1 = v,
                    None => last.push((key, v)),
                }
                m.insert("level".into(), json!(if gap { "warn" } else { "ok" }));
            }
            if let Some(t) = fr.text.as_ref().filter(|t| truthy(t)) {
                let t = t.as_str().ok_or("TypeError: expected string or bytes-like object")?;
                let mut all = attrs.clone();
                all.extend(vals.clone());
                let mut out = text(t, &all)?;
                if let Some(seq) = &fr.seq
                    && gap
                {
                    out += &seq.get("note").map_or(" (sequence skipped)".into(), py_str);
                }
                m.insert("text".into(), json!(out));
            }
            msgs.push(Value::Object(m));
            Ok(())
        };
        let none = Vals::new();
        if let Some(Value::Object(b)) = bus.get("bytes") {
            let data = fromhex(b.get("hex").and_then(|h| h.as_str()).ok_or("KeyError: 'hex'")?)?;
            let ticks = b.get("s").and_then(|s| s.as_array()).ok_or("KeyError: 's'")?;
            let got;
            (got, ok, bad) = fr.read(&data, false, &none)?;
            for (i, vals) in got {
                add(&vals, &none, ticks.get(i).cloned().unwrap_or(Value::Null), &none)?;
            }
        }
        for t in bus.get("transfers").and_then(|t| t.as_array()).into_iter().flatten() {
            let t = t.as_object().ok_or("AttributeError: a transfer is a dict")?;
            for (pin, hx) in t {
                let Some(hx) = hx.as_str().filter(|_| pin != "s" && pin != "e") else {
                    continue;
                };
                let (got, o, b) = fr.read(&fromhex(hx)?, false, &none)?;
                (ok, bad) = (ok + o, bad + b);
                for (_, vals) in got {
                    let s = t.get("s").cloned().ok_or("KeyError: 's'")?;
                    let mut extra = Vals::new();
                    extra.insert("line".into(), json!(pin));
                    add(&vals, &none, s, &extra)?;
                }
            }
        }
        for t in bus.get("transactions").and_then(|t| t.as_array()).into_iter().flatten() {
            let Some(data) = t.get("bytes").and_then(|b| b.as_str()).filter(|b| !b.is_empty()) else {
                continue;
            };
            let mut attrs = Vals::new();
            attrs.insert("addr".into(), t.get("addr").cloned().unwrap_or(Value::Null));
            let (got, o, b) = fr.read(&fromhex(data)?, false, &attrs)?;
            (ok, bad) = (ok + o, bad + b);
            for (_, vals) in got {
                add(&vals, &attrs, t.get("s").cloned().unwrap_or(Value::Null), &none)?;
            }
        }
        let frames = [bus.get("frames"), bus.get("packets")]
            .into_iter()
            .flatten()
            .find(|v| truthy(v))
            .and_then(|v| v.as_array());
        for f in frames.into_iter().flatten() {
            let Some(f) = f.as_object().filter(|f| f.get("ok") != Some(&json!(false))) else {
                continue;
            };
            let attrs: Vals = f
                .iter()
                .filter(|(k, _)| !matches!(k.as_str(), "data" | "s" | "e"))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            let data = match f.get("data") {
                Some(Value::String(s)) => fromhex(s)?,
                Some(v) if truthy(v) => return Err("TypeError: fromhex() argument must be str".into()),
                _ => vec![],
            };
            let (got, o, b) = fr.read(&data, true, &attrs)?;
            (ok, bad) = (ok + o, bad + b);
            for (_, vals) in got {
                add(&vals, &attrs, f.get("s").cloned().unwrap_or(Value::Null), &none)?;
            }
        }
        Ok(json!({"messages": msgs, "checks_passed": ok, "checks_failed": bad}))
    }

    /// A message's lines: each with its ticks spread over the message's.
    fn lines_of(msg: &Value) -> R<Vec<(String, i64, i64)>> {
        let text = msg.get("text").and_then(|t| t.as_str()).ok_or("KeyError: 'text'")?;
        let s = msg.get("s").and_then(|v| v.as_f64()).ok_or("KeyError: 's'")?;
        let e = msg.get("e").and_then(|v| v.as_f64()).ok_or("KeyError: 'e'")?;
        let chars: Vec<char> = text.chars().collect();
        let per = (e - s) / chars.len().max(1) as f64;
        let mut out = vec![];
        let mut pos = 0usize;
        for line in chars.split(|&c| c == '\n') {
            let l: String = line.iter().collect();
            let t = l.trim_matches('\r');
            if !t.is_empty() {
                out.push((
                    t.to_string(),
                    (s + pos as f64 * per) as i64,
                    (s + (pos + line.len() + 1) as f64 * per) as i64,
                ));
            }
            pos += line.len() + 1;
        }
        Ok(out)
    }

    fn groups(re: &Regex, c: &Captures, words: &[String]) -> Vals {
        let mut out = Vals::new();
        for n in re.capture_names().flatten() {
            let v = c.name(n).map(|m| m.as_str());
            let x = if words.iter().any(|w| w == n) {
                json!(v.unwrap_or("").split_whitespace().collect::<Vec<_>>())
            } else {
                v.map_or(Value::Null, |v| json!(v))
            };
            out.insert(n.into(), x);
        }
        out
    }

    fn pairs(&self, l: &Lines, bus: &Map<String, Value>) -> R<Value> {
        let spec = &l.spec;
        let key = spec.get("pair").filter(|k| truthy(k)).map(py_str);
        let words: Vec<String> = spec
            .get("words")
            .and_then(|w| w.as_array())
            .map(|a| a.iter().map(py_str).collect())
            .unwrap_or_default();
        let empty = Map::new();
        let warn = spec.get("warn").and_then(|w| w.as_object()).unwrap_or(&empty);
        let mut lines: Vec<(String, i64, i64, Value)> = vec![];
        for m in bus
            .get("messages")
            .and_then(|m| m.as_array())
            .ok_or("KeyError: 'messages'")?
        {
            let pin = m.get("pin").cloned().ok_or("KeyError: 'pin'")?;
            for (t, a, b) in Self::lines_of(m)? {
                lines.push((t, a, b, pin.clone()));
            }
        }
        lines.sort_by_key(|x| x.1);
        // the host: the line with the most commands (not answers); the first to send one where as many
        let mut pins: Vec<&Value> = vec![];
        for x in &lines {
            if !pins.contains(&&x.3) {
                pins.push(&x.3);
            }
        }
        let commands = |p: &Value| {
            lines
                .iter()
                .filter(|(t, .., q)| q == p && l.command.is_match(t) && !l.answer.is_match(t))
                .count()
        };
        let mut host: Option<Value> = None;
        let mut most = 0;
        for p in pins {
            let n = commands(p);
            if host.is_none() || n > most {
                host = Some(p.clone());
                most = n;
            }
        }
        let mut out: Vec<Vals> = vec![];
        let (mut passed, mut failed) = (0u64, 0u64);
        let mut pending: Option<usize> = None;
        for (text_, a, b, pin) in &lines {
            if Some(pin) == host.as_ref() {
                let Some(c) = l.command.captures(text_) else {
                    continue;
                };
                if l.answer.is_match(text_) {
                    continue;
                }
                if let Some(p) = pending {
                    failed += 1;
                    let t = py_str(&out[p]["text"]) + " -> (no answer)";
                    out[p].insert("level".into(), json!("warn"));
                    out[p].insert("text".into(), json!(t));
                }
                let mut m = Vals::new();
                m.insert("s".into(), json!(a));
                m.insert("e".into(), json!(b));
                m.extend(Self::groups(&l.command, &c, &words));
                m.insert("status".into(), Value::Null);
                m.insert("text".into(), json!(text_));
                out.push(m);
                pending = Some(out.len() - 1);
                continue;
            }
            if let Some(ev) = l.event.as_ref().and_then(|e| e.captures(text_).map(|c| (e, c))) {
                let mut m = Vals::new();
                m.insert("s".into(), json!(a));
                m.insert("e".into(), json!(b));
                m.extend(Self::groups(ev.0, &ev.1, &words));
                m.insert("text".into(), json!(text_));
                m.insert("level".into(), json!("ok"));
                out.push(m);
                continue;
            }
            let Some(r) = l.answer.captures(text_) else {
                continue;
            };
            let g = Self::groups(&l.answer, &r, &words);
            let other = match (&key, pending) {
                (Some(k), Some(p)) => {
                    if !l.answer.capture_names().flatten().any(|n| n == k) {
                        return Err("IndexError: no such group".into());
                    }
                    let mine = r.name(k).map_or(Value::Null, |m| json!(m.as_str()));
                    mine != out[p].get(k).cloned().unwrap_or(Value::Null)
                }
                _ => false,
            };
            let Some(p) = pending.filter(|_| !other) else {
                failed += 1;
                let mut m = Vals::new();
                m.insert("s".into(), json!(a));
                m.insert("e".into(), json!(b));
                m.extend(g);
                m.insert("text".into(), json!(format!("{text_} (answers no command)")));
                m.insert("level".into(), json!("error"));
                out.push(m);
                continue;
            };
            passed += 1;
            let mut raw = Vals::new();
            for n in l.answer.capture_names().flatten() {
                raw.insert(n.into(), json!(r.name(n).map_or("", |m| m.as_str())));
            }
            raw.insert("command".into(), out[p]["text"].clone());
            let bad = warn.iter().any(|(k, v)| {
                let got = r.name(k).map(|m| json!(m.as_str()));
                got.as_ref() == Some(v)
            });
            let template = match spec.get("answered") {
                Some(t) => t
                    .as_str()
                    .ok_or("TypeError: expected string or bytes-like object")?
                    .to_string(),
                None => format!("{{command}} -> {text_}"),
            };
            let t = text(&template, &raw)?;
            let m = &mut out[p];
            for (k, v) in g {
                if Some(&k) != key.as_ref() {
                    m.insert(k, v);
                }
            }
            m.insert("e".into(), json!(b));
            m.insert("level".into(), json!(if bad { "warn" } else { "ok" }));
            m.insert("text".into(), json!(t));
            pending = None;
        }
        Ok(json!({"messages": out, "checks_passed": passed, "checks_failed": failed}))
    }
}

/// The confidence a protocol's checks give, as Modbus RTU's: (1 - 0.5^passed) passed / (passed + failed)
/// (Python's `plugins._score`).
pub fn score(passed: u64, failed: u64) -> f64 {
    if passed == 0 {
        return 0.0;
    }
    (1.0 - 0.5f64.powi(passed.min(4096) as i32)) * passed as f64 / (passed + failed) as f64
}

/// A table's finding on a bus as Python's `_upper._protocols` keeps it.
fn finding(p: &Declared, bus: &Map<String, Value>) -> Value {
    let (got, err) = match p.decode(bus) {
        Ok(v) => (v, None),
        Err(e) => (Value::Null, Some(e)),
    };
    let passed = got["checks_passed"].as_u64().unwrap_or(0);
    let failed = got["checks_failed"].as_u64().unwrap_or(0);
    let mut m = json!({"messages": got["messages"].as_array().cloned().unwrap_or_default(),
                       "checks_passed": passed, "checks_failed": failed, "score": score(passed, failed)});
    if let Some(e) = err {
        m["error"] = json!(e);
    }
    m
}

/// A reading at t raised by a child of score s, weighed by w (Python's `_upper._support`).
pub fn support(t: f64, s: f64, w: f64) -> f64 {
    crate::upper::support(t, s, w)
}

/// A UART claim's line as the pair reads it (Python's `_upper._bytes_node`): None where it is no UART with bytes.
fn uart_line(c: &Value, rate: Option<f64>) -> R<Option<crate::duplex::Line>> {
    let b = c.pointer("/layers/bytes").filter(|b| truthy(b));
    let (Some(b), Some(rate), Some("uart")) = (b, rate, c["protocol"].as_str()) else {
        return Ok(None);
    };
    let p = c.get("params").filter(|p| truthy(p)).cloned().unwrap_or(json!({}));
    // (Python fails a request with a UART without its baud or its data line: such a line is no pair here)
    let Some(baud) = p.get("baud").and_then(|v| v.as_f64()) else {
        return Ok(None);
    };
    let l = p.get("L").filter(|v| truthy(v)).and_then(|v| v.as_f64());
    let values = fromhex(b.get("hex").and_then(|h| h.as_str()).ok_or("KeyError: 'hex'")?)?;
    let starts: Vec<i64> = b
        .get("s")
        .and_then(|s| s.as_array())
        .ok_or("KeyError: 's'")?
        .iter()
        .map(|x| x.as_i64().unwrap_or(0))
        .collect();
    let Some(pin) = c.pointer("/roles/data") else {
        return Ok(None);
    };
    Ok(Some(crate::duplex::Line {
        pin: py_str(pin),
        baud,
        l: p.get("L").and_then(|v| v.as_f64()),
        values,
        starts,
        char_samples: rate / baud * l.unwrap_or(10.0),
    }))
}

/// The tables of a request read: name -> protocol in order, and each one's name or why it is not.
fn read_tables(tables: &[Value]) -> (Vec<Declared>, Vec<Value>) {
    let (mut protos, mut said): (Vec<Declared>, Vec<Value>) = (vec![], vec![]);
    for t in tables {
        let path = t.get("path").map_or("?".into(), py_str);
        let text = t.get("text").map_or(String::new(), py_str);
        let got = Declared::parse(&text, &path).and_then(|p| match protos.iter().find(|q| q.name == p.name) {
            Some(q) => Err(format!("{path}: {} is declared twice ({})", p.name, q.path)),
            None => Ok(p),
        });
        match got {
            Ok(p) => {
                said.push(json!({"path": path, "name": p.name}));
                protos.push(p);
            }
            Err(e) => said.push(json!({"path": path, "error": e})),
        }
    }
    (protos, said)
}

fn run_checked(request: &Value) -> R<Value> {
    if request.get("format").and_then(|f| f.as_str()) != Some(REQUEST) {
        return Err(format!("not a {REQUEST} request"));
    }
    let empty = vec![];
    let tables = request.get("tables").and_then(|t| t.as_array()).unwrap_or(&empty);
    let (protos, said) = read_tables(tables);
    let claims = request.get("claims").and_then(|c| c.as_array()).unwrap_or(&empty);
    let rate = request.get("tick_hz").and_then(|r| r.as_f64());
    let mut scores: Vec<f64> = claims.iter().map(|c| c["score"].as_f64().unwrap_or(0.0)).collect();
    // each bus: the tables that ride on it (Python's _upper._protocols)
    let mut users: Vec<Map<String, Value>> = vec![];
    let mut own: Vec<Vec<f64>> = vec![];
    for c in claims {
        let proto = c["protocol"].as_str().unwrap_or("");
        let mut u = Map::new();
        let mut s = vec![];
        if proto != PAIR {
            let mut bus = Map::new();
            bus.insert("roles".into(), c.get("roles").cloned().unwrap_or(json!({})));
            bus.insert("tick_hz".into(), rate.map_or(Value::Null, |r| json!(r)));
            if let Some(l) = c.get("layers").and_then(|l| l.as_object()) {
                bus.extend(l.clone());
            }
            for p in protos.iter().filter(|p| p.over.iter().any(|b| b == proto)) {
                let m = finding(p, &bus);
                let sc = m["score"].as_f64().unwrap_or(0.0);
                s.push(sc);
                if sc >= SHOWN {
                    // shown: a layer the next table reads beside the bus's (as Python's up.layers)
                    bus.insert(
                        p.name.clone(),
                        json!({"messages": m["messages"], "checks_passed": m["checks_passed"],
                               "checks_failed": m["checks_failed"]}),
                    );
                }
                u.insert(p.name.clone(), m);
            }
        }
        users.push(u);
        own.push(s);
    }
    // the UART pairs (Python's _upper.pairs): the tables on a pair, their support to both lines
    let mut relations = vec![];
    let pair_tables: Vec<&Declared> = protos.iter().filter(|p| p.over.iter().any(|b| b == PAIR)).collect();
    let mut lines = vec![];
    for (i, c) in claims.iter().enumerate().filter(|_| !pair_tables.is_empty()) {
        if let Some(l) = uart_line(c, rate)?
            && c["score"].as_f64().unwrap_or(0.0) > 0.3
        {
            lines.push((i, l));
        }
    }
    for i in 0..lines.len() {
        for j in i + 1..lines.len() {
            let ((ia, a), (ib, b)) = (&lines[i], &lines[j]);
            if a.pin == b.pin {
                continue;
            }
            let Some((msgs, m)) = crate::duplex::pair(a, b) else {
                continue;
            };
            if m < 0.4 || pair_tables.is_empty() {
                continue;
            }
            let bus = pair_bus(&a.pin, &b.pin, &msgs);
            for p in &pair_tables {
                let f = finding(p, &bus);
                let sc = f["score"].as_f64().unwrap_or(0.0);
                for k in [*ia, *ib] {
                    scores[k] = support(scores[k], sc, m);
                }
                relations.push(json!({"protocol": p.name, "roles": {"a": a.pin, "b": b.pin},
                                      "score": (sc * 1e4).round() / 1e4, "messages": f["messages"], "user": true,
                                      "checks_passed": f["checks_passed"], "checks_failed": f["checks_failed"]}));
            }
        }
    }
    // each bus's own tables last (Python's _upper.finish)
    for (k, s) in own.iter().enumerate() {
        for &x in s {
            scores[k] = support(scores[k], x, scores[k]);
        }
    }
    Ok(json!({"tables": said, "claims": users, "relations": relations, "scores": scores}))
}

/// A UART pair's bus as a table reads it (Python's `duplex.pair_bus`): its lines a and b, their messages in time.
fn pair_bus(a: &str, b: &str, msgs: &[crate::duplex::Message]) -> Map<String, Value> {
    let mut bus = Map::new();
    bus.insert("roles".into(), json!({"a": a, "b": b}));
    bus.insert("tick_hz".into(), Value::Null);
    bus.insert(
        "messages".into(),
        Value::Array(
            msgs.iter()
                .map(|x| {
                    json!({"pin": x.pin, "s": x.t0, "e": x.t1, "hex": hex(&x.data),
                           "text": x.data.iter().map(|&b| b as char).collect::<String>()})
                })
                .collect(),
        ),
    );
    bus
}

/// One table's finding on the bus a test names (Python's `verify.check_protocol`): the table `name`'s messages,
/// checks passed and failed, score (and error) on one reading (`reading_bus`: `run` over it, the tables before it
/// read as they are), or on two UART readings as a pair (`PAIR`, a and b: each line's messages, the two in time,
/// whatever the pairing's own score, the table alone: Python's `_pair_protocol`). An empty finding where the table
/// does not ride on the bus; Err: no table of that name, or why the request was not answered.
pub fn finding_of(tables: &[Value], name: &str, buses: &[Value], rate: f64) -> R<Value> {
    if let [a, b] = buses {
        let (protos, _) = read_tables(tables);
        let p = protos
            .iter()
            .find(|p| p.name == name)
            .ok_or_else(|| format!("no protocol named {name}"))?;
        let mut msgs = vec![];
        for c in [a, b] {
            if let Some(l) = uart_line(c, Some(rate))? {
                msgs.extend(crate::duplex::messages(&l));
            }
        }
        msgs.sort_by_key(|m| m.t0);
        let pin = |c: &Value| c.pointer("/roles/data").map_or(String::new(), py_str);
        return Ok(finding(p, &pair_bus(&pin(a), &pin(b), &msgs)));
    }
    let a = run(&json!({"format": REQUEST, "tables": tables, "tick_hz": rate, "claims": buses}));
    if let Some(e) = a.get("error") {
        return Err(py_str(e));
    }
    Ok(a["claims"][0].get(name).cloned().unwrap_or(json!({})))
}

/// A request answered (the module's doc): every table read, each run on the buses it rides on.
pub fn run(request: &Value) -> Value {
    run_checked(request).unwrap_or_else(|e| json!({ "error": e }))
}

/// The hints' key of the protocol tables a caller runs after the engine (`[{"path", "text"}]`: a definitions
/// directory's `protocols/*.toml`, those written in the apps); taken out before the engine reads the hints.
pub const HINTS_KEY: &str = "protocol_tables";

/// The protocol tables a caller put in the hints, taken out of them (none: the hints as they were).
pub fn take_tables(hints: &mut Value) -> Vec<Value> {
    match hints.as_object_mut().and_then(|m| m.remove(HINTS_KEY)) {
        Some(Value::Array(a)) => a,
        _ => vec![],
    }
}

/// The layers a table reads of a bus (the lowest ones the analysis exports).
pub const LOW: [&str; 5] = ["bytes", "transfers", "transactions", "frames", "packets"];

/// The bus a claim is as a request gives it (its protocol, roles, params, score and its lowest layers), None for a
/// target of a bus of several (it shares another's lines) or one no table rides on (`pair`: a UART for a pair).
fn claim_bus(c: &crate::Claim, overs: &[String], pair: bool) -> Option<Value> {
    if c.bus.is_some() || !(overs.contains(&c.protocol) || (pair && c.protocol == "uart")) {
        return None;
    }
    // (from the score as the upper stage left it, before rounding: Python's goes on from there too)
    reading_bus(&c.protocol, &c.roles, &c.params, c.total, &c.layers)
}

/// A reading as a request's bus takes it: its protocol, roles, params, score and its lowest layers (`LOW`).
pub fn reading_bus(
    protocol: &str,
    roles: &std::collections::BTreeMap<String, String>,
    params: &Map<String, Value>,
    score: f64,
    layers: &serde_json::value::RawValue,
) -> Option<Value> {
    type Raw = std::collections::BTreeMap<String, Box<serde_json::value::RawValue>>;
    let all: Map<String, Value> = serde_json::from_str::<Raw>(layers.get())
        .ok()?
        .into_iter()
        .filter(|(k, _)| LOW.contains(&k.as_str()))
        .filter_map(|(k, v)| Some((k, serde_json::from_str(v.get()).ok()?)))
        .collect();
    Some(json!({"protocol": protocol, "roles": roles, "params": params, "score": score, "layers": all}))
}

/// The protocol tables run on the engine's claims after its upper stage (as Python's upper stage runs a definitions
/// directory's on the readings: `wireskein --definitions DIR analyze`): each table that holds on a bus a layer of
/// it by its name (`{"messages", "checks_passed", "checks_failed"}`, after the bus's own), the bus's score raised by
/// them (`run`'s scores), its margin as much and its verdict made again (never lowered: Python's rule over the core's
/// readings), and a table on a UART pair a relation beside the others. -> the answer (each table's name or why it
/// was not read), or why none was run.
pub fn on_claims(claims: &mut [crate::Claim], relations: &mut Vec<Value>, tables: &[Value], rate: f64) -> Value {
    if tables.is_empty() {
        return json!({"tables": []});
    }
    let overs: Vec<String> = tables
        .iter()
        .filter_map(|t| {
            let text = t.get("text").and_then(|x| x.as_str())?;
            Declared::parse(text, "").ok().map(|d| d.over)
        })
        .flatten()
        .collect();
    let pair = overs.iter().any(|b| b == PAIR);
    let given: Vec<(usize, Value)> = claims
        .iter()
        .enumerate()
        .filter_map(|(i, c)| claim_bus(c, &overs, pair).map(|b| (i, b)))
        .collect();
    let req = json!({"format": REQUEST, "tables": tables, "tick_hz": rate,
                     "claims": given.iter().map(|(_, b)| b).collect::<Vec<_>>()});
    let a = run(&req);
    if a.get("error").is_some() {
        return a;
    }
    let read = tables_read(tables);
    let names: Vec<String> = a["tables"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| t.get("name").and_then(|n| n.as_str()).map(String::from))
        .collect();
    for (k, (i, _)) in given.iter().enumerate() {
        let c = &mut claims[*i];
        // the layers of the tables that show, in the tables' order
        let users = &a["claims"][k];
        let mut extra = vec![];
        for n in &names {
            if let Some(m) = users.get(n)
                && m["score"].as_f64().unwrap_or(0.0) >= SHOWN
            {
                let found = json!({"messages": m["messages"], "checks_passed": m["checks_passed"],
                                   "checks_failed": m["checks_failed"]});
                extra.push((n.clone(), found_text(&read, n, &found)));
            }
        }
        if !extra.is_empty() {
            c.layers = crate::upper::with_layer_texts(&c.layers, extra);
        }
        if c.protocol == "uart"
            && let Some(b) = crate::upper::bytes_support(c, rate)
        {
            // the figure Python's stage tells beside a UART's reading (`_upper._bytes_upper`)
            c.evidence.insert("_support".into(), json!(b));
        }
        if let Some(s) = a["scores"].get(k).and_then(|v| v.as_f64()) {
            // (the score and the margin as written are the same distance apart as before rounding)
            let d = s - c.score;
            if d > 0.0 {
                c.total = s;
                let margin = c.margin + d;
                c.score = (s * 1e4).round() / 1e4;
                c.margin = (margin * 1e4).round() / 1e4;
                let rank = |v: &str| ["ambiguous", "likely", "confirmed"].iter().position(|x| *x == v);
                let now = crate::verdict(s, margin, false);
                if rank(now) > rank(&c.verdict) && c.verdict != crate::named::NAMED {
                    c.verdict = now.into();
                }
            }
        }
    }
    // the tables on a UART pair that show, as the analysis format has them (Python's export: no "user")
    for r in a["relations"].as_array().into_iter().flatten() {
        if r["score"].as_f64().unwrap_or(0.0) >= SHOWN {
            let mut r = r.clone();
            if let Some(m) = r.as_object_mut() {
                m.remove("user");
            }
            relations.push(r);
        }
    }
    // the relations pair by pair, as Python's `_upper.pairs` makes them (every two UART claims in the claims' order,
    // a pair's SCPI before its tables): the engine's SCPI ones were made before the tables'
    let at = |pin: &str| {
        claims
            .iter()
            .position(|c| c.protocol == "uart" && c.roles.get("data").is_some_and(|p| p == pin))
            .unwrap_or(usize::MAX)
    };
    let pair = |r: &Value| -> (usize, usize) {
        let mut k: Vec<usize> = r["roles"]
            .as_object()
            .map(|m| m.values().filter_map(|p| p.as_str()).map(at).collect())
            .unwrap_or_default();
        k.sort();
        match k[..] {
            [i, j] => (i, j),
            _ => (usize::MAX, usize::MAX),
        }
    };
    relations.sort_by_key(pair);
    json!({"tables": a["tables"]})
}

impl Declared {
    /// A message's keys in the order Python's `_declared` makes them (serde_json's maps sort them): frames `s`, the
    /// fields shown, what is added (`line`), `level`, `text`; lines `s`, `e`, then a command's groups, `status`,
    /// `text`, its answer's groups, `level` (an event's or a stray answer's groups, `text`, `level`). Any other after.
    fn key_order(&self, m: &Map<String, Value>) -> Vec<String> {
        let names = |r: &Regex| -> Vec<String> { r.capture_names().flatten().map(String::from).collect() };
        let mut order: Vec<String> = vec!["s".into()];
        if let Some(f) = &self.frames {
            order.extend(f.show.iter().map(|k| k.trim_start_matches('@').to_string()));
            order.extend(["line", "level", "text"].map(String::from));
        } else if let Some(l) = &self.lines {
            order.push("e".into());
            if m.contains_key("status") {
                order.extend(names(&l.command));
                order.extend(["status", "text"].map(String::from));
                order.extend(names(&l.answer));
            } else if m.get("level").and_then(|v| v.as_str()) == Some("error") {
                order.extend(names(&l.answer));
                order.push("text".into());
            } else {
                order.extend(l.event.as_ref().map(names).unwrap_or_default());
                order.push("text".into());
            }
            order.push("level".into());
        }
        let mut out: Vec<String> = vec![];
        for k in order {
            if m.contains_key(&k) && !out.contains(&k) {
                out.push(k);
            }
        }
        let rest: Vec<String> = m.keys().filter(|k| !out.contains(k)).cloned().collect();
        out.extend(rest);
        out
    }

    /// What it found (`{"messages", "checks_passed", "checks_failed"}`, a relation's `protocol`, `roles` and `score`
    /// before them) written as JSON in Python's order (`key_order`).
    pub fn found_text(&self, found: &Value) -> String {
        let s = |v: &Value| serde_json::to_string(v).unwrap();
        let msg = |m: &Value| match m.as_object() {
            Some(o) => {
                let kv: Vec<String> = self
                    .key_order(o)
                    .iter()
                    .map(|k| format!("{}:{}", s(&json!(k)), s(&o[k])))
                    .collect();
                format!("{{{}}}", kv.join(","))
            }
            None => s(m),
        };
        let mut kv: Vec<String> = vec![];
        for k in ["protocol", "roles", "score"] {
            if let Some(v) = found.get(k) {
                kv.push(format!("{}:{}", s(&json!(k)), s(v)));
            }
        }
        let msgs: Vec<String> = found["messages"].as_array().into_iter().flatten().map(msg).collect();
        kv.push(format!("\"messages\":[{}]", msgs.join(",")));
        for k in ["checks_passed", "checks_failed"] {
            kv.push(format!("{}:{}", s(&json!(k)), s(&found[k])));
        }
        if let Some(o) = found.as_object() {
            for (k, v) in o {
                if ![
                    "protocol",
                    "roles",
                    "score",
                    "messages",
                    "checks_passed",
                    "checks_failed",
                ]
                .contains(&k.as_str())
                {
                    kv.push(format!("{}:{}", s(&json!(k)), s(v)));
                }
            }
        }
        format!("{{{}}}", kv.join(","))
    }
}

/// The tables given (`{"path", "text"}`) read, those that read (`on_claims`' and decode's: `found_text`).
pub fn tables_read(tables: &[Value]) -> Vec<Declared> {
    tables
        .iter()
        .filter_map(|t| {
            let text = t.get("text").and_then(|x| x.as_str())?;
            let at = t.get("path").and_then(|x| x.as_str()).unwrap_or("");
            Declared::parse(text, at).ok()
        })
        .collect()
}

/// What the table of that name found written as Python writes it (`Declared::found_text`); serde_json's when none
/// of the tables has the name.
pub fn found_text(tables: &[Declared], name: &str, found: &Value) -> String {
    match tables.iter().find(|d| d.name == name) {
        Some(d) => d.found_text(found),
        None => serde_json::to_string(found).unwrap(),
    }
}

/// A layer of a protocol of one's own (`on_claims`: its name `owner.name`, its messages and the checks they passed
/// and failed).
pub fn is_user_layer(name: &str, v: &Value) -> bool {
    owner_name(name) && v.get("messages").is_some_and(|m| m.is_array()) && v.get("checks_passed").is_some()
}

/// The layer of a bus's final reading among its layers when a protocol of one's own holds on it: the one whose
/// checks held best (Python's `_upper.final_user`; the first of equals).
pub fn final_user<'a>(layers: impl IntoIterator<Item = (&'a String, &'a Value)>) -> Option<&'a String> {
    let mut best: Option<(&String, f64)> = None;
    for (k, v) in layers {
        if !is_user_layer(k, v) {
            continue;
        }
        let s = score(
            v["checks_passed"].as_u64().unwrap_or(0),
            v["checks_failed"].as_u64().unwrap_or(0),
        );
        if s >= SHOWN && best.is_none_or(|(_, b)| s > b) {
            best = Some((k, s));
        }
    }
    best.map(|(k, _)| k)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crcs_as_their_catalogue() {
        // the check value of "123456789" of each (the CRC catalogue's)
        let d = b"123456789";
        let want = [0xF4, 0xA1, 0x4B, 0x4B37, 0x29B1, 0x31C3, 0x2189, 0xCBF4_3926];
        for (c, w) in CRC.iter().zip(want) {
            let (_, width, poly, init, ri, ro, xo) = *c;
            let got = crc(d, width as i128, poly as i128, init as i128, ri, ro, xo as i128).unwrap();
            assert_eq!(got, w, "{}", c.0);
        }
    }

    #[test]
    fn formats_as_pythons() {
        let v = |n: i64| json!(n);
        for (val, spec, want) in [
            (v(165), "#x", "0xa5"),
            (v(5), "02x", "05"),
            (v(5), "#04x", "0x05"),
            (v(-5), "d", "-5"),
            (v(1234567), ",", "1,234,567"),
            (v(255), "X", "FF"),
            (v(5), ">4", "   5"),
            (v(5), "<4", "5   "),
            (v(5), "^5", "  5  "),
            (v(5), "+d", "+5"),
            (v(10), "b", "1010"),
            (json!("ab"), ">4", "  ab"),
            (json!("abc"), ".2", "ab"),
            (json!(true), "d", "1"),
            (json!(1.5), ".2f", "1.50"),
            (json!(0.25), ".0%", "25%"),
        ] {
            assert_eq!(py_format(&val, spec).unwrap(), want, "{val} {spec}");
        }
        assert!(py_format(&json!("x"), "x").unwrap_err().contains("Unknown format code"));
        assert!(py_format(&Value::Null, "x").unwrap_err().contains("NoneType"));
        let m: Vals = serde_json::from_value(json!({"id": 0x12, "seq": 3, "r": "", "w": ["a", "b"], "n": null,
                                                    "f": 2.0}))
        .unwrap();
        assert_eq!(
            text("{@id:#x} #{seq} {r|-} {w} {n} {f} {zz|none} {x}", &m).unwrap(),
            "0x12 #3 - ['a', 'b'] None 2.0 none "
        );
        assert_eq!(py_float(1e16), "1e+16");
        assert_eq!(py_float(1.5e-7), "1.5e-07");
        assert_eq!(py_float(0.1), "0.1");
    }

    fn link() -> Declared {
        Declared::parse(include_str!("../../../examples/protocols/demo_link.toml"), "link.toml").unwrap()
    }

    fn frame(seq: u8, cmd: u8, payload: &[u8]) -> Vec<u8> {
        let mut body = vec![payload.len() as u8, seq, cmd];
        body.extend(payload);
        let c = crc(&body, 8, 7, 0, false, false, 0).unwrap() as u8;
        let mut f = vec![0xA5];
        f.extend(body);
        f.push(c);
        f
    }

    #[test]
    fn frames_found_in_a_stream_and_a_bad_one_failed() {
        let mut data = vec![0x00, 0x11];
        data.extend(frame(1, 0x82, &[0xDE, 0xAD]));
        let mut bad = frame(2, 0x03, &[]);
        *bad.last_mut().unwrap() ^= 1;
        data.extend(&bad);
        data.extend(frame(3, 0x04, &[]));
        let s: Vec<i64> = (0..data.len() as i64).map(|i| 100 * i).collect();
        let bus: Map<String, Value> = serde_json::from_value(json!({"bytes": {"hex": hex(&data), "s": s}})).unwrap();
        let got = link().decode(&bus).unwrap();
        assert_eq!(
            (got["checks_passed"].as_u64(), got["checks_failed"].as_u64()),
            (Some(2), Some(1))
        );
        let m = got["messages"].as_array().unwrap();
        assert_eq!(m.len(), 2);
        assert_eq!(
            m[0],
            json!({"s": 200, "seq": 1, "cmd": 2, "reply": true, "payload": "dead"})
        );
        assert_eq!(m[1]["seq"], 3);
    }

    #[test]
    fn tables_refused_with_why() {
        let t = include_str!("../../../examples/protocols/demo_link.toml");
        for (text, why) in [
            (t.replace("\"crc8\"", "\"crc9\""), "check kind 'crc9'"),
            (t.replace("of = \"cmd\"", "of = \"nope\""), "is of 'nope'"),
            (t.replace("size = \"len\"", "size = \"later\""), "size is a number"),
            (t.replace("examples.demo_link", "Link"), "owner.name"),
            (t.replace("\"spi\"", "\"usb\""), "over names buses"),
            (
                t.replace("[frame]", "[lines]\ncommand = 'x'\nanswer = 'y'\n[frame]"),
                "one of",
            ),
            (
                t.replace("[frame]", "[lines]\ncommand = 'x'\nanswer = 'y'\n[x]"),
                "rides on uart_pair",
            ),
            (t.replace("format = ", "f = "), "format must be"),
            ("format = ".into(), "TOMLDecodeError"),
        ] {
            let e = Declared::parse(&text, "x.toml").err().unwrap();
            assert!(e.contains(why), "{e} / {why}");
        }
        let cmd = include_str!("../../../examples/protocols/demo_cmd.toml");
        let e = Declared::parse(&cmd.replace("(?P<seq>", "(?=x)(?P<seq>"), "c.toml")
            .err()
            .unwrap();
        assert!(e.contains("[lines] command"), "{e}");
    }

    #[test]
    fn a_pair_of_lines_answered_and_not() {
        let cmd = Declared::parse(include_str!("../../../examples/protocols/demo_cmd.toml"), "cmd.toml").unwrap();
        let msg = |pin: &str, s: i64, t: &str| json!({"pin": pin, "s": s, "e": s + 10 * t.len() as i64, "text": t});
        let bus: Map<String, Value> = serde_json::from_value(json!({"messages": [
            msg("TX", 0, "#01 PING\r\n"), msg("RX", 200, "#01 OK\r\n"),
            msg("TX", 400, "#02 READ A B\r\n"), msg("RX", 600, "!BUTTON 1\r\n"),
            msg("RX", 700, "#02 ERR 3\r\n"), msg("TX", 900, "#03 LED 1\r\n"),
            msg("TX", 1100, "#04 LED 0\r\n"), msg("RX", 1300, "#09 OK\r\n"),
        ]}))
        .unwrap();
        let got = cmd.decode(&bus).unwrap();
        let texts: Vec<&str> = got["messages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["text"].as_str().unwrap())
            .collect();
        assert_eq!(
            texts,
            [
                "#01 PING -> OK",
                "#02 READ A B -> ERR 3",
                "!BUTTON 1",
                "#03 LED 1 -> (no answer)",
                "#04 LED 0",
                "#09 OK (answers no command)"
            ]
        );
        assert_eq!(
            (got["checks_passed"].as_u64(), got["checks_failed"].as_u64()),
            (Some(2), Some(2))
        );
        let m = &got["messages"][1];
        assert_eq!(
            (m["level"].as_str(), m["args"].clone()),
            (Some("warn"), json!(["A", "B"]))
        );
        assert_eq!(m["values"], json!(["3"]));
    }

    #[test]
    fn a_request_answered_and_its_scores_raised() {
        let link = include_str!("../../../examples/protocols/demo_link.toml");
        let mut data = vec![];
        for k in 0..6 {
            data.extend(frame(k, 1, &[k]));
        }
        let s: Vec<i64> = (0..data.len() as i64).collect();
        let req = json!({"format": REQUEST, "tick_hz": 1e6, "tables": [
            {"path": "protocols/a.toml", "text": link}, {"path": "protocols/b.toml", "text": link},
            {"path": "protocols/c.toml", "text": "format = "}],
            "claims": [{"protocol": "uart", "roles": {"data": "D0"}, "params": {"baud": 115200}, "score": 0.5,
                        "layers": {"bytes": {"hex": hex(&data), "s": s}}},
                       {"protocol": "i2c", "roles": {}, "score": 0.9, "layers": {}}]});
        let a = run(&req);
        assert_eq!(
            a["tables"][0],
            json!({"path": "protocols/a.toml", "name": "examples.demo_link"})
        );
        assert!(a["tables"][1]["error"].as_str().unwrap().contains("declared twice"));
        assert!(a["tables"][2]["error"].is_string());
        let u = &a["claims"][0]["examples.demo_link"];
        assert_eq!(
            (u["checks_passed"].as_u64(), u["messages"].as_array().unwrap().len()),
            (Some(6), 6)
        );
        let sc = score(6, 0);
        assert!((u["score"].as_f64().unwrap() - sc).abs() < 1e-12);
        assert_eq!(a["claims"][1], json!({}));
        assert!((a["scores"][0].as_f64().unwrap() - support(0.5, sc, 0.5)).abs() < 1e-12);
        assert_eq!(a["scores"][1], 0.9);
        assert_eq!(
            run(&json!({"format": "x"})),
            json!({"error": "not a wireskein-tables/1 request"})
        );
    }
}
