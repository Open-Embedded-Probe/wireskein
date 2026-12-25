//! Recordings with something wrong in them, made from a seed: a sound file of each kind the readers take, then one to
//! three of its values, lines, bytes or entries changed, left out or put twice, as a tool with a mistake, a disk or a
//! download cut short would leave it. (Shared with the apps' test: crates/wireskein-view/tests/broken.rs.)

#![allow(dead_code)]

use serde_json::{Value, json};
use std::io::{Read, Write};

/// splitmix64.
pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        z ^ (z >> 31)
    }
    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    pub fn of<'a, T>(&mut self, xs: &'a [T]) -> &'a T {
        &xs[self.below(xs.len())]
    }
    pub fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }
}

pub fn zip_of(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut buf = std::io::Cursor::new(Vec::new());
    let mut z = zip::ZipWriter::new(&mut buf);
    for (name, data) in entries {
        // (a name twice is refused by the writer: left out)
        if z.start_file(name.as_str(), zip::write::SimpleFileOptions::default())
            .is_ok()
        {
            z.write_all(data).unwrap();
        }
    }
    z.finish().unwrap();
    buf.into_inner()
}

pub fn unzip(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    (0..z.len())
        .map(|i| {
            let mut f = z.by_index(i).unwrap();
            let mut data = vec![];
            f.read_to_end(&mut data).unwrap();
            (f.name().unwrap().to_string(), data)
        })
        .collect()
}

/// 9600 baud text on a line of 1 MHz ticks, from a tick on: the ticks it changes at.
fn uart(text: &str, from: i64) -> Vec<i64> {
    let (mut out, mut level, mut t) = (vec![], 1u8, from);
    for c in text.bytes() {
        let bits = std::iter::once(0).chain((0..8).map(|k| (c >> k) & 1)).chain([1]);
        for b in bits {
            if b != level {
                out.push(t);
                level = b;
            }
            t += 104;
        }
    }
    out
}

fn packed(level: u8, edges: &[i64], n: usize) -> Vec<u8> {
    let (mut out, mut lv, mut e) = (vec![0u8; n.div_ceil(8)], level, edges.iter().peekable());
    for i in 0..n {
        while e.next_if(|&&t| t == i as i64).is_some() {
            lv ^= 1;
        }
        out[i / 8] |= lv << (i % 8);
    }
    out
}

/// (quantum, level after, count) each, as an `events` channel keeps them.
fn events(ev: &[(i64, u8, u8)]) -> Vec<u8> {
    let (mut out, mut prev) = (vec![], -1i64);
    for &(k, lv, c) in ev {
        let mut gap = (k - prev - 1) as u64;
        loop {
            let b = (gap & 0x7F) as u8;
            gap >>= 7;
            out.push(if gap > 0 { b | 0x80 } else { b });
            if gap == 0 {
                break;
            }
        }
        out.push((lv << 7) | c);
        prev = k;
    }
    out
}

const TICKS: i64 = 20_000;

/// A WireSkein file with every encoding, over two parts that follow on or not, with what a viewer keeps in it.
fn wireskein(r: &mut Rng) -> Vec<(String, Vec<u8>)> {
    let (layout, gap) = *r.of(&[("timeline", 0), ("timeline", 500), ("segments", 0)]);
    let every = r.one_in(2);
    let mut files: Vec<(String, Vec<u8>)> = vec![];
    let mut parts = vec![];
    for k in 0..1 + r.below(2) {
        let tx = uart("Hello, wire\n", 300 + 50 * k as i64);
        let ev: Vec<(i64, u8, u8)> = tx.iter().enumerate().map(|(i, &t)| (t, (i % 2) as u8, 1)).collect();
        let slow: Vec<(i64, u8, u8)> = (1..40).map(|i| (i * 40, (i % 2) as u8, 1)).collect();
        let mut channels = vec![
            json!({"name": "TX", "encoding": "bits", "n": TICKS, "step": 1, "phase": 0, "file": format!("part/{k}/ch/0.bits")}),
            json!({"name": "RX", "encoding": "events", "events": ev.len(), "n": TICKS, "start_level": 1, "step": 1, "phase": 0,
                   "file": format!("part/{k}/ch/1.events")}),
        ];
        files.push((format!("part/{k}/ch/0.bits"), packed(1, &tx, TICKS as usize)));
        files.push((format!("part/{k}/ch/1.events"), events(&ev)));
        if every {
            channels.extend([
                json!({"name": "E4", "encoding": "events", "events": slow.len(), "n": TICKS / 4, "start_level": 0, "step": 4, "phase": 2,
                       "file": format!("part/{k}/ch/2.events")}),
                json!({"name": "H8", "encoding": "any_high", "n": TICKS / 8, "step": 8, "phase": 0, "file": format!("part/{k}/ch/3.any_high")}),
                json!({"name": "L16", "encoding": "change_latch", "n": 8, "step": 16, "phase": 0, "start_level": 0,
                       "file": format!("part/{k}/ch/4.change_latch")}),
                json!({"name": "A0", "encoding": "analog", "n": 400, "width": 16, "value_bits": 12, "rate_hz": [20000, 1],
                       "t0_ticks": [0, 1], "zero": 2048, "scale_nv": 800000, "unit": "V", "file": format!("part/{k}/ch/5.raw")}),
                json!({"name": "A1", "encoding": "analog-f32", "n": 400, "rate_hz": [20000, 1], "t0_ticks": [5, 2],
                       "unit": "V", "file": format!("part/{k}/ch/6.f32")}),
            ]);
            files.push((format!("part/{k}/ch/2.events"), events(&slow)));
            files.push((
                format!("part/{k}/ch/3.any_high"),
                packed(0, &[10, 20, 40, 41], TICKS as usize / 8),
            ));
            files.push((format!("part/{k}/ch/4.change_latch"), vec![0b0111_0000, 0b0010_1001]));
            files.push((
                format!("part/{k}/ch/5.raw"),
                (0..400u16)
                    .flat_map(|i| (i / 40 % 2 * 3000 + i % 7).to_le_bytes())
                    .collect(),
            ));
            files.push((
                format!("part/{k}/ch/6.f32"),
                (0..400)
                    .flat_map(|i| ((i as f32 / 20.0).sin() * 1.5).to_le_bytes())
                    .collect(),
            ));
        }
        parts.push(
            json!({"ticks": TICKS, "tick0": k as i64 * (TICKS + gap), "channels": channels,
                          "meta": {"start_ns": 1000, "trigger_tick": 300}}),
        );
    }
    let head = json!({"id": "00112233445566778899aabbccddeeff", "tick_hz": [1000000, 1], "layout": layout,
                      "complete": true, "parts": parts, "meta": {"source": "test"}});
    let text = |v: Value| serde_json::to_vec(&v).unwrap();
    let mut out = vec![
        ("wireskein.json".into(), br#"{"format": "wireskein/1"}"#.to_vec()),
        ("capture.json".into(), text(head)),
    ];
    out.extend(files);
    if r.one_in(2) {
        out.extend([
            ("notes/0001.json".into(), text(json!({"time": "2026-01-01T00:00:00+09:00", "content": "hi"}))),
            ("view/markers.json".into(), text(json!({"format": "wireskein-markers/1", "markers": [
                {"t": 500, "part": 0, "label": "here"}, {"t": 700, "end": 900, "part": 0, "label": "span", "color": "#ff0000"}]}))),
            ("view/layout.json".into(), text(json!({"format": "wireskein-view-layout/1", "layout": {
                "channels": [{"key": "TX", "label": "out", "color": [255, 0, 0, 255], "height": 1.0, "hidden": false, "analog": false},
                             {"key": "A0", "height": 2.0, "analog": true, "range": [-1.0, 4.0], "probe": 10.0}],
                "derived": [{"name": "A0_d", "from": "A0", "low": 0.5, "high": 1.5}],
                "math": [{"name": "M", "expr": "A0 - A1"}], "hidden_claims": [0], "radix": "Hex"}}))),
            ("view/analysis.json".into(), text(json!({"format": "wireskein-view-analysis/1", "ranges": {"0": [100, 9000]}}))),
            ("view/measures.json".into(), text(json!({"format": "wireskein-view-measures/1", "measures": {
                "lines": {"TX": {"limits": {"period": {"min": 1e-5, "max": 1e-3}}}},
                "buses": [{"Words": {"claim": 0, "layer": 0, "field": null}}], "claims": [{"claim": 0, "protocol": "uart", "lines": ["TX"]}]}}))),
            ("view/callouts.json".into(), text(json!({"format": "wireskein-view-callouts/1", "callouts": [
                {"part": 0, "line": "TX", "t": 600, "text": "start"}]}))),
        ]);
    }
    out
}

/// A sigrok session: as another tool writes it, or with WireSkein's own entry.
fn sr(r: &mut Rng) -> Vec<(String, Vec<u8>)> {
    let tx = uart("Hello, wire\n", 300);
    let (mut lv, mut e) = (1u8, tx.iter().peekable());
    let logic: Vec<u8> = (0..TICKS)
        .map(|i| {
            while e.next_if(|&&t| t == i).is_some() {
                lv ^= 1;
            }
            lv | ((i / 50 % 2) as u8) << 1
        })
        .collect();
    let mut out = vec![
        ("version".into(), b"2".to_vec()),
        (
            "metadata".into(),
            b"[global]\nsigrok version=0.5.2\n\n[device 1]\ncapturefile=logic-1\ntotal probes=2\nsamplerate=1 MHz\n\
            total analog=1\nprobe1=TX\nprobe2=CLK\nanalog3=A0\nunitsize=1\n"
                .to_vec(),
        ),
        ("logic-1-1".into(), logic[..12_000].to_vec()),
        ("logic-1-2".into(), logic[12_000..].to_vec()),
        (
            "analog-1-3-1".into(),
            (0..TICKS)
                .flat_map(|i| ((i / 1000 % 2) as f32 * 3.3).to_le_bytes())
                .collect(),
        ),
    ];
    if r.one_in(2) {
        let extra = json!({"format": "wireskein-sr-extra/1", "id": "00", "tick_hz": [1000000, 1],
            "channels": {"TX": {"step": 1, "phase": 0}, "CLK": {"step": 10, "phase": 5}},
            "analog": {"A0": {"rate_hz": [1000, 1], "t0_ticks": [0, 1], "n": 20, "width": 16, "zero": 0, "scale_nv": 100000,
                              "file": "wireskein/analog-0.raw"}}, "meta": {"source": "test"}});
        out.push(("wireskein/sr-extra.json".into(), serde_json::to_vec(&extra).unwrap()));
        out.push((
            "wireskein/analog-0.raw".into(),
            (0..20u16).flat_map(|i| (i % 2 * 30000).to_le_bytes()).collect(),
        ));
    }
    out
}

fn vcd(r: &mut Rng) -> String {
    let mut out = String::from("$date today $end\n$version sim $end\n");
    if r.one_in(2) {
        let extra = json!({"format": "wireskein-vcd-extra/1", "id": "00", "tick_hz": [1000000, 1], "ticks": TICKS,
            "channels": {"TX": {"step": 1, "phase": 0}}, "analog": {"A0": {"rate_hz": [1000, 1], "t0_ticks": [0, 1], "unit": "V"}}, "meta": {}});
        out += &format!("$comment wireskein {extra} $end\n");
    }
    out += "$timescale 1 us $end\n$scope module top $end\n$var wire 1 ! TX $end\n$var wire 1 \" CLK $end\n\
            $var reg 8 # DATA [7:0] $end\n$var real 64 $ A0 $end\n$upscope $end\n$enddefinitions $end\n#0\n$dumpvars\n1!\n0\"\nb0 #\nr0 $\n$end\n";
    let mut lv = 1;
    for (i, t) in uart("Hello, wire\n", 300).into_iter().enumerate() {
        lv ^= 1;
        out += &format!("#{t}\n{lv}!\n{}\"\n", i % 2);
        if i % 5 == 0 {
            out += &format!("b{:b} #\n", i * 7 % 256);
        }
    }
    for k in 13..20 {
        out += &format!("#{}\nr{}.5 $\nbx01z #\nx\"\n", k * 1000, k % 3);
    }
    out
}

fn csv(r: &mut Rng) -> String {
    let edges = uart("Hello, wire\n", 300);
    let mut lv = 1;
    let mut rows = vec![(0i64, 1)];
    for t in edges {
        lv ^= 1;
        rows.push((t, lv));
    }
    match r.below(4) {
        0 => {
            let mut out = "time_s,tick,TX,CLK\n".to_string();
            for (i, (t, v)) in rows.iter().enumerate() {
                out += &format!("{:.12},{t},{v},{}\n", *t as f64 * 1e-6, i % 2);
            }
            out
        }
        1 => {
            let mut out = "time_s,tick,TX,A0 (V)\n".to_string();
            for t in (0..3000).step_by(50) {
                out += &format!(
                    "{:.12},{t},{},{}\n",
                    t as f64 * 1e-6,
                    t / 100 % 2,
                    (t % 700) as f64 / 100.0
                );
            }
            out
        }
        2 => {
            let mut out = "Time [s],Channel 0,Channel 1\n".to_string();
            for (i, (t, v)) in rows.iter().enumerate() {
                out += &format!(
                    "{:.9},{v},{}\n",
                    *t as f64 * 1e-6,
                    if i < 3 { "X".into() } else { (i % 2).to_string() }
                );
            }
            out
        }
        _ => {
            let mut out = "; CSV, generated by a test\n; Sample rate: 1 MHz\nTime(s), D0, D1\n".to_string();
            for (i, (t, v)) in rows.iter().enumerate() {
                out += &format!("{:.9}, {v}, {}\n", *t as f64 * 1e-6, i % 2);
            }
            out
        }
    }
}

const NUMBERS: [&str; 24] = [
    "0",
    "-1",
    "1",
    "2",
    "3",
    "7",
    "8",
    "63",
    "64",
    "65",
    "255",
    "4096",
    "20001",
    "1000000",
    "4294967296",
    "9007199254740993",
    "9223372036854775807",
    "-9223372036854775808",
    "18446744073709551616",
    "340282366920938463463374607431768211456",
    "1e300",
    "-0.5",
    "nan",
    "1e-300",
];

/// A value of a JSON text changed, left out or put twice.
fn json_wrong(r: &mut Rng, data: &[u8]) -> Vec<u8> {
    let Ok(mut v) = serde_json::from_slice::<Value>(data) else {
        return bytes_wrong(r, data);
    };
    fn count(v: &Value) -> usize {
        1 + match v {
            Value::Array(a) => a.iter().map(count).sum(),
            Value::Object(o) => o.values().map(count).sum::<usize>(),
            _ => 0,
        }
    }
    fn at(v: &mut Value, k: &mut usize, f: &mut dyn FnMut(&mut Value)) -> bool {
        if *k == 0 {
            f(v);
            return true;
        }
        *k -= 1;
        match v {
            Value::Array(a) => a.iter_mut().any(|x| at(x, k, f)),
            Value::Object(o) => o.values_mut().any(|x| at(x, k, f)),
            _ => false,
        }
    }
    let mut k = 1 + r.below(count(&v));
    at(&mut v, &mut k, &mut |x| {
        *x = match (r.below(8), &*x) {
            (0, Value::Object(o)) if !o.is_empty() => {
                let mut o = o.clone();
                let key = o.keys().nth(r.below(o.len())).cloned().unwrap();
                o.remove(&key);
                Value::Object(o)
            }
            (0 | 1, Value::Array(a)) if !a.is_empty() => {
                let mut a = a.clone();
                let i = r.below(a.len());
                if r.one_in(2) {
                    a.remove(i);
                } else {
                    a.insert(i, a[i].clone());
                }
                Value::Array(a)
            }
            (1 | 2, _) => r
                .of(&[
                    Value::Null,
                    json!(true),
                    json!(""),
                    json!("x"),
                    json!([]),
                    json!({}),
                    json!("TX"),
                ])
                .clone(),
            (3, Value::Number(n)) => json!(n.as_i64().unwrap_or(0).wrapping_add(*r.of(&[-1, 1]))),
            (4, Value::Number(n)) => json!(n.as_i64().unwrap_or(0).wrapping_neg()),
            _ => serde_json::from_str(r.of::<&str>(&NUMBERS)).unwrap_or(Value::Null),
        };
    });
    serde_json::to_vec(&v).unwrap()
}

/// A line, a number or a letter of a text changed.
pub fn text_wrong(r: &mut Rng, text: &str) -> String {
    let mut ls: Vec<String> = text.split('\n').map(String::from).collect();
    // (the head as often as all the rest)
    let i = if r.one_in(2) {
        r.below(ls.len().min(20))
    } else {
        r.below(ls.len())
    };
    match r.below(8) {
        0 => _ = ls.remove(i),
        1 => ls.insert(i, ls[i].clone()),
        2 => {
            let j = r.below(ls.len());
            ls.swap(i, j);
        }
        3 => ls.truncate(i),
        4 => {
            let mut cs: Vec<char> = ls[i].chars().collect();
            let c = *r.of(&['é', '"', ' ', ',', '#', '$', '0', 'x', '\t', '\0', '-', '.']);
            if cs.is_empty() || r.one_in(2) {
                cs.insert(r.below(cs.len() + 1), c);
            } else {
                let k = r.below(cs.len());
                cs[k] = c;
            }
            ls[i] = cs.into_iter().collect();
        }
        _ => {
            // a number of the line
            let l = &ls[i];
            let (mut runs, mut from) = (vec![], None);
            for (k, c) in l.char_indices().chain([(l.len(), ' ')]) {
                match (c.is_ascii_digit(), from) {
                    (true, None) => from = Some(k),
                    (false, Some(a)) => {
                        runs.push((a, k));
                        from = None;
                    }
                    _ => {}
                }
            }
            if !runs.is_empty() {
                let (a, b) = *r.of(&runs);
                ls[i] = format!("{}{}{}", &l[..a], r.of(&NUMBERS), &l[b..]);
            }
        }
    }
    ls.join("\n")
}

pub fn bytes_wrong(r: &mut Rng, data: &[u8]) -> Vec<u8> {
    let mut d = data.to_vec();
    match r.below(5) {
        0 => d.truncate(r.below(d.len() + 1)),
        1 => d.clear(),
        2 => d.extend((0..1 + r.below(40)).map(|_| 0xFF)),
        _ => {
            for _ in 0..1 + r.below(4) {
                if !d.is_empty() {
                    let k = r.below(d.len());
                    d[k] = *r.of(&[0, 0xFF, 0x80, d[k] ^ 1, d[k] ^ 0x80]);
                }
            }
        }
    }
    d
}

/// Seed -> (a name for it, the file). Seeds under 40 are sound.
pub fn file(seed: u64) -> (String, Vec<u8>) {
    let mut r = Rng(seed.wrapping_mul(0x5851f42d4c957f2d));
    let kind = *r.of(&["wireskein", "wireskein", "wireskein", "sr", "vcd", "csv"]);
    let n = if seed < 40 { 0 } else { 1 + r.below(3) };
    let bytes = match kind {
        "vcd" | "csv" => {
            let mut t = if kind == "vcd" { vcd(&mut r) } else { csv(&mut r) };
            for _ in 0..n {
                t = text_wrong(&mut r, &t);
            }
            t.into_bytes()
        }
        _ => {
            let mut e = if kind == "sr" { sr(&mut r) } else { wireskein(&mut r) };
            for _ in 0..n {
                // (what describes the capture as often as all the rest)
                let i = if r.one_in(2) { 1 } else { r.below(e.len()) };
                match r.below(12) {
                    0 => _ = e.remove(i),
                    1 => {
                        let name = r.of(&e).0.clone();
                        e[i].0 = name;
                    }
                    _ if e[i].0.ends_with(".json") => e[i].1 = json_wrong(&mut r, &e[i].1),
                    _ if e[i].0 == "metadata" => {
                        e[i].1 = text_wrong(&mut r, &String::from_utf8_lossy(&e[i].1)).into_bytes()
                    }
                    _ => e[i].1 = bytes_wrong(&mut r, &e[i].1),
                }
                if e.len() < 2 {
                    break;
                }
            }
            let mut z = zip_of(&e);
            if n > 0 && r.one_in(12) {
                z = bytes_wrong(&mut r, &z);
            }
            z
        }
    };
    (format!("seed-{seed}.{kind}"), bytes)
}

/// `SHAKE=FROM..TO` (one seed: `SHAKE=N`), else the range given.
pub fn seeds(def: std::ops::Range<u64>) -> std::ops::Range<u64> {
    match std::env::var("SHAKE").ok() {
        None => def,
        Some(s) => match s.split_once("..") {
            Some((a, b)) => a.parse().unwrap()..b.parse().unwrap(),
            None => {
                let k: u64 = s.parse().unwrap();
                k..k + 1
            }
        },
    }
}

fn said_of(payload: &dyn std::any::Any) -> &str {
    (payload.downcast_ref::<String>().map(String::as_str))
        .or(payload.downcast_ref::<&str>().copied())
        .unwrap_or("?")
}

/// Each seed's work done, a panic caught: those that failed, by what they said (the first seed of each, how many).
pub fn each(seeds: std::ops::Range<u64>, f: impl Fn(&str, &[u8]) + std::panic::RefUnwindSafe) {
    use std::sync::{Arc, Mutex};
    let said = Arc::new(Mutex::new(String::new()));
    let hook = {
        let said = said.clone();
        move |i: &std::panic::PanicHookInfo| {
            let at = i
                .location()
                .map(|l| format!("{}:{}", l.file(), l.line()))
                .unwrap_or_default();
            *said.lock().unwrap() = format!("{at}: {}", said_of(i.payload()));
        }
    };
    std::panic::set_hook(Box::new(hook));
    // (one that never ends is told and ends the test: nothing can stop it from outside)
    let on = Arc::new(Mutex::new((String::new(), std::time::Instant::now())));
    let watched = on.clone();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(std::time::Duration::from_secs(1));
            let (name, since) = &*watched.lock().unwrap();
            if !name.is_empty() && since.elapsed().as_secs() > 60 {
                // (not `eprintln!`: what a test prints is lost with an abort)
                let _ = writeln!(std::io::stderr(), "{name}: not done after 60 s");
                std::process::abort();
            }
        }
    });
    let mut wrong: Vec<(String, u64, usize)> = vec![];
    for seed in seeds {
        let (name, bytes) = file(seed);
        let t = std::time::Instant::now();
        *on.lock().unwrap() = (name.clone(), t);
        let mut ok = std::panic::catch_unwind(|| f(&name, &bytes)).is_ok();
        let mut took = t.elapsed().as_secs_f64();
        if ok && took > 20.0 {
            // (the machine held up, or the file: asked again)
            let t = std::time::Instant::now();
            *on.lock().unwrap() = (name.clone(), t);
            ok = std::panic::catch_unwind(|| f(&name, &bytes)).is_ok();
            took = t.elapsed().as_secs_f64();
        }
        let why = match ok {
            false => said.lock().unwrap().clone(),
            true if took > 20.0 => format!("{took:.0} s"),
            true => continue,
        };
        // (the same place in the code: the same mistake)
        let at = why.split(": ").next().unwrap_or("").to_string();
        match wrong.iter_mut().find(|w| w.0.starts_with(&at)) {
            Some(w) => w.2 += 1,
            None => {
                eprintln!("{name}: {}", why.chars().take(300).collect::<String>());
                wrong.push((why, seed, 1));
            }
        }
    }
    on.lock().unwrap().0.clear();
    let _ = std::panic::take_hook();
    let list: Vec<String> = (wrong.iter())
        .map(|(w, s, n)| format!("SHAKE={s} ({n} seeds): {}", w.chars().take(300).collect::<String>()))
        .collect();
    assert!(
        wrong.is_empty(),
        "{} kinds of failure\n{}",
        wrong.len(),
        list.join("\n")
    );
}
