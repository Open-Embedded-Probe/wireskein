//! `analyze` and `decode`: the analysis document of a capture (Python's `wireskein analyze` / `decode`), what each
//! claim or bus read said on stderr (`_warn_undersampled`).

use crate::{Args, Takes, emit, fail, hint_j, names, thresholds, usage_error};
use serde_json::{Value, json};
use std::path::Path;
use std::process::ExitCode;
use wireskein_analysis::split;
use wireskein_io::j::{J, py_str};
use wireskein_io::pyfmt::{g, round_n};

/// A share as Python's `{x:.1%}`.
fn pct(x: f64, prec: usize) -> String {
    format!("{:.*}%", prec, x * 100.0)
}

/// The checks an upper reading made of what a claim read (`wireskein_analysis::read_fit`), as a line tells them
/// (Python's `cli._upper_checks`).
fn upper_checks(r: &J) -> String {
    if !r.get("upper_checked").truthy() {
        return String::new();
    }
    let broken = if r.has("upper_broken") {
        py_str(r.get("upper_broken"))
    } else {
        "0".into()
    };
    format!(", {broken} of {} upper checks failed", py_str(r.get("upper_checked")))
}

/// The items of a claim's or bus's result, a layer each: "2 transactions", "20 lines" ("nothing": none).
fn counts(x: &J) -> String {
    let mut out = vec![];
    for (k, v) in x.get("result").items() {
        if k == "items" && v.has("counts") {
            // (written to a file: --items)
            for (layer, n) in v.get("counts").items().iter().filter(|(l, _)| l != "uninterpreted") {
                out.push(format!("{} {layer}", n.dumps()));
            }
            continue;
        }
        let n = match v {
            J::List(a) => Some(a.len()),
            J::Dict(_) => {
                let s = if v.has("s") { v.get("s") } else { v.get("t") };
                matches!(s, J::List(_)).then(|| s.list().len())
            }
            _ => None,
        };
        if let Some(n) = n {
            out.push(format!("{n} {k}"));
        }
    }
    if out.is_empty() {
        "nothing".into()
    } else {
        out.join(", ")
    }
}

/// How a claim or bus read, after its name: its frames that fit, or read and ok, with what it did not read; a part
/// read in pieces without a reading, its items and the pieces (empty: nothing to tell but its upper checks).
fn body(x: &J, split: bool) -> String {
    let r = x.get("reading");
    if !r.truthy() {
        if !split {
            return String::new();
        }
        let us = x.get("uninterpreted_summary");
        let mut s = counts(x);
        if x.get("fit_pieces").truthy() {
            s += &format!(" read in {} pieces", x.get("fit_pieces").list().len());
        }
        if us.truthy() {
            s += &if us.get("count").truthy() {
                format!(
                    "; {} stretches unread ({} changes)",
                    py_str(us.get("count")),
                    py_str(us.get("edges"))
                )
            } else {
                "; nothing unread".to_string()
            };
        }
        return s;
    }
    if !r.has("frames") {
        // (a reading of its framing only: I2C, UART - `wireskein_analysis::read_fit`)
        let s = if r.has("framed") {
            format!("{} of {} frames fit", py_str(r.get("fit")), py_str(r.get("framed")))
        } else {
            String::new()
        };
        return s + &upper_checks(r);
    }
    let mut line = format!("{} frames read, {} ok", py_str(r.get("frames")), py_str(r.get("ok")));
    for (k, w) in [
        ("unanswered", "unanswered"),
        ("restored", "with a lost clock restored"),
        ("repaired", "with glitch clocks dropped"),
    ] {
        if r.get(k).truthy() {
            line += &format!(", {} {w}", py_str(r.get(k)));
        }
    }
    line += &upper_checks(r);
    if r.has("unread") {
        line += &if r.get("unread").truthy() {
            format!(
                "; {} stretches unread ({} changes)",
                py_str(r.get("unread")),
                py_str(r.get("unread_edges"))
            )
        } else {
            "; nothing unread".to_string()
        };
    }
    line
}

/// The analog channels of a part read as logic without volts given, a line each on stderr (off: they can be left out;
/// Python's `cli._say_found`).
pub fn say_found(part: &J, prefix: &str, off: bool) {
    for (name, th) in part.get("thresholds_found").items() {
        let at: Vec<String> = th
            .list()
            .iter()
            .map(|x| wireskein_io::pyfmt::g(x.f().unwrap_or(0.0), 6))
            .collect();
        let less = if off {
            format!(", {name}=off leaves it out")
        } else {
            String::new()
        };
        eprintln!(
            "{prefix}{name}: an analog channel, read as logic at {} V (found from its samples; --threshold \
             {name}=LOW,HIGH sets it{less})",
            at.join("..")
        );
    }
}

/// How each bus (decode) or claim (analyze) of each part read, a line each on stderr (with its verdict; `part K: `
/// before it when the capture has several parts or the part was read in pieces; within a window, the items in it
/// and then how the part read), and what to do when it did not read well (Python's `cli._warn_undersampled`).
/// key: "claims" or "buses"; order: a bus's pins in the order its spec gave them.
fn warn(doc: &J, key: &str, order: &dyn Fn(&J) -> Vec<(String, J)>) {
    let many = doc.get("capture").get("parts").i().unwrap_or(1) > 1;
    for p in doc.get("parts").list() {
        let split = p.has("split");
        let prefix = if many || split {
            format!("part {}: ", py_str(p.get("part")))
        } else {
            String::new()
        };
        // (decode reads only what its spec names: nothing to leave out)
        say_found(p, &prefix, key == "claims");
        let window = p.has("window");
        for x in p.get(key).list() {
            warn_one(x, &prefix, window, split, order);
        }
        if key == "claims" && p.has("other_lines") {
            let does: Vec<serde_json::Value> = serde_json::from_str(&p.get("other_lines").dumps()).unwrap_or_default();
            let hz = doc.get("capture").get("tick_hz").list();
            let to = p
                .get("split")
                .get("other_lines_to")
                .f()
                .zip(hz.first().and_then(|x| x.f()));
            let to = to.map(|(t, a)| t * hz.get(1).and_then(|x| x.f()).unwrap_or(1.0) / a);
            for x in wireskein_analysis::other_lines::text(&does, !p.get(key).list().is_empty(), to) {
                eprintln!("{prefix}{x}");
            }
        }
        say_doubtful(p, &prefix);
        say_findings(p, &prefix, doc.get("capture").get("tick_hz"));
    }
}

/// The pieces of a long part its buses' roles read badly or not at all, a line on stderr: how many, the first and why
/// (Python's `cli._say_doubtful`).
fn say_doubtful(part: &J, prefix: &str) {
    let bad = part.get("split").get("doubtful").list();
    let Some(x) = bad.first() else { return };
    let at = |i: usize| {
        let s = x.get("seconds").list().get(i).and_then(|v| v.f()).unwrap_or(0.0);
        wireskein_io::pyfmt::g(s, 6)
    };
    eprintln!(
        "{prefix}{} of {} pieces DOUBTFUL, the first at {} .. {} s: {}",
        bad.len(),
        part.get("split").get("pieces").list().len(),
        at(0),
        at(1),
        py_str(x.get("why"))
    );
}

/// What is worth a look in a part, a line for each kind on each bus on stderr: how many, on which lines, where the first
/// is and how long (Python's `cli._say_findings`).
fn say_findings(part: &J, prefix: &str, tick_hz: &J) {
    let mut groups: Vec<((i64, String), Vec<&J>)> = vec![];
    for f in part.get("findings").list() {
        let key = (f.get("claim").i().unwrap_or(-1), py_str(f.get("kind")));
        match groups.iter_mut().find(|g| g.0 == key) {
            Some(g) => g.1.push(f),
            None => groups.push((key, vec![f])),
        }
    }
    let hz = |i: usize| tick_hz.list().get(i).and_then(|x| x.f()).unwrap_or(1.0);
    let us = 1e6 * hz(1) / hz(0);
    let at = |ticks: i64| wireskein_io::pyfmt::g(ticks as f64 * us, 6);
    for ((_, kind), fs) in groups {
        let f = fs[0];
        let mut what = wireskein_analysis::findings::name(&kind).to_string();
        if let Some(a) = f.get("addr").i() {
            what += &format!(" (0x{a:02x})");
        }
        let many = match fs.len() {
            1 => String::new(),
            n => format!(" x{n}, the first"),
        };
        let lines: Vec<String> = f.get("lines").list().iter().map(py_str).collect();
        let (s, e) = (f.get("s").i().unwrap_or(0), f.get("e").i().unwrap_or(0));
        eprintln!(
            "{prefix}worth a look: {what}{many} on {} at {} us, {} us long",
            lines.join(" "),
            at(s),
            at(e - s)
        );
    }
}

/// What the lines of a bus that hardly read do read as, a UART with its baud (Python's `cli._say_reads_as`).
fn say_reads_as(x: &J) {
    for c in x.get("reads_as").list() {
        let roles: Vec<String> = own_order(c).iter().map(|(r, p)| format!("{r}={}", py_str(p))).collect();
        let at = match c.get("params").get("baud").f() {
            Some(b) if b != 0.0 => format!(" at {} baud", (b + 0.5) as i64),
            _ => String::new(),
        };
        let (protocol, verdict) = (py_str(c.get("protocol")), py_str(c.get("verdict")));
        eprintln!("  its lines read as {protocol}({}){at} {verdict}", roles.join(", "));
    }
}

fn warn_one(x: &J, prefix: &str, window: bool, split: bool, order: &dyn Fn(&J) -> Vec<(String, J)>) {
    {
        let r = x.get("reading");
        let pins = order(x);
        let name = format!(
            "{prefix}{}({})",
            py_str(x.get("protocol")),
            pins.iter()
                .map(|(k, v)| format!("{k}={}", py_str(v)))
                .collect::<Vec<_>>()
                .join(", ")
        );
        let ru = x.get("roles_unknown");
        if ru.truthy() {
            let join = |v: &J| v.list().iter().map(py_str).collect::<Vec<_>>().join(", ");
            eprintln!(
                "{name}: {} not a role of {} (its roles: {})",
                join(ru.get("given")),
                py_str(x.get("protocol")),
                join(ru.get("roles"))
            );
        }
        if !r.truthy() && x.get("decoded") == &J::Bool(false) {
            let roles: Vec<String> = pins.iter().map(|(k, _)| k.clone()).collect();
            let why = crate::given::roles(&py_str(x.get("protocol")), &roles).filter(|_| !ru.truthy());
            eprintln!("{name}: not read{}", why.map_or(String::new(), |w| format!(": {w}")));
            say_reads_as(x);
            return;
        }
        if !r.truthy() && !split {
            return;
        }
        let verdict = if x.has("verdict") {
            x.get("verdict")
        } else {
            x.get("fit").get("verdict")
        };
        let head = match verdict.s() {
            Some(v) => format!("{name} {v}"),
            None => name,
        };
        let b = body(x, split);
        let b = if window && b.is_empty() {
            format!("{} in the window", counts(x))
        } else if window {
            format!("{} in the window; over the part: {b}", counts(x))
        } else {
            b
        };
        if b.is_empty() || b.starts_with(',') {
            eprintln!("{head}:{b}");
        } else {
            eprintln!("{head}: {b}");
        }
        say_reads_as(x);
        if !r.has("frames") {
            // (a reading of its framing only tells no more)
            return;
        }
        let f = |v: &J| v.f().unwrap_or(f64::NAN);
        let us = x.get("undersampled");
        if us.truthy() {
            eprintln!(
                "  speed: {} frames at a clock too fast for {} MS/s (period {} ns, high {} ns, low {} ns): a clock \
                 may fall between samples; capture at {} MS/s at least, {} MS/s best (docs/capturing.md §2)",
                py_str(us.get("frames")),
                g(f(us.get("rate_hz")) / 1e6, 6),
                g(f(us.get("period_ns")), 6),
                g(f(us.get("high_ns")), 6),
                g(f(us.get("low_ns")), 6),
                g(f(us.get("least_rate_hz")) / 1e6, 6),
                g(f(us.get("best_rate_hz")) / 1e6, 6)
            );
            for s in x.get("clock_speeds").list() {
                eprintln!(
                    "    {} MHz (high {} ns, low {} ns): {} frames, ticks {}..{}{}",
                    g(f(s.get("freq_hz")) / 1e6, 3),
                    g(f(s.get("high_ns")), 6),
                    g(f(s.get("low_ns")), 6),
                    py_str(s.get("frames")),
                    py_str(s.get("s")),
                    py_str(s.get("e")),
                    if s.get("rate_ok").truthy() { "" } else { ", too fast" }
                );
            }
        }
        if r.get("same_sample").truthy() {
            eprintln!(
                "  waveform: SDA changed in the same sample as an SCL edge {} times (setup or hold under a sample): \
                 it may read as a START or STOP that is not there; the controller's waveform, or a rate too low for it",
                py_str(r.get("same_sample"))
            );
        }
        let filt = if r.get("glitch_filter_ns").truthy() {
            format!(
                "; the probe's glitch filter of {} ns can lock up or oscillate on slow, noisy edges",
                py_str(r.get("glitch_filter_ns"))
            )
        } else {
            String::new()
        };
        for s in r.get("stopped").list() {
            eprintln!(
                "  line: {} stopped changing at tick {}, while the bus's other lines changed {} times more (an input \
                 stuck or a line come loose{filt})",
                py_str(s.get("line")),
                py_str(s.get("tick")),
                py_str(s.get("others_after"))
            );
        }
        let mut osc: Vec<(String, Vec<&J>)> = vec![];
        for s in r.get("oscillating").list() {
            let l = py_str(s.get("line"));
            match osc.iter_mut().find(|(k, _)| *k == l) {
                Some((_, v)) => v.push(s),
                None => osc.push((l, vec![s])),
            }
        }
        for (line, ss) in &osc {
            let span = if ss.len() == 1 {
                format!("from tick {} to {}", py_str(ss[0].get("s")), py_str(ss[0].get("e")))
            } else {
                format!("{} times, first from tick {}", ss.len(), py_str(ss[0].get("s")))
            };
            let changes: i64 = ss.iter().map(|s| s.get("changes").i().unwrap_or(0)).sum();
            eprintln!("  line: {line} oscillates, {changes} changes a sample or two apart, {span}{filt}");
        }
        if r.get("noisy").truthy() {
            let mut what = vec![];
            if r.get("glitch_share").truthy() {
                what.push(format!(
                    "{} of the clock's changes are glitches",
                    pct(f(r.get("glitch_share")), 1)
                ));
            }
            for (k, v) in r.get("ringing_share").items() {
                if v.truthy() {
                    what.push(format!("{} of {k}'s are ringing", pct(f(v), 1)));
                }
            }
            eprintln!(
                "  noise: {} (read past where it could be; a reflection, a neighbouring line picked up, or a ground \
                 far away: docs/capturing.md §3)",
                what.join(", ")
            );
        }
    }
}

/// A claim's roles (analyze) or a bus's pins (decode), in the document's order.
fn own_order(x: &J) -> Vec<(String, J)> {
    let p = if x.get("pins").truthy() {
        x.get("pins")
    } else {
        x.get("roles")
    };
    p.items().to_vec()
}

fn split_of(cmd: &str, v: Option<&str>) -> Result<Option<split::Options>, ExitCode> {
    match v.map(split::Options::parse) {
        None => Ok(Some(split::Options::default())),
        Some(Ok(o)) => Ok(o),
        Some(Err(e)) => Err(fail(cmd, &e)),
    }
}

/// A bus `--require` names: its protocol and the lines of its roles given.
type Required = (String, Vec<(String, String)>);

/// "i2c(SCL,SDA)", "i2c(scl=SCL,sda=SDA)" or "uart" as a bus required.
fn require_of(text: &str) -> Result<Required, String> {
    let given = "argument --require";
    let t = text.trim();
    if !t.is_empty() && t.chars().all(|c| c == '_' || c.is_alphanumeric()) {
        crate::given::known_protocols(std::iter::once(t), given)?;
        return Ok((t.to_string(), vec![]));
    }
    let mut buses = crate::given::short_buses(text, given)?.unwrap_or_default();
    let (Some(bus), true) = (buses.pop(), buses.is_empty()) else {
        return Err(format!(
            "{given}: not PROTOCOL or PROTOCOL(LINE,...), one bus: '{text}'"
        ));
    };
    if !bus.params.is_empty() {
        let names: Vec<&str> = bus.params.iter().map(|(k, _)| k.as_str()).collect();
        return Err(format!(
            "{given}: a bus and its lines, without settings ({}): '{text}'",
            names.join(", ")
        ));
    }
    Ok((bus.protocol, bus.pins))
}

/// The buses required that a part read does not have (a claim of the protocol, confirmed or likely, on the lines
/// given), as stderr says them: "PROG analyze: required bus not found: i2c(scl=SCL, sda=SDA) in part 0".
fn missing(doc: &J, required: &[Required]) -> Vec<String> {
    let mut out = vec![];
    for p in doc.get("parts").list() {
        for (proto, roles) in required {
            let found = p.get("claims").list().iter().any(|c| {
                c.get("protocol").s() == Some(proto.as_str())
                    && matches!(c.get("verdict").s(), Some("confirmed" | "likely"))
                    && roles.iter().all(|(r, l)| c.get("roles").get(r).s() == Some(l.as_str()))
            });
            if !found {
                let name = if roles.is_empty() {
                    proto.clone()
                } else {
                    let rs: Vec<String> = roles.iter().map(|(r, l)| format!("{r}={l}")).collect();
                    format!("{proto}({})", rs.join(", "))
                };
                out.push(format!(
                    "{} analyze: required bus not found: {name} in part {}",
                    crate::PROG,
                    py_str(p.get("part"))
                ));
            }
        }
    }
    out
}

/// `wireskein analyze`.
pub fn analyze(args: &[String]) -> ExitCode {
    let takes = Takes {
        values: &[
            "--mode",
            "--hint",
            "--depth",
            "--out",
            "--threshold",
            "--segment",
            "--markers",
            "--split",
            "--items",
            "--pins",
            "--part",
            "--require",
        ],
        flags: &["--alternatives", "--events", "--json"], // (--json: as it is anyway)
        lists: &[("--select", None), ("--devices", None), ("--window", Some(2))],
    };
    let a = match Args::parse(args, &takes) {
        Ok(a) => a,
        Err(e) => return usage_error("analyze", &e),
    };
    let [file] = a.pos.as_slice() else {
        return usage_error("analyze", "give CAPTURE (one)");
    };
    let mut required = vec![];
    for r in a.all("--require") {
        match require_of(r) {
            Ok(x) => required.push(x),
            Err(e) => return usage_error("analyze", &e),
        }
    }
    let mode = a.get("--mode").unwrap_or("final");
    if !["final", "all", "select"].contains(&mode) {
        return usage_error(
            "analyze",
            &format!("argument --mode: invalid choice: '{mode}' (choose from 'final', 'all', 'select')"),
        );
    }
    let depth = a.get("--depth").unwrap_or("protocol");
    if !wireskein_analysis::DEPTHS.contains(&depth) {
        return usage_error(
            "analyze",
            &format!(
                "argument --depth: invalid choice: '{depth}' (choose from 'transport', 'frames', 'protocol', 'device')"
            ),
        );
    }
    let part = match a.get("--part").map(|v| v.parse::<usize>()) {
        None => None,
        Some(Ok(k)) => Some(k),
        Some(Err(_)) => return usage_error("analyze", "argument --part: invalid int value"),
    };
    let window = match crate::window_of(&a) {
        Ok(w) => w,
        Err(e) => return usage_error("analyze", &e),
    };
    let mut hints = match crate::hint_or_saved(a.get("--hint"), Path::new(file)) {
        Ok(h) => h,
        Err(e) => return fail("analyze", &e),
    };
    crate::given::lines(&hints, Path::new(file), "--hint");
    // --devices PATTERN ...: the device packs used (Python's `(hints or {}) | {"devices": args.devices}`; none
    // given, every pack)
    let mut hints_doc = hint_j(a.get("--hint"), &hints);
    if let Some(d) = a.list("--devices") {
        match &mut hints {
            Value::Object(m) => {
                m.insert("devices".into(), json!(d));
            }
            Value::Null => hints = json!({ "devices": d }),
            _ => return fail("analyze", "--devices: the hints are not an object"),
        }
        if hints_doc.is_null() {
            hints_doc = J::dict();
        }
        hints_doc.set("devices", wireskein_io::write::j_of(&json!(d)));
    }
    crate::given::devices(&hints, "--devices");
    let ths = match thresholds(&a.all("--threshold")) {
        Ok(t) => t,
        Err(e) => return fail("analyze", &e),
    };
    let markers = match crate::markers(a.get("--markers")) {
        Ok(m) => m,
        Err(e) => return fail("analyze", &e),
    };
    let split_opts = match split_of("analyze", a.get("--split")) {
        Ok(o) => o,
        Err(c) => return c,
    };
    let pins = names(a.get("--pins"));
    let select: Vec<String> = a.list("--select").map(|s| s.to_vec()).unwrap_or_default();
    if let Err(e) = crate::given::select(&select, "--select") {
        return fail("analyze", &e);
    }
    let items = a.get("--items");
    // the marker dialects of the definitions directories, read for a segment (as Python reads them)
    let dialects = match a.get("--segment").map(|_| crate::dialects()) {
        None => None,
        Some(Ok(d)) => d,
        Some(Err(e)) => return fail("analyze", &e),
    };
    let asked = wireskein_analysis::Asked {
        pins: pins.as_deref(),
        thresholds: &ths,
        items: items.map(|f| (Path::new(f), f)),
        segment: a.get("--segment"),
        markers: markers.as_ref(),
        dialects,
        events: a.has("--events"),
        select: &select,
        depth: Some(depth),
        alternatives: a.has("--alternatives"),
    };
    let t0 = std::time::Instant::now();
    let doc = match wireskein_analysis::analyze_file_asked(
        Path::new(file),
        &crate::with_device_dirs(&hints),
        part,
        mode,
        window,
        split_opts.as_ref(),
        &asked,
    ) {
        Ok(d) => d,
        Err(e) => return fail("analyze", &e),
    };
    let unread = match window.is_none() && a.get("--segment").is_none() && select.is_empty() {
        true => crate::given::not_read(&doc, &hints, "--hint"),
        false => vec![],
    };
    let mut doc = wireskein_analysis::order::analysis(&doc, Some(&hints_doc));
    doc.set("analysis_seconds", round_n(t0.elapsed().as_secs_f64(), 3));
    let lost = crate::summary::say_incomplete(Path::new(file), Some(&doc));
    warn(&doc, "claims", &own_order);
    for m in &unread {
        eprintln!("{m}");
    }
    let missing = missing(&doc, &required);
    for m in &missing {
        eprintln!("{}", m);
    }
    match emit(&doc.dumps(), a.get("--out")) {
        Ok(()) if lost || !missing.is_empty() => ExitCode::FAILURE,
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => fail("analyze", &e),
    }
}

/// `wireskein decode`: the buses a spec names read with exactly those roles.
pub fn decode(args: &[String]) -> ExitCode {
    let takes = Takes {
        values: &["--spec", "--out", "--split", "--items", "--pins", "--threshold"],
        flags: &["--json"],
        lists: &[],
    };
    let a = match Args::parse(args, &takes) {
        Ok(a) => a,
        Err(e) => return usage_error("decode", &e),
    };
    // the spec: --spec, or a second positional (as before)
    let (file, spec) = match (a.pos.as_slice(), a.get("--spec")) {
        ([f], Some(s)) => (f, s.to_string()),
        ([f, s], None) => (f, s.clone()),
        _ => return usage_error("decode", "give CAPTURE and --spec BUSES|JSON|@FILE|FILE"),
    };
    let src = spec.strip_prefix('@').unwrap_or(&spec);
    let text = if src.trim_start().starts_with(['{', '[']) {
        src.to_string()
    } else {
        let short = |given: &str| match given.starts_with('@') {
            true => Ok(None),
            false => crate::given::short_spec(given, "--spec"),
        };
        match std::fs::read_to_string(src).map_err(|_| short(&spec)) {
            Ok(t) => t,
            Err(Ok(Some(spec))) => spec.dumps(),
            Err(Ok(None)) => {
                let said = format!("--spec: neither JSON nor a file, nor buses as i2c(SCL,SDA): {src}");
                return fail("decode", &said);
            }
            Err(Err(e)) => return fail("decode", &e),
        }
    };
    let named: serde_json::Value = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(e) => return fail("decode", &format!("--spec: not JSON: {e}")),
    };
    if let Err(e) = crate::given::spec(&named, "--spec") {
        return fail("decode", &e);
    }
    let mut spec = match wireskein_analysis::decode::Spec::parse(&text) {
        Ok(v) => v,
        Err(e) => return fail("decode", &e),
    };
    spec.device_dirs = crate::device_dirs().to_vec();
    spec.tables = crate::defs().tables.clone();
    // (Python's `cli._decode_thresholds`: the spec's `thresholds`, those given here over them)
    match thresholds(&a.all("--threshold")) {
        Ok(t) if t.only || !t.off.is_empty() => {
            return fail(
                "decode",
                "--threshold off: decode reads only the channels its spec names; give NAME=V or NAME=LOW,HIGH",
            );
        }
        Ok(t) => {
            for (name, lo, hi) in t.at {
                let v = if lo == hi {
                    serde_json::json!(lo)
                } else {
                    serde_json::json!([lo, hi])
                };
                spec.thresholds.insert(name, v);
            }
        }
        Err(e) => return fail("decode", &e),
    }
    let split_opts = match a.get("--split") {
        Some(s) => match split_of("decode", Some(s)) {
            Ok(o) => o,
            Err(c) => return c,
        },
        None => match spec.split_options() {
            Ok(o) => o,
            Err(e) => return fail("decode", &e),
        },
    };
    let pins = names(a.get("--pins"));
    let items = a.get("--items").map(|f| (Path::new(f), f));
    let doc = match wireskein_analysis::decode::decode_file(
        Path::new(file),
        &spec,
        split_opts.as_ref(),
        pins.as_deref(),
        items,
    ) {
        Ok(d) => spec.ordered(&d),
        Err(e) => return fail("decode", &e),
    };
    // a bus's pins as its spec gave them (the document's are sorted by role)
    let order = |x: &J| -> Vec<(String, J)> {
        let mine = own_order(x);
        let mut want: Vec<(String, String)> = mine.iter().map(|(k, v)| (k.clone(), py_str(v))).collect();
        want.sort();
        for b in &spec.buses {
            let mut have = b.pins.clone();
            have.sort();
            if b.protocol == py_str(x.get("protocol")) && have == want {
                return b.pins.iter().map(|(k, v)| (k.clone(), J::from(v.as_str()))).collect();
            }
        }
        mine
    };
    let lost = crate::summary::say_incomplete(Path::new(file), Some(&doc));
    warn(&doc, "buses", &order);
    match emit(&doc.dumps(), a.get("--out")) {
        Ok(()) if lost => ExitCode::FAILURE,
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => fail("decode", &e),
    }
}
