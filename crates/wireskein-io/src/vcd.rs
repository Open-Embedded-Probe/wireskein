//! A Value Change Dump (Python's `_engine/vcdio.py`): its changes as logic lines. The tick: the `$comment wireskein
//! {...}` block's where WireSkein wrote it, else the greatest common divisor of the change times, and in a simulator's
//! (its times are exact, not samples) a part of it, by which no level is shorter than `FINE` ticks. 1-bit variables
//! are lines, a vector one line a bit (`NAME[k]`), x and z read as 0 (counted); `real` variables are analog channels
//! where the block gives their rate or their changes are evenly spaced (a sampled signal), else left out (named in
//! meta's `vcd_not_read`); every one is also named among the channels not read as logic.

use crate::sound::{pair, whole};
use crate::{Analog, Capture, Kind, Line, Part, fraction};
use serde_json::{Map, Value, json};

const MARK: &str = "wireskein ";
/// The widest vector read as lines, a line a bit (a wider one - a memory dumped whole - is named as not read).
const WIDTH_MAX: usize = 4096;
/// The ticks in the shortest level of a simulator's VCD: its divisor alone may be a whole bit, read as one sample.
const FINE: i128 = 10;
/// Words of a simulator's `$version` (one that names itself otherwise is known by its scopes and kinds).
const SIMULATORS: [&str; 12] = [
    "icarus", "verilat", "verilog", "ghdl", "modelsim", "questa", "vivado", "xcelium", "hardcaml", "myhdl", "wokwi",
    "simulat",
];

/// Femtoseconds a timescale unit.
fn unit_fs(u: &str) -> Option<i128> {
    Some(match u {
        "s" => 1_000_000_000_000_000,
        "ms" => 1_000_000_000_000,
        "us" => 1_000_000_000,
        "ns" => 1_000_000,
        "ps" => 1_000,
        "fs" => 1,
        _ => return None,
    })
}

fn gcd(a: i128, b: i128) -> i128 {
    if b == 0 { a.abs() } else { gcd(b, a % b) }
}

/// The text between `$kw` and its `$end`, for each one in `head`.
fn blocks<'a>(head: &'a str, kw: &str) -> Vec<&'a str> {
    let mut out = vec![];
    let mut rest = head;
    let key = format!("${kw}");
    while let Some(i) = rest.find(&key) {
        let after = &rest[i + key.len()..];
        if after.starts_with(|c: char| c.is_alphanumeric() || c == '_') {
            rest = after;
            continue;
        }
        let Some(j) = after.find("$end") else { break };
        out.push(&after[..j]);
        rest = &after[j + 4..];
    }
    out
}

/// A variable a VCD declares.
struct Var<'a> {
    id: &'a str,
    kind: &'a str,
    width: usize,
    name: String,
    /// the scopes it is in, the outermost first
    scope: Vec<&'a str>,
    /// a vector's range as written, [first, last] (`[7:0]`: (7, 0); none: `width - 1` down to 0)
    range: (i64, i64),
}

impl Var<'_> {
    /// The name of a vector's bit `b` from the right.
    fn bit(&self, b: usize) -> String {
        let (first, last) = self.range;
        let k = if first >= last {
            last + b as i64
        } else {
            last - b as i64
        };
        format!("{}[{k}]", self.name)
    }
}

/// The variables in order (the same id under another name: the first kept). Those of one name in several scopes are
/// told apart by their scopes, from where these part (`clk` and `dut.clk`), where these do. And whether they are a
/// design's, not an instrument's lines: in scopes in one another, or of a kind other than wire and real.
fn variables(head: &str) -> Result<(Vec<Var<'_>>, bool), String> {
    let mut vars: Vec<Var> = vec![];
    let mut design = false;
    let mut ids = std::collections::HashSet::new();
    let mut scope: Vec<&str> = vec![];
    let mut rest = head;
    while let Some(i) = rest.find('$') {
        rest = &rest[i + 1..];
        let k = rest
            .find(|c: char| !c.is_alphanumeric() && c != '_')
            .unwrap_or(rest.len());
        let kw = &rest[..k];
        if !matches!(kw, "scope" | "upscope" | "var" | "comment") {
            continue;
        }
        let Some(j) = rest[k..].find("$end") else { break };
        let w: Vec<&str> = rest[k..k + j].split_whitespace().collect();
        rest = &rest[k + j + 4..];
        design |= kw == "var" && w.len() >= 4 && (scope.len() > 1 || !matches!(w[0], "wire" | "real"));
        match kw {
            "scope" => scope.push(w.get(1).copied().unwrap_or("")),
            "upscope" => _ = scope.pop(),
            "var" if w.len() >= 4 && ids.insert(w[2]) => {
                let width = match w[1].bytes().all(|c| c.is_ascii_digit()) {
                    true => w[1].parse().unwrap_or(usize::MAX), // (past any: named as not read)
                    false => return Err(format!("{}: a width of {:?}", w[3], w[1])),
                };
                // NAME[7:0] or NAME [7:0]; a bit of a vector declared alone: NAME[3], NAME [3]
                let whole = w[3..].concat();
                let at = whole.find('[').filter(|_| whole.ends_with(']')).unwrap_or(whole.len());
                let range = (whole[at..].trim_matches(['[', ']']).split_once(':'))
                    .and_then(|(a, b)| Some((a.parse::<i64>().ok()?, b.parse::<i64>().ok()?)))
                    .filter(|&(a, b)| a.abs_diff(b).checked_add(1) == Some(width as u64));
                vars.push(Var {
                    id: w[2],
                    kind: w[0],
                    width,
                    name: match (width, range) {
                        (1, Some((k, _))) => format!("{}[{k}]", &whole[..at]),
                        (1, None) => whole,
                        _ if w[0] == "real" => whole,
                        _ => whole[..at].to_string(),
                    },
                    scope: scope.clone(),
                    range: range.unwrap_or((width as i64 - 1, 0)),
                });
            }
            _ => {}
        }
    }
    let mut of: std::collections::HashMap<String, Vec<usize>> = std::collections::HashMap::new();
    for (i, v) in vars.iter().enumerate() {
        of.entry(v.name.clone()).or_default().push(i);
    }
    for same in of.values().filter(|v| v.len() > 1) {
        let first = vars[same[0]].scope.clone();
        let shared = (0..first.len())
            .take_while(|&k| same.iter().all(|&i| vars[i].scope.get(k) == Some(&first[k])))
            .count();
        for &i in same {
            let v = &mut vars[i];
            v.name = [&v.scope[shared..], &[v.name.as_str()]].concat().join(".");
        }
    }
    Ok((vars, design))
}

/// A VCD read.
pub fn read(text: &str) -> Result<Capture, String> {
    let Some(at) = text.find("$enddefinitions") else {
        return Err("no $enddefinitions: not a VCD".into());
    };
    let (head, body) = (&text[..at], &text[at + "$enddefinitions".len()..]);
    let mut extra = Value::Null;
    for c in blocks(head, "comment") {
        if let Some(j) = c.trim().strip_prefix(MARK) {
            extra = serde_json::from_str(j).unwrap_or(Value::Null);
        }
    }
    if extra["format"] != json!("wireskein-vcd-extra/1") {
        extra = Value::Null;
    }
    let mut unit: i128 = 1_000_000; // 1 ns
    if let Some(ts) = blocks(head, "timescale").first() {
        let t: String = ts.split_whitespace().collect();
        let k = t.find(|c: char| !c.is_ascii_digit()).unwrap_or(t.len());
        let (n, u) = t.split_at(k);
        // (the standard's are 1, 10 and 100)
        unit = (n.parse::<i128>().ok().filter(|n| (1..=1_000_000).contains(n)))
            .zip(unit_fs(u))
            .map(|(n, u)| n * u)
            .ok_or_else(|| format!("timescale {ts:?}"))?;
    }
    let (mut vars, design) = variables(head)?;
    crate::own_names(vars.iter_mut().map(|v| &mut v.name), &extra);
    crate::distinct(vars.iter_mut().map(|v| &mut v.name));
    let vars = vars;
    let index: std::collections::HashMap<&str, usize> = vars.iter().enumerate().map(|(i, v)| (v.id, i)).collect();
    let mut changes: Vec<Vec<(i128, String)>> = vec![vec![]; vars.len()];
    let mut t: i128 = 0;
    let words: Vec<&str> = body.split_whitespace().collect();
    let mut i = if words.first() == Some(&"$end") { 1 } else { 0 };
    while i < words.len() {
        let w = words[i];
        i += 1;
        let c = w.chars().next().unwrap();
        if c == '#' {
            t = (w[1..].parse().ok())
                .filter(|&to| to >= t && to <= i64::MAX as i128)
                .ok_or_else(|| format!("its time goes from {t} to {}", &w[1..]))?;
        } else if "01xXzZ".contains(c) && w.len() > 1 {
            if let Some(&k) = index.get(&w[1..]) {
                changes[k].push((t, c.to_string()));
            }
        } else if "bBrR".contains(c) && i < words.len() {
            let vid = words[i];
            i += 1;
            if let Some(&k) = index.get(vid) {
                changes[k].push((t, w[1..].to_string()));
            }
        }
    }
    let past = || "its times are past any a recording can have".to_string();
    // the tick: the extra's, else the gcd of the change times
    let (tick_hz, per_tick_num, per_tick_den): ((i64, i64), i128, i128) = match pair(&extra["tick_hz"], "tick_hz")? {
        Some(hz) => {
            crate::sound::rate(hz, "the tick rate")?;
            let (n, d) = (hz.0 as i128, hz.1 as i128);
            // per tick (in units) = (1 / tick) / unit = d * 1e15 / (n * unit_fs)
            let (pn, pd) = (d * 1_000_000_000_000_000, n.checked_mul(unit).ok_or_else(past)?);
            let g = gcd(pn, pd).max(1);
            (hz, pn / g, pd / g)
        }
        None => {
            let g = changes.iter().flatten().fold(0i128, |a, &(x, _)| gcd(a, x)).max(1);
            // (a simulator's: k ticks in the divisor)
            let version = blocks(head, "version").concat().to_ascii_lowercase();
            let k = match design || SIMULATORS.iter().any(|s| version.contains(s)) {
                true => {
                    let gaps = changes.iter().flat_map(|c| c.windows(2).map(|w| w[1].0 - w[0].0));
                    let shortest = gaps.filter(|&d| d > 0).min().unwrap_or(FINE * g) / g;
                    (FINE + shortest - 1) / shortest
                }
                false => 1,
            };
            // tick = 1 / (g * unit fs / k)
            let (n, d) = (1_000_000_000_000_000 * k, g.checked_mul(unit).ok_or_else(past)?);
            let gg = gcd(n, d).max(1);
            let d = i64::try_from(d / gg).map_err(|_| past())?;
            let kk = gcd(g, k).max(1);
            (fraction((n / gg) as i64, d), g / kk, k / kk)
        }
    };
    let up = |x: i128| -> Result<i64, String> {
        (x.checked_mul(per_tick_den))
            .map(|x| x.div_euclid(per_tick_num) + (x.rem_euclid(per_tick_num) != 0) as i128)
            .filter(|&x| x < crate::sound::TICKS_MAX as i128)
            .map(|x| x as i64)
            .ok_or_else(past)
    };
    // the recording lasts past its last change, and to the last time written: one with no change after it says how long
    // the lines stayed so (sigrok's, a simulator's) - the stop bit of a last character
    // (every time is at most the last: in reach, so are they)
    let end = (up(changes.iter().flatten().map(|x| x.0).max().unwrap_or(0))? + 1).max(up(t)?);
    let to_tick = |x: i128| -> i64 {
        // x / per_tick, rounded (ties to even, as Python's round of a Fraction) where not whole
        let (num, den) = (x * per_tick_den, per_tick_num);
        let (q, r) = (num.div_euclid(den), num.rem_euclid(den));
        (if 2 * r > den || (2 * r == den && q % 2 != 0) {
            q + 1
        } else {
            q
        }) as i64
    };
    let ticks = whole(&extra["ticks"], "ticks")?.unwrap_or(end);
    let mut traces = vec![];
    let mut not_read = vec![];
    let mut xz = 0usize;
    let mut lines = vec![];
    let mut skipped = vec![];
    let mut logic = |name: String, seq: Vec<(i128, char)>, lines: &mut Vec<Line>| -> Result<(), String> {
        let lv: Vec<(i128, u8)> = seq
            .into_iter()
            .map(|(x, v)| {
                xz += !matches!(v, '0' | '1') as usize; // x, z (and VHDL's u, w, -)
                (x, (v == '1') as u8)
            })
            .collect();
        // (the last of those at time 0: what is dumped first, then what the first step makes of it)
        let initial = lv.iter().take_while(|x| x.0 == 0).last().map_or(0, |x| x.1);
        let (mut e, mut cur) = (vec![], initial);
        for (x, v) in lv.into_iter().skip_while(|x| x.0 == 0) {
            if v != cur {
                let t = to_tick(x);
                // (there and back at one time, as a simulator's steps of no time leave it: no change)
                match e.last() == Some(&t) {
                    true => _ = e.pop(),
                    false => e.push(t),
                }
                cur = v;
            }
        }
        let own = &extra["channels"][&name];
        let step = whole(&own["step"], &format!("{name}: its step"))?.unwrap_or(1);
        let phase = whole(&own["phase"], &format!("{name}: its phase"))?.unwrap_or(0);
        let acquisition = own["acquisition"].as_object().cloned().unwrap_or_default();
        lines.push(Line {
            name,
            initial,
            edges: e,
            step,
            phase,
            reduction: None,
            acquisition,
        });
        Ok(())
    };
    for (k, var) in vars.iter().enumerate() {
        let (width, name) = (var.width, &var.name);
        let seq = &changes[k];
        if var.kind == "real" {
            let info = &extra["analog"][name];
            let ts: Vec<i128> = seq.iter().map(|x| x.0).collect();
            let value = |x: &str| x.parse::<f64>().map_err(|_| format!("{name}: a value of {x:?}"));
            let vals = seq.iter().map(|x| value(&x.1)).collect::<Result<Vec<f64>, _>>()?;
            let spaced = ts.len() >= 2 && ts[1] > ts[0] && ts.windows(2).all(|w| w[1] - w[0] == ts[1] - ts[0]);
            // rate = 1 / (dt * unit), t0 = ts[0] / per_tick
            let even = || {
                let small = |n: i128, d: i128| {
                    let g = gcd(n, d).max(1);
                    Some(fraction(i64::try_from(n / g).ok()?, i64::try_from(d / g).ok()?))
                };
                let dt = (ts[1] - ts[0]).checked_mul(unit)?;
                Some((
                    small(1_000_000_000_000_000, dt)?,
                    small(ts[0] * per_tick_den, per_tick_num)?,
                ))
            };
            let terms = |k: &str| pair(&info[k], &format!("{name}: its {k}"));
            let (rate_hz, t0_ticks) = if info.is_object() {
                (
                    terms("rate_hz")?.ok_or_else(|| format!("{name}: no rate_hz"))?,
                    terms("t0_ticks")?.unwrap_or((0, 1)),
                )
            } else if let Some(e) = spaced.then(even).flatten() {
                e
            } else {
                let own = json!({"name": name, "encoding": "vcd real, not evenly spaced"});
                not_read.push(own.clone());
                skipped.push(own);
                continue;
            };
            let unit_v = if info.is_object() {
                info["unit"].as_str().unwrap_or("V")
            } else {
                "V"
            };
            // volts kept as float32 (raw values written without a conversion as they are)
            let values = if unit_v == "raw" {
                vals
            } else {
                vals.iter().map(|&v| v as f32 as f64).collect()
            };
            traces.push(Analog {
                name: name.clone(),
                encoding: "analog-f32".into(),
                rate_hz,
                t0_ticks,
                width: 16,
                value_bits: None,
                zero: None,
                scale_nv: None,
                unit: unit_v.into(),
                values,
                acquisition: info["acquisition"].as_object().cloned().unwrap_or_default(),
            });
            skipped.push(json!({"name": name, "encoding": "vcd real", "analog": true}));
        } else if width == 1 {
            logic(
                name.clone(),
                seq.iter().map(|(x, v)| (*x, v.chars().next().unwrap_or('0'))).collect(),
                &mut lines,
            )?;
        } else {
            if width > WIDTH_MAX {
                let encoding = format!("vcd vector of {width} bits");
                not_read.push(json!({"name": name, "encoding": encoding}));
                skipped.push(json!({"name": name, "encoding": encoding}));
                continue;
            }
            for b in 0..width {
                // bit b from the right; a value shorter than the vector goes on to the left as its first letter says
                // (0 or 1: with 0)
                let bits = (seq.iter())
                    .map(|(x, v)| {
                        let v = v.as_bytes();
                        let c = match (v.len().checked_sub(b + 1), v.first()) {
                            (Some(k), _) => v[k],
                            (None, None | Some(b'0' | b'1')) => b'0',
                            (None, Some(&c)) => c,
                        };
                        (*x, c as char)
                    })
                    .collect();
                logic(var.bit(b), bits, &mut lines)?;
            }
        }
    }
    let lost = crate::sr::lost_of(&extra);
    let mut meta: Map<String, Value> = extra["meta"].as_object().cloned().unwrap_or_default();
    if xz > 0 {
        meta.insert("vcd_x_or_z".into(), json!(xz));
    }
    if !not_read.is_empty() {
        meta.insert("vcd_not_read".into(), Value::Array(not_read));
    }
    crate::sound::sound(Capture {
        kind: Kind::Vcd,
        tick_hz,
        id: extra["id"].as_str().map(String::from),
        complete: lost.is_empty(),
        lost,
        layout: "timeline".into(),
        n_parts: 1,
        meta: meta.clone(),
        parts: vec![Part {
            part: 0,
            parts: None,
            ticks,
            tick0: Some(0),
            meta,
            lines,
            events: vec![],
            analog: traces,
            skipped,
        }],
    })
}
