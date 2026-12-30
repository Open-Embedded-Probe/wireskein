//! `survey`, `states`, `annotate`, `align` and `segments` (Python's `wireskein survey` / `states` / `annotate` /
//! `align` / `segments`): views of a capture made without a spec.

use crate::{Args, Takes, emit, fail, names, thresholds, usage_error};
use std::path::Path;
use std::process::ExitCode;
use wireskein_analysis::{align, split, states};
use wireskein_io::alignment;
use wireskein_io::j::{J, py_str};
use wireskein_io::jd;
use wireskein_io::markers::{dumps_indent, put};
use wireskein_io::pyfmt::g;

/// A share as Python's `{x:W.P%}`.
fn pct(x: f64, prec: usize) -> String {
    format!("{:.*}%", prec, x * 100.0)
}

/// Seconds as text, short: "2.5 ms", "52 us" (Python's `summary._secs`).
fn secs(s: f64) -> String {
    wireskein_view::summary::fmt_secs(s).replace('µ', "u")
}

/// The overview as lines to read (Python's `survey.text`).
fn survey_text(doc: &J) -> Vec<String> {
    let rate = doc.get("rate_hz").f().unwrap_or(f64::NAN);
    let ticks = doc.get("ticks").f().unwrap_or(0.0);
    let part = doc.get("capture").get("part");
    let mut out = vec![format!(
        "{}{}: {} ticks at {} ({} s)",
        py_str(doc.get("capture").get("file")),
        if part.is_null() {
            String::new()
        } else {
            format!(" part {}", py_str(part))
        },
        py_str(doc.get("ticks")),
        wireskein_capture::fmt_rate(rate),
        g(ticks / rate, 6)
    )];
    for ln in doc.get("lines").list() {
        let act = ln.get("activity").list();
        let busy = if act.is_empty() {
            0.0
        } else {
            act.iter().filter(|v| v.f().unwrap_or(0.0) > 0.0).count() as f64 / act.len() as f64
        };
        let mut s = format!(
            "  {:<12} {:>12} changes, active in {:>6} of the time",
            py_str(ln.get("name")),
            py_str(ln.get("edges")),
            pct(busy, 1)
        );
        let fr = ln.get("free_running");
        if fr.truthy() {
            s += &format!(
                ", never stops: {}",
                wireskein_analysis::other_lines::hz(fr.get("freq_hz").f().unwrap_or(f64::NAN))
            );
            if fr.has("duty") {
                s += &format!(", high {}", pct(fr.get("duty").f().unwrap_or(f64::NAN), 0));
            }
        }
        let short = ln.get("short_share").f().unwrap_or(0.0);
        if short > 0.3 {
            s += &format!(", trembling ({} of intervals 1-2 ticks)", pct(short, 0));
        }
        let still = ln.get("longest_still");
        if still.truthy() {
            s += &format!(
                ", longest still {}",
                secs(still.list()[0].get("seconds").f().unwrap_or(f64::NAN))
            );
        }
        out.push(s);
    }
    for a in doc.get("analog").list() {
        let num = |k: &str, n: usize| g(a.get(k).f().unwrap_or(f64::NAN), n);
        let unit = py_str(a.get("unit"));
        let mut s = format!("  {:<12} ", py_str(a.get("name")));
        s += &if a.get("min").f().is_some() {
            format!("{} .. {} {unit}", num("min", 4), num("max", 4))
        } else {
            "analog, not in volts".to_string()
        };
        if a.has("read_at") {
            let at: Vec<String> = a
                .get("read_at")
                .list()
                .iter()
                .map(|x| g(x.f().unwrap_or(f64::NAN), 6))
                .collect();
            s += &format!(", read as logic at {} {unit}", at.join(".."));
        }
        out.push(s);
    }
    let all = doc.get("all_still");
    if all.truthy() {
        let st = &all.list()[0];
        out.push(format!(
            "  no line moves for {} at the longest (from {})",
            secs(st.get("seconds").f().unwrap_or(f64::NAN)),
            secs(st.get("s").f().unwrap_or(f64::NAN) / rate)
        ));
    }
    if doc.has("pieces") {
        let mut c: Vec<(String, usize)> = vec![];
        for p in doc.get("pieces").list() {
            let k = py_str(p.get("cut"));
            match c.iter_mut().find(|(x, _)| *x == k) {
                Some((_, n)) => *n += 1,
                None => c.push((k, 1)),
            }
        }
        out.push(format!(
            "  pieces: {} ({})",
            doc.get("pieces").list().len(),
            c.iter().map(|(k, v)| format!("{k} {v}")).collect::<Vec<_>>().join(", ")
        ));
    }
    out
}

/// `wireskein survey`.
pub fn survey(args: &[String]) -> ExitCode {
    let takes = Takes {
        values: &["--pins", "--bins", "--top", "--split", "--out", "--part"],
        flags: &["--plan", "--json"],
        lists: &[],
    };
    let a = match Args::parse(args, &takes) {
        Ok(a) => a,
        Err(e) => return usage_error("survey", &e),
    };
    let [file] = a.pos.as_slice() else {
        return usage_error("survey", "give CAPTURE (one)");
    };
    let int = |k: &str, d: usize| -> Result<usize, ExitCode> {
        a.get(k).map_or(Ok(d), |v| {
            v.parse()
                .map_err(|_| usage_error("survey", &format!("argument {k}: invalid int value: '{v}'")))
        })
    };
    let (bins, top) = match (int("--bins", 1000), int("--top", 10)) {
        (Ok(b), Ok(t)) => (b, t),
        (Err(c), _) | (_, Err(c)) => return c,
    };
    if bins < 1 {
        return usage_error("survey", "argument --bins: at least 1");
    }
    let part = match a.get("--part").map(|_| int("--part", 0)) {
        None => None,
        Some(Ok(k)) => Some(k),
        Some(Err(c)) => return c,
    };
    // --plan: the pieces of the split (its defaults, or --split's)
    let plan = if a.has("--plan") {
        match a.get("--split").map(split::Options::parse) {
            None => Some(split::Options::default()),
            Some(Ok(o)) => o,
            Some(Err(e)) => return fail("survey", &e),
        }
    } else {
        None
    };
    let pins = names(a.get("--pins"));
    // a recording that lost data said first (INCOMPLETE on stderr), whatever the survey makes of it
    let lost = crate::summary::say_incomplete(Path::new(file), None);
    let mut doc =
        match wireskein_analysis::survey::survey_file(Path::new(file), pins.as_deref(), bins, top, plan.as_ref(), part)
        {
            Ok(d) => d,
            Err(e) => return fail("survey", &e),
        };
    let cap = doc.remove("capture").unwrap_or_default();
    doc.set("wireskein", crate::VERSION);
    doc.set("capture", cap);
    let text = doc.dumps();
    let out = a.get("--out");
    if let Some(f) = out.filter(|f| *f != "-")
        && let Err(e) = emit(&text, Some(f))
    {
        return fail("survey", &e);
    }
    if a.has("--json") || out == Some("-") {
        println!("{text}");
    } else {
        println!("{}", survey_text(&doc).join("\n"));
    }
    if lost { ExitCode::FAILURE } else { ExitCode::SUCCESS }
}

/// One line per stretch and odd pulse, times in ms (Python's `states.text`).
fn states_text(doc: &J) -> Vec<String> {
    let hz = doc.get("tick_hz").f().unwrap_or(f64::NAN);
    let ms = |v: &J| v.f().unwrap_or(f64::NAN) / hz * 1e3;
    let f = |v: &J| v.f().unwrap_or(f64::NAN);
    let mut out = vec![];
    let groups = if doc.has("parts") {
        doc.get("parts")
    } else {
        doc.get("sections")
    };
    let several = groups.list().len() > 1;
    for p in groups.list() {
        if p.has("path") {
            let tail = if p.get("label").truthy() {
                py_str(p.get("label"))
            } else {
                py_str(p.get("why"))
            };
            out.push(format!("== {}  ({tail})", py_str(p.get("path"))));
            if !p.has("lines") {
                continue;
            }
        } else if several {
            out.push(format!(
                "part {}: {} s",
                py_str(p.get("part")),
                g(p.get("ticks").f().unwrap_or(0.0) / hz, 6)
            ));
        }
        for (pin, xs) in p.get("lines").items() {
            out.push(format!("{pin}:"));
            for x in xs.list() {
                if x.has("activity") {
                    out.push(format!(
                        "  {:12.3} - {:.3} ms  activity: {} pulses, no wave",
                        ms(x.get("t0")),
                        ms(x.get("t1")),
                        py_str(x.get("activity"))
                    ));
                } else if x.has("odd") {
                    let mut s = format!(
                        "  {:12.3} ms  odd pulse: high {:.1} us",
                        ms(x.get("odd")),
                        f(x.get("high_s")) * 1e6
                    );
                    if !x.get("period_s").is_null() {
                        s += &format!(", period {:.1} us", f(x.get("period_s")) * 1e6);
                    }
                    out.push(s);
                } else if x.has("level") {
                    out.push(format!(
                        "  {:12.3} - {:.3} ms  level {}",
                        ms(x.get("t0")),
                        ms(x.get("t1")),
                        py_str(x.get("level"))
                    ));
                } else {
                    out.push(format!(
                        "  {:12.3} - {:.3} ms  {} Hz, high {:.1} us (duty {:.4}), {} periods",
                        ms(x.get("t0")),
                        ms(x.get("t1")),
                        g(f(x.get("freq_hz")), 6),
                        f(x.get("high_s")) * 1e6,
                        f(x.get("duty")),
                        py_str(x.get("periods"))
                    ));
                }
            }
        }
    }
    out
}

/// {pin: [stretches]} of a capture's lines (Python's `states.of_capture`).
fn of_lines<'a>(
    lines: impl Iterator<Item = (&'a str, u8, &'a [i64], i64)>,
    n: i64,
    rate: f64,
    pins: &[&str],
    o: &states::Options,
) -> J {
    let mut out = J::dict();
    for (name, initial, edges, step) in lines {
        if pins.is_empty() || pins.contains(&name) {
            out.set(name, states::of_line(edges, initial, n, rate, step, o));
        }
    }
    out
}

/// Python's `fnmatch.fnmatchcase` of a section path with "[" literal (the repeat index).
fn section_matches(path: &str, pattern: &str) -> bool {
    wireskein_analysis::fnmatch(path, &pattern.replace('[', "[[]"))
}

/// `wireskein states`.
pub fn states(args: &[String]) -> ExitCode {
    let takes = Takes {
        values: &[
            "--section",
            "--pin",
            "--part",
            "--tol",
            "--min-periods",
            "--max-odd",
            "--threshold",
        ],
        flags: &["--json"],
        lists: &[],
    };
    let a = match Args::parse(args, &takes) {
        Ok(a) => a,
        Err(e) => return usage_error("states", &e),
    };
    let [file] = a.pos.as_slice() else {
        return usage_error("states", "give FILE or RUN_DIR (one)");
    };
    macro_rules! num {
        ($k:expr, $d:expr, $t:ty) => {
            match a.get($k).map(|v| v.parse::<$t>()) {
                None => $d,
                Some(Ok(x)) => x,
                Some(Err(_)) => return usage_error("states", &format!("argument {}: invalid value", $k)),
            }
        };
    }
    let o = states::Options {
        tol: num!("--tol", 0.02, f64),
        min_periods: num!("--min-periods", 3, usize),
        max_odd: Some(num!("--max-odd", 3, usize)).filter(|m| *m != 0),
    };
    let part: Option<usize> = match a.get("--part").map(|v| v.parse::<usize>()) {
        None => None,
        Some(Ok(k)) => Some(k),
        Some(Err(_)) => return usage_error("states", "argument --part: invalid int value"),
    };
    let pins: Vec<String> = (a.all("--pin").into_iter())
        .flat_map(|x| names(Some(x)).unwrap_or_default())
        .collect();
    let pins: Vec<&str> = pins.iter().map(String::as_str).collect();
    let ths = match thresholds(&a.all("--threshold")) {
        Ok(t) => t,
        Err(e) => return fail("states", &e),
    };
    let path = Path::new(file);
    let doc = if a.get("--section").is_some() || path.join("run.json").exists() {
        let pattern = a.get("--section").unwrap_or("*");
        let secs = match wireskein_verify::report::sections(path) {
            Ok(s) => s,
            Err(e) => return fail("states", &e),
        };
        let mut out = vec![];
        let mut hz = J::Null;
        for s in secs {
            if !section_matches(&s.path, pattern) {
                continue;
            }
            let Some(cap) = &s.cap else {
                out.push(jd! {"path" => s.path.as_str(), "why" => s.why.as_str()});
                continue;
            };
            hz = J::Float(cap.rate);
            let lines = cap
                .channels
                .iter()
                .map(|c| (c.name.as_str(), c.initial, c.edges.as_slice(), c.step));
            out.push(
                jd! {"path" => s.path.as_str(), "label" => s.label.clone(), "window" => s.window.clone(),
                "part" => s.part.clone(), "lines" => of_lines(lines, cap.n, cap.rate, &pins, &o)},
            );
        }
        jd! {"run" => wireskein_verify::report::run_name(path), "tick_hz" => hz, "sections" => J::List(out)}
    } else {
        let cap = match wireskein_io::read(path) {
            Ok(c) => c,
            Err(e) => return fail("states", &e),
        };
        if let Some(k) = part.filter(|k| *k >= cap.parts.len()) {
            let why = wireskein_io::no_part(k, cap.parts.len());
            return fail("states", &format!("{file}: {why}"));
        }
        let there: Vec<&str> = cap
            .parts
            .iter()
            .flat_map(|p| {
                let lines = p.lines.iter().map(|l| l.name.as_str());
                let kept = p.events.iter().map(|e| e.name.as_str());
                lines.chain(kept).chain(p.analog.iter().map(|a| a.name.as_str()))
            })
            .collect();
        let miss: Vec<&str> = pins.iter().copied().filter(|p| !there.contains(p)).collect();
        if !miss.is_empty() {
            let why = wireskein_io::not_there("pins", &miss, &there);
            return fail("states", &format!("{file}: {why}"));
        }
        let rate = cap.rate();
        let mut parts = vec![];
        for (k, p) in cap.parts.iter().enumerate() {
            if part.is_some_and(|q| q != k) {
                continue;
            }
            // (every line, the analog channels that are digital signals too: of_lines takes the pins asked)
            let asked = wireskein_analysis::Asked {
                thresholds: &ths,
                ..Default::default()
            };
            let read = match wireskein_analysis::lines_asked(p, cap.tick_hz, &asked) {
                Ok(l) => l,
                Err(e) => return fail("states", &e),
            };
            let lines = read
                .iter()
                .map(|l| (l.name.as_str(), l.initial, l.edges.as_slice(), l.step));
            let mut d = jd! {"part" => k, "ticks" => p.ticks, "lines" => of_lines(lines, p.ticks, rate, &pins, &o)};
            let mut found = wireskein_analysis::analog::found(&read);
            found.retain(|name, _| pins.is_empty() || pins.contains(&name.as_str()));
            if !found.is_empty() {
                d.set(
                    "thresholds_found",
                    wireskein_io::write::j_of(&serde_json::Value::Object(found)),
                );
            }
            parts.push(d);
        }
        for d in &parts {
            let prefix = if parts.len() > 1 {
                format!("part {}: ", py_str(d.get("part")))
            } else {
                String::new()
            };
            crate::analyze::say_found(d, &prefix, true);
        }
        jd! {"file" => wireskein_verify::report::run_name(path),
        "tick_hz" => if cap.parts.is_empty() { J::Null } else { J::Float(rate) },
        "parts" => J::List(parts)}
    };
    if a.has("--json") {
        println!("{}", dumps_indent(&doc));
    } else {
        println!("{}", states_text(&doc).join("\n"));
    }
    ExitCode::SUCCESS
}

/// `wireskein annotate`.
pub fn annotate(args: &[String]) -> ExitCode {
    let takes = Takes {
        values: &["--hint", "--threshold"],
        flags: &["--save"],
        lists: &[],
    };
    let a = match Args::parse(args, &takes) {
        Ok(a) => a,
        Err(e) => return usage_error("annotate", &e),
    };
    let [file] = a.pos.as_slice() else {
        return usage_error("annotate", "give FILE (one)");
    };
    let hints = match crate::hint_or_saved(a.get("--hint"), Path::new(file)) {
        Ok(h) => crate::with_device_dirs(&h),
        Err(e) => return fail("annotate", &e),
    };
    let ths = match thresholds(&a.all("--threshold")) {
        Ok(t) => t,
        Err(e) => return fail("annotate", &e),
    };
    let path = Path::new(file);
    let source = format!("wireskein {} analyze", crate::VERSION);
    let doc = match wireskein_analysis::annotate::annotations_file_asked(path, &hints, None, &source, &ths) {
        Ok(d) => d,
        Err(e) => return fail("annotate", &e),
    };
    let rows = doc.get("rows").list();
    for r in rows {
        let items = r.get("items").list();
        let bad = items.iter().filter(|i| i.get("level").s() != Some("ok")).count();
        let part = if r.has("part") {
            format!("part {}: ", r.get("part").i().unwrap_or(0) + 1)
        } else {
            String::new()
        };
        let near = if r.has("near") {
            py_str(r.get("near"))
        } else {
            "-".into()
        };
        println!(
            "{part}{:24} under {near:8} {:6} items{}",
            py_str(r.get("name")),
            items.len(),
            if bad > 0 {
                format!(", {bad} not ok")
            } else {
                String::new()
            }
        );
    }
    if rows.is_empty() {
        println!("nothing decoded");
    }
    if a.has("--save") {
        if let Err(e) = put(path, wireskein_analysis::annotate::ENTRY, doc.dumps().as_bytes()) {
            return fail("annotate", &e);
        }
        println!("saved as {}", wireskein_analysis::annotate::ENTRY);
    }
    ExitCode::SUCCESS
}

fn one_part(path: &Path) -> Result<(wireskein_io::Capture, usize), String> {
    let cap = wireskein_io::read(path)?;
    if cap.parts.len() != 1 {
        return Err(format!(
            "{}: {} parts ({}): read one with part=, or all with read_parts()",
            path.display(),
            cap.n_parts,
            cap.layout
        ));
    }
    Ok((cap, 0))
}

/// `wireskein align`.
pub fn align(args: &[String]) -> ExitCode {
    let takes = Takes {
        values: &[
            "--to",
            "--reference",
            "--via",
            "--threshold",
            "--max-ppm",
            "--max-offset",
            "--apply-to",
            "--offset",
            "--move",
        ],
        flags: &["--save", "--clock"],
        lists: &[],
    };
    // (`--move -300us`: the time before 0 is its value, not an option)
    let mut joined: Vec<String> = vec![];
    for a in args {
        let below = a.starts_with('-') && a[1..].starts_with(|c: char| c.is_ascii_digit() || c == '.');
        match joined.last_mut() {
            Some(o) if below && ["--move", "--offset"].contains(&o.as_str()) => *o += &format!("={a}"),
            _ => joined.push(a.clone()),
        }
    }
    let a = match Args::parse(&joined, &takes) {
        Ok(a) => a,
        Err(e) => return usage_error("align", &e),
    };
    let by: Vec<&str> = (["--clock", "--offset", "--move"].into_iter())
        .filter(|o| a.has(o) || a.get(o).is_some())
        .collect();
    if let Some(o) = by.first() {
        return match laid(o, &by, &a) {
            Ok(code) => code,
            Err(e) => fail("align", &e),
        };
    }
    let ([file], Some(reference), Some(via)) = (a.pos.as_slice(), a.get("--reference"), a.get("--via")) else {
        return usage_error("align", "give FILE, --reference and --via");
    };
    let max_ppm = match a.get("--max-ppm").map(|v| v.parse::<f64>()) {
        None => 200.0,
        Some(Ok(x)) => x,
        Some(Err(_)) => return usage_error("align", "argument --max-ppm: invalid float value"),
    };
    match align_file(Path::new(file), reference, via, &a, max_ppm) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => fail("align", &e),
    }
}

/// `align FILE --to A` by the clock (--clock) or by hand (--offset, --move): `o` the way given, `by` all of them.
fn laid(o: &str, by: &[&str], a: &Args) -> Result<ExitCode, String> {
    let given = ["--reference", "--via", "--threshold"]
        .into_iter()
        .find(|k| a.get(k).is_some());
    if let Some(not) = given.or(by.get(1..).and_then(|b| b.last().copied())) {
        return Ok(usage_error("align", &format!("argument {o}: not with {not}")));
    }
    let [file] = a.pos.as_slice() else {
        return Ok(usage_error("align", "give one FILE"));
    };
    let Some(to) = a.get("--to") else {
        return Ok(usage_error("align", &format!("argument {o}: with --to")));
    };
    let (path, to) = (Path::new(file), Path::new(to));
    let e = if o == "--clock" {
        alignment::by_clock(path, to)?
    } else {
        let t = a.get(o).unwrap_or_default().trim();
        let (sign, size) = match t.strip_prefix('-') {
            Some(r) => (-1.0, r),
            None => (1.0, t.strip_prefix('+').unwrap_or(t)),
        };
        let Some(s) = crate::time_of(size).map(|s| s * sign) else {
            return Ok(usage_error("align", &format!("argument {o}: not a time: {size}")));
        };
        let hand = if o == "--offset" {
            alignment::Hand::At(s)
        } else {
            alignment::Hand::By(s)
        };
        alignment::by_hand(path, to, hand)?
    };
    println!("{}", alignment::said(path, to, &e));
    if a.has("--save") {
        alignment::save_between(path, to, &e)?;
        println!(
            "saved in attach/{} (files: {})",
            alignment::NAME,
            alignment::name_of(to)
        );
    }
    Ok(ExitCode::SUCCESS)
}

fn align_file(path: &Path, reference: &str, via: &str, a: &Args, max_ppm: f64) -> Result<(), String> {
    let (cap, k) = one_part(path)?;
    let p = &cap.parts[k];
    let th = match a.get("--threshold") {
        Some(t) => Some(wireskein_analysis::analog::threshold_of(t)?),
        None => None,
    };
    let offset = |rate: f64| -> Result<Option<f64>, String> {
        match a.get("--max-offset") {
            None => Ok(None),
            Some(t) => Ok(Some(
                crate::time_of(t).ok_or_else(|| format!("not a time: {}", J::from(t).repr()))? * rate,
            )),
        }
    };
    if let Some(to) = a.get("--to") {
        // onto another file's ticks (spec §5.1.1)
        let to = Path::new(to);
        let (rcap, rk) = one_part(to)?;
        let rp = &rcap.parts[rk];
        let window = offset(rcap.rate())?;
        let Some(rl) = rp.lines.iter().find(|l| l.name == reference) else {
            if rp.analog.iter().any(|x| x.name == reference) {
                return Err(format!("{reference} is analog: give a threshold"));
            }
            return Err(format!("{reference}: no such channel"));
        };
        let rf = align::logic_edges(&rl.edges, rl.initial, rl.step);
        let (t, thv) = match p.lines.iter().find(|l| l.name == via) {
            Some(l) => (align::logic_edges(&l.edges, l.initial, l.step), None),
            None => {
                let tr = p
                    .analog
                    .iter()
                    .find(|x| x.name == via)
                    .ok_or_else(|| format!("{via}: no such channel"))?;
                let (lo, hi) = th.ok_or_else(|| format!("{via} is analog: give a threshold"))?;
                (align::analog_edges(tr, cap.tick_hz, lo, hi)?, Some((lo, hi)))
            }
        };
        let e = align::between(
            &rf,
            reference,
            &t,
            via,
            rcap.rate(),
            cap.rate(),
            rp.ticks,
            window,
            max_ppm,
            thv,
        )?;
        let e = wireskein_analysis::align::entry_of(&e, true);
        let f = |k: &str| e.get(k).f().unwrap_or(f64::NAN);
        let to_name = alignment::name_of(to);
        println!(
            "{} onto {to_name}: tick 0 at {:+.3} us, clock {:+.2} +- {:.2} ppm, {}/{} edges matched, residual {:.3} us",
            path.display(),
            f("offset_us"),
            f("scale_ppm"),
            f("scale_ppm_uncertainty"),
            py_str(e.get("matched")),
            py_str(e.get("overlap_edges")),
            f("residual_ticks") / rcap.rate() * 1e6
        );
        if a.has("--save") {
            alignment::save_between(path, to, &e)?;
            println!("saved in attach/{} (files: {to_name})", alignment::NAME);
        }
        return Ok(());
    }
    let (lo, hi) = th.ok_or("give --threshold (the analog channel is read as logic)")?;
    let window = offset(cap.rate())?;
    let rl = p
        .lines
        .iter()
        .find(|l| l.name == reference)
        .ok_or_else(|| format!("{reference}: not a logic channel in this capture"))?;
    let tr = p
        .analog
        .iter()
        .find(|x| x.name == via)
        .ok_or_else(|| format!("{via}: not an analog channel in this capture"))?;
    let names: Vec<String> = match a.get("--apply-to") {
        Some(s) => s.split(',').map(String::from).collect(),
        None => p.analog.iter().map(|x| x.name.clone()).collect(),
    };
    let missing: Vec<&str> = names
        .iter()
        .map(|n| n.as_str())
        .filter(|n| !p.analog.iter().any(|x| x.name == *n))
        .collect();
    let tick = cap.rate();
    let ns: Vec<f64> = [
        p.meta.get("start_uncertainty_ns"),
        tr.acquisition.get("start_uncertainty_ns"),
    ]
    .into_iter()
    .flatten()
    .filter_map(|v| v.as_f64())
    .collect();
    let unc = (!ns.is_empty()).then(|| ns.iter().sum::<f64>() * 1e-9 * tick);
    let rf = align::logic_edges(&rl.edges, rl.initial, rl.step);
    let e = align::find(&rf, reference, tr, cap.tick_hz, lo, hi, window, unc, p.ticks, 5000.0)?;
    if !missing.is_empty() {
        return Err(format!("not analog channels here: {}", missing.join(", ")));
    }
    let c = wireskein_analysis::align::entry_of(&e, false);
    let f = |k: &str| c.get(k).f().unwrap_or(f64::NAN);
    println!(
        "{via} against {reference}: start {:+.3} us, scale {:+.1} +- {:.1} ppm, {}/{} edges matched, residual {:.3} us",
        f("start_shift_us"),
        f("scale_ppm"),
        f("scale_ppm_uncertainty"),
        py_str(c.get("matched")),
        py_str(c.get("overlap_edges")),
        f("residual_ticks") / tick * 1e6
    );
    if f("overlap_edges") < 0.9 * f("edges") {
        println!(
            "note: {reference} has edges over {} ms only; {} of the {} edges of {via} lie outside it (the scale comes \
             from that span)",
            g(f("overlap_s") * 1e3, 3),
            c.get("edges").i().unwrap_or(0) - c.get("overlap_edges").i().unwrap_or(0),
            py_str(c.get("edges"))
        );
    }
    println!("applies to: {}", names.join(", "));
    if a.has("--save") {
        let mut chans = J::dict();
        for n in &names {
            chans.set(n, c.clone());
        }
        alignment::save(path, jd! {"format" => alignment::FORMAT, "channels" => chans})?;
        println!("saved as attach/{}", alignment::NAME);
    }
    Ok(())
}

/// `wireskein segments`.
pub fn segments(args: &[String]) -> ExitCode {
    let takes = Takes {
        values: &["--hint", "--threshold", "--markers", "--out"],
        flags: &["--results", "--events"],
        lists: &[],
    };
    let a = match Args::parse(args, &takes) {
        Ok(a) => a,
        Err(e) => return usage_error("segments", &e),
    };
    let [file] = a.pos.as_slice() else {
        return usage_error("segments", "give CAPTURE (one)");
    };
    let hints = match crate::hint_or_saved(a.get("--hint"), Path::new(file)) {
        Ok(h) => crate::with_device_dirs(&h),
        Err(e) => return fail("segments", &e),
    };
    let ths = match thresholds(&a.all("--threshold")) {
        Ok(t) => t,
        Err(e) => return fail("segments", &e),
    };
    let markers = match crate::markers(a.get("--markers")) {
        Ok(m) => m,
        Err(e) => return fail("segments", &e),
    };
    let dialects = match crate::dialects() {
        Ok(d) => d,
        Err(e) => return fail("segments", &e),
    };
    let got = wireskein_analysis::segments::segments_file(
        Path::new(file),
        &hints,
        &ths,
        markers.as_ref(),
        dialects,
        a.has("--results"),
        a.has("--events"),
    );
    match got {
        Ok(Some(doc)) => match emit(&doc.dumps(), a.get("--out")) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => fail("segments", &e),
        },
        Ok(None) => {
            eprintln!("no marker stream found (give --markers)");
            ExitCode::FAILURE
        }
        Err(e) => fail("segments", &e),
    }
}
