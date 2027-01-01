//! `capture`: logic and analog channels from a device into a WireSkein file (Python's `wireskein capture --source
//! KIND:ADDRESS`, `cli.capture_cmd`), the kind choosing the driver (wireskein-sources: `oep`, `demo`, `sigrok`: a
//! device sigrok supports through a sigrok-cli program, the one on PATH or a fork by its path). An OEP probe
//! opened by an OEP address on USB (oep://UNIT_ID[?via=usb|bulk|hid|cdc]: vendor bulk, HID, its CDC port), DNS-SD
//! (oep://UNIT_ID not on USB, ?via=net), TCP (oep://UNIT_ID?via=tcp:HOST:PORT, tcp://HOST:PORT) or a serial port
//! (/dev/..., COMn, oep://UNIT_ID?via=tty:PATH; its link raised as --fast asks, by default as the record of the port and
//! probe says); its lines by the probe's channel names or their labels (S.N, S@P). What the Rust client does not do
//! (a broker) is refused with a pointer to `wireskein capture`. `--list` lists the devices that can be seen.

use crate::{Args, Takes, usage_error};
use serde_json::{Map, json};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use wireskein_capture::together::Job;
use wireskein_capture::{Acquired, Error, Keep, Mode, Request, report};
use wireskein_io::j::J;

/// --fast (Python's sources.parse_fast): absent or "1": None (the client's record decides); "0": none (the boot
/// speed); "1500000,921600": those rates, in that order.
pub fn parse_fast(text: Option<&str>) -> Result<Option<Vec<u32>>, String> {
    let Some(t) = text else { return Ok(None) };
    let low = t.to_ascii_lowercase();
    if ["1", "yes", "on", "true"].contains(&low.as_str()) {
        return Ok(None);
    }
    if ["", "0", "no", "off", "false"].contains(&low.as_str()) {
        return Ok(Some(vec![]));
    }
    t.split(',')
        .map(|r| r.trim().parse::<u32>())
        .collect::<Result<Vec<_>, _>>()
        .map(Some)
        .map_err(|_| format!("ValueError: --fast {t}: 0, 1, or link rates (1500000,921600)"))
}

/// "20M", "250k", "1000" -> a count, a rate's unit after it or not ("20MHz", "20 MS/s"); only k / K, M and G.
pub fn parse_count(text: &str) -> Result<u64, String> {
    let t = text.trim();
    let t = ["Hz", "S/s", "Sps"]
        .iter()
        .find_map(|u| t.strip_suffix(u))
        .map_or(t, str::trim_end);
    // ("1e3": the e of a power is no unit)
    let power = |i: usize, c: char| "eE".contains(c) && t[i + 1..].starts_with(|c: char| c.is_ascii_digit());
    let (num, suf) = match t.char_indices().find(|&(i, c)| c.is_ascii_alphabetic() && !power(i, c)) {
        Some((i, _)) => (t[..i].trim(), t[i..].trim()),
        None => (t, ""),
    };
    let mul = match suf {
        "" => 1.0,
        "k" | "K" => 1e3,
        "M" => 1e6,
        "G" => 1e9,
        _ => {
            let hint = if suf == "m" { " (M for mega)" } else { "" };
            return Err(format!(
                "not a count: {}{hint}; use a number with k, M or G",
                wireskein_io::j::py_str_repr(text)
            ));
        }
    };
    let v: f64 = num
        .parse()
        .ok()
        .filter(|_| !num.is_empty() && num.chars().all(|c| c.is_ascii_digit() || ".eE".contains(c)))
        .ok_or_else(|| {
            format!(
                "not a count: {}; use a number with k, M or G",
                wireskein_io::j::py_str_repr(text)
            )
        })?;
    Ok(wireskein_io::pyfmt::round(v * mul) as u64)
}

/// "300us", "1.5ms", "2s", "0.001" -> seconds.
fn seconds(text: &str) -> Result<f64, String> {
    let t = text.trim();
    let split = t.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(t.len());
    let (num, unit) = (t[..split].trim(), t[split..].trim());
    let mul = match unit {
        "ns" => 1e-9,
        "us" | "µs" => 1e-6,
        "ms" => 1e-3,
        "s" | "" => 1.0,
        _ => return Err(format!("not a time: {}", wireskein_io::j::py_str_repr(text))),
    };
    num.parse::<f64>()
        .map(|v| v * mul)
        .map_err(|_| format!("not a time: {}", wireskein_io::j::py_str_repr(text)))
}

/// --duration, in seconds: as `seconds`, and "10m" (or "10min"), "1h".
pub(crate) fn length(text: &str) -> Result<f64, String> {
    let t = text.trim();
    let long = [("min", 60.0), ("m", 60.0), ("h", 3600.0)]
        .into_iter()
        .find_map(|(u, x)| {
            let n = t.strip_suffix(u)?.trim_end();
            let plain = n.starts_with(|c: char| c.is_ascii_digit() || c == '.')
                && n.chars().all(|c| c.is_ascii_digit() || c == '.');
            Some(n.parse::<f64>().ok().filter(|_| plain)? * x)
        });
    match long.map_or_else(|| seconds(text), Ok)? {
        0.0 => Err(format!("--duration {text}: more than 0 is needed")),
        s => Ok(s),
    }
}

/// "SDA=47,SCL=48" or "D0,D1", a resolution after the id: "CS=5/any_low:8". -> (name, id), name -> (mode, D)
#[allow(clippy::type_complexity)]
fn parse_channels(text: &str) -> Result<(Vec<(String, String)>, Vec<(String, (String, u64))>), String> {
    let (mut chans, mut res) = (vec![], vec![]);
    for part in text.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let (name, cid) = part.split_once('=').map(|(a, b)| (a.trim(), b)).unwrap_or((part, part));
        let (cid, how) = cid.split_once('/').unwrap_or((cid, ""));
        chans.push((name.to_string(), cid.trim().to_string()));
        let how = how.trim();
        if !how.is_empty() {
            let (mode, d) = how.split_once(':').unwrap_or((how, ""));
            let ok = wireskein_capture::request::REDUCTIONS
                .contains(&mode)
                .then(|| parse_count(d).ok())
                .flatten();
            let Some(d) = ok else {
                return Err(format!(
                    "{name}=.../{how}: the resolution is MODE:D, MODE one of {}, D samples (CS=5/any_low:8)",
                    wireskein_capture::request::REDUCTIONS.join(", ")
                ));
            };
            res.push((name.to_string(), (mode.to_string(), d)));
        }
    }
    Ok((chans, res))
}

fn err_text(e: &Error) -> String {
    match e {
        Error::Value(s) | Error::NotFound(s) => s.clone(),
        Error::Timeout(s) => format!("TimeoutError: {s}"),
        Error::Io(s) => format!("OSError: {s}"),
        e => format!("RuntimeError: {e}"),
    }
}

fn fail(msg: &str) -> ExitCode {
    report::trouble(msg);
    eprintln!("wireskein-rs capture: {msg}");
    ExitCode::FAILURE
}

/// `wireskein-rs capture --source oep:ADDRESS --channels ... --rate R (--samples N | --mode stream --duration T) -o OUT`
///
/// What is said to the device is kept as it goes: into the file of `--report`, or by itself where a device fails.
pub fn capture(args: &[String]) -> ExitCode {
    let to = match args.iter().position(|a| a == "--report") {
        Some(k) => args.get(k + 1).map(String::as_str),
        None => args.iter().find_map(|a| a.strip_prefix("--report=")),
    };
    let command: Vec<String> = [&["capture".to_string()], args].concat();
    if let Err(e) = report::begin("wireskein-rs", &command, to.map(Path::new)) {
        return fail(&err_text(&e));
    }
    let code = captured(args);
    for l in report::end() {
        eprintln!("{l}");
    }
    code
}

fn captured(args: &[String]) -> ExitCode {
    let registry = wireskein_sources::builtin();
    if args.iter().any(|a| a == "--and") {
        return several(args, &registry);
    }
    let q = match asked(args, &registry, None) {
        Ok(q) => q,
        Err(code) => return code,
    };
    if let Some(p) = q.preset.as_ref().filter(|p| !p.also.is_empty()) {
        let names = p.also.join(", ");
        eprintln!("note: the preset's other devices are not captured with it here ({names}): give each after --and");
    }
    match run(&q.a, &q.source, &registry, Path::new(&q.output), q.preset.as_ref()) {
        Ok(code) => code,
        Err(e) => fail(&e),
    }
}

/// `capture --source A ... -o a.wireskein --and --source B ...`: each part's device at the same time
/// (`Registry::capture_files`), each into a recording of its own.
fn several(args: &[String], registry: &wireskein_capture::Registry) -> ExitCode {
    let mut jobs: Vec<Job> = vec![];
    for one in args.split(|a| a == "--and") {
        let q = match asked(one, registry, Some(&jobs)) {
            Ok(q) => q,
            Err(code) => return code,
        };
        let mut req = match args_request(&q.a) {
            Ok(r) => r,
            Err(e) => return fail(&format!("{}: {e}", q.source)),
        };
        match q.a.get("--keep").map(Keep::parse) {
            Some(Ok(k)) => req.keep = k,
            Some(Err(e)) => return fail(&err_text(&e)),
            None => {}
        }
        jobs.push(Job {
            source: q.source,
            req,
            out: q.output.into(),
            note: q.a.get("--note").map(String::from),
            extras: vec![],
        });
    }
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    crate::interrupt::stop_on_ctrl_c(stop.clone());
    let told = match registry.capture_files(&jobs, &wireskein_capture::Open::new("wireskein capture"), &stop) {
        Ok(t) => t,
        Err(e) => return fail(&err_text(&e)),
    };
    if crate::interrupt::was_heard() {
        eprintln!("note: stopped by Ctrl-C: the capture ends where it was stopped");
    }
    for (err, l) in told.iter().flat_map(|t| &t.lines) {
        if *err {
            eprintln!("{l}");
        } else {
            println!("{l}");
        }
    }
    if told.iter().any(|t| t.failed) {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

/// What a command line of `capture` asks for: its options, and from them the source and the file to write.
struct Asked {
    a: Args,
    source: String,
    output: String,
    preset: Option<wireskein_view::capture::Settings>,
}

/// `args` read and checked as far as they can be without the device (an error: said, its exit code). `beside`: one of
/// several taken at the same time, those before it.
fn asked(args: &[String], registry: &wireskein_capture::Registry, beside: Option<&[Job]>) -> Result<Asked, ExitCode> {
    let takes = Takes {
        values: &[
            "--source",
            "--fast",
            "--channels",
            "--analog",
            "--analog-rate",
            "--analog-samples",
            "--rate",
            "--samples",
            "--trigger",
            "--mode",
            "--segments",
            "--duration",
            "--glitch-filter",
            "--on-loss",
            "--keep",
            "--pretrigger",
            "--soft-trigger",
            "--post",
            "--arm",
            "--timeout",
            "--threshold",
            "--note",
            "-o",
            "--output",
            "--preset",
            "--preset-name",
            "--report",
        ],
        flags: &["--list"],
        lists: &[],
    };
    let mut a = match Args::parse(args, &takes) {
        Ok(a) => a,
        Err(e) => return Err(usage_error("capture", &e)),
    };
    if !a.pos.is_empty() {
        return Err(usage_error(
            "capture",
            &format!("unrecognized arguments: {}", a.pos.join(" ")),
        ));
    }
    if beside.is_some() {
        if let Some(o) = ["--list", "--preset"].iter().find(|o| a.has(o) || a.get(o).is_some()) {
            return Err(usage_error("capture", &format!("argument {o}: not with --and")));
        }
        a.flags.push("--and".into());
    }
    if a.has("--list") {
        return Err(list(a.get("--source")));
    }
    for (_, v) in a.vals.iter_mut().filter(|(k, v)| k == "--source" && v == "demo") {
        v.push(':');
    }
    if a.get("--preset-name").is_some() && a.get("--preset").is_none() {
        return Err(usage_error("capture", "argument --preset-name: with --preset"));
    }
    // --preset: the app's form (its device unless --source names another)
    let preset = match a.get("--preset").map(|f| preset_settings(f, a.get("--preset-name"))) {
        None => None,
        Some(Ok(s)) => Some(s),
        Some(Err(e)) => return Err(fail(&e)),
    };
    if preset.is_some()
        && let Some(o) = PRESET_NOT_WITH.iter().find(|o| a.get(o).is_some())
    {
        return Err(usage_error(
            "capture",
            &format!(
                "argument {o}: not with --preset (the preset's form is used; give --source, -o, --note, --fast, --timeout)"
            ),
        ));
    }
    let Some(source) = a
        .get("--source")
        .or(preset.as_ref().map(|s| s.source.as_str()))
        .filter(|s| !s.is_empty())
    else {
        let both = a.get("--output").or(a.get("-o")).is_none();
        return Err(usage_error(
            "capture",
            &format!(
                "the following arguments are required: --source{}",
                if both { ", -o/--output" } else { "" }
            ),
        ));
    };
    let source = source.to_string();
    // (the later of several: beside the first, named by its kind)
    let output = match (a.get("--output").or(a.get("-o")), beside) {
        (Some(o), _) => o.to_string(),
        (None, Some(jobs)) if !jobs.is_empty() => {
            let taken: Vec<_> = jobs.iter().map(|j| j.out.clone()).collect();
            let out = wireskein_capture::together::beside(&jobs[0].out, &source, &taken);
            out.to_string_lossy().into_owned()
        }
        _ => {
            return Err(usage_error(
                "capture",
                "the following arguments are required: -o/--output",
            ));
        }
    };
    // told before the probe is opened, not after the capture
    if let Some(why) = crate::no_place_for_recording(&output) {
        return Err(fail(&why));
    }
    for (opt, choices) in [
        ("--mode", &["oneshot", "stream", "repeat"][..]),
        ("--on-loss", &["stop", "continue"]),
        ("--keep", &["all", "losses"]),
        ("--arm", &["pretrigger", "now"]),
    ] {
        if let Some(v) = a.get(opt)
            && !choices.contains(&v)
        {
            let quoted: Vec<String> = choices.iter().map(|c| format!("'{c}'")).collect();
            return Err(usage_error(
                "capture",
                &format!(
                    "argument {opt}: invalid choice: '{v}' (choose from {})",
                    quoted.join(", ")
                ),
            ));
        }
    }
    let known = wireskein_capture::source::split(&source).and_then(|(k, _)| registry.driver(k));
    if let Err(e) = known {
        return Err(fail(&err_text(&e)));
    }
    for o in ["--rate", "--samples", "--analog-rate", "--analog-samples"] {
        if let Some(v) = a.get(o)
            && parse_count(v) == Ok(0)
        {
            return Err(fail(&format!("{o} {v}: more than 0 is needed")));
        }
    }
    Ok(Asked {
        a,
        source,
        output,
        preset,
    })
}

/// The options a preset's form gives (refused beside --preset).
const PRESET_NOT_WITH: &[&str] = &[
    "--channels",
    "--analog",
    "--analog-rate",
    "--analog-samples",
    "--rate",
    "--samples",
    "--trigger",
    "--mode",
    "--segments",
    "--duration",
    "--glitch-filter",
    "--on-loss",
    "--pretrigger",
    "--soft-trigger",
    "--post",
    "--arm",
    "--threshold",
    "--keep",
];

/// The form of a preset of the app's presets file (`{"wireskein_presets": 1, "presets": [{"name", "settings"}]}`,
/// exported from the capture panel): the one named, or the only one.
pub fn preset_settings(file: &str, name: Option<&str>) -> Result<wireskein_view::capture::Settings, String> {
    let text = crate::text_of_file(file).map_err(|e| format!("--preset {e}"))?;
    let ps = wireskein_view::capture::presets_from_text(&text).map_err(|e| format!("--preset {file}: {e}"))?;
    let names = || ps.iter().map(|p| p.name.clone()).collect::<Vec<_>>().join(", ");
    match name {
        Some(n) => ps
            .iter()
            .find(|p| p.name == n)
            .map(|p| p.settings.clone())
            .ok_or_else(|| format!("--preset-name {n}: not in {file} (it has {})", names())),
        None if ps.len() == 1 => Ok(ps[0].settings.clone()),
        None => Err(format!(
            "--preset {file}: {} presets ({}): choose one with --preset-name",
            ps.len(),
            names()
        )),
    }
}

/// The devices that can be seen, of every kind or of `--source KIND`, one a line: its source, then its label.
fn list(kind: Option<&str>) -> ExitCode {
    let registry = wireskein_sources::builtin();
    let kind = kind.map(|k| k.split(':').next().unwrap_or(k));
    match registry.list(kind) {
        Ok((found, failed)) => {
            for f in found {
                println!("{}\t{}", f.source, f.label);
            }
            for (k, e) in failed {
                eprintln!("{k}: {}", err_text(&e));
            }
            ExitCode::SUCCESS
        }
        Err(e) => fail(&err_text(&e)),
    }
}

/// What the demo device is taken with where the options do not say: its lines by what is on them, a rate that reads them,
/// a tenth of a second.
const DEMO: [(&str, &str, &str, &str); 3] = [
    (
        "buses",
        "--channels",
        "TX=D0,SCL=D1,SDA=D2,SCLK=D3,MOSI=D4,MISO=D5,CS=D6,RX=D7",
        "10M",
    ),
    ("counter", "--channels", "D0,D1,D2,D3,D4,D5,D6,D7", "1M"),
    ("analog", "--analog", "TX=A0,SCL=A1,SDA=A2,SINE=A3", "5M"),
];

/// The demo device's options with what was not given filled in (`DEMO`), and what that was; None: all was given, or
/// another source.
fn demo_filled(a: &Args) -> Result<Option<(Args, String)>, String> {
    let Some(of) = a.get("--source").and_then(|s| s.strip_prefix("demo:")) else {
        return Ok(None);
    };
    let (name, query) = of.split_once('?').unwrap_or((of, ""));
    let name = if name.is_empty() { "counter" } else { name };
    let Some((_, option, lines, rate)) = DEMO.into_iter().find(|d| d.0 == name) else {
        return Err(format!(
            "demo:{name}: the demo device's waveform is `counter`, `buses` or `analog`"
        ));
    };
    let mut filled: Vec<(&str, String)> = vec![];
    if a.get("--channels").is_none() && a.get("--analog").is_none() {
        let there = query.split('&').find_map(|o| o.strip_prefix("lines=")?.parse().ok());
        let lines: Vec<&str> = lines.split(',').take(there.unwrap_or(8)).collect();
        filled.push((option, lines.join(",")));
    }
    let given = a.get("--rate").or(a.get("--analog-rate"));
    if given.is_none() {
        filled.push(("--rate", rate.into()));
    }
    let once = a.get("--mode").is_none_or(|m| m == "oneshot") && a.get("--soft-trigger").is_none();
    if once
        && ["--samples", "--analog-samples", "--duration"]
            .iter()
            .all(|k| a.get(k).is_none())
    {
        filled.push((
            "--samples",
            (parse_count(given.unwrap_or(rate))? / 10).max(1).to_string(),
        ));
    }
    // (one of several: until the others are done)
    let along = a.has("--and");
    if a.get("--mode") == Some("stream") && a.get("--soft-trigger").is_none() && a.get("--duration").is_none() && !along
    {
        filled.push(("--duration", "0.1".into()));
    }
    Ok(with(a, filled))
}

/// An oscilloscope's or a meter's options with what was not given filled in by what it is set to (`scope::settled`),
/// and what that was; None: all was given, or another source.
fn scope_filled(a: &Args) -> Result<Option<(Args, String)>, String> {
    let given = |of: &[&str]| of.iter().any(|k| a.get(k).is_some());
    let lines = given(&["--channels", "--analog"]);
    let (rate, long) = (
        given(&["--rate", "--analog-rate"]),
        given(&["--samples", "--analog-samples", "--duration"]) || a.get("--mode") == Some("stream"),
    );
    let known = |s: &&str| ["scope:", "meter:", "readings:"].iter().any(|k| s.starts_with(k));
    let Some(source) = a.get("--source").filter(known) else {
        return Ok(None);
    };
    if lines && rate && long {
        return Ok(None);
    }
    let Some(s) = wireskein_sources::scope::settled(source).map_err(|e| err_text(&e))? else {
        return Ok(None);
    };
    let mut filled: Vec<(&str, String)> = vec![];
    if !lines {
        for (k, of) in [("--channels", &s.channels), ("--analog", &s.analog)] {
            if !of.is_empty() {
                filled.push((k, of.join(",")));
            }
        }
    }
    if !rate {
        filled.push(("--rate", s.rate_hz.to_string()));
    }
    if !long {
        filled.push(("--samples", s.samples.to_string()));
    }
    Ok(with(a, filled))
}

/// The options with `filled` among them, and those as they are written (None: nothing filled in).
fn with(a: &Args, filled: Vec<(&str, String)>) -> Option<(Args, String)> {
    if filled.is_empty() {
        return None;
    }
    let said: Vec<String> = filled.iter().map(|(k, v)| format!("{k} {v}")).collect();
    let mut vals = a.vals.clone();
    vals.extend(filled.into_iter().map(|(k, v)| (k.to_string(), v)));
    let args = Args {
        pos: a.pos.clone(),
        vals,
        flags: a.flags.clone(),
        lists: a.lists.clone(),
    };
    Some((args, said.join(" ")))
}

/// The request the options make (no preset).
fn args_request(a: &Args) -> Result<Request, String> {
    let filled = match demo_filled(a)? {
        None => scope_filled(a)?,
        demo => demo,
    };
    if let Some((_, said)) = &filled {
        eprintln!("not given, so taken with {said}");
    }
    let a = filled.as_ref().map_or(a, |f| &f.0);
    let (chans, resolution) = parse_channels(a.get("--channels").unwrap_or(""))?;
    let logic = !chans.is_empty();
    let soft = a.get("--soft-trigger");
    // a software trigger is a stream's: the mode follows from it
    let mode = a
        .get("--mode")
        .unwrap_or(if soft.is_some() { "stream" } else { "oneshot" });
    let stream = mode == "stream";
    // an option that what else is given leaves without effect is not passed over: the capture would not be the one asked
    // for
    if stream && soft.is_none() {
        for o in ["--samples", "--analog-samples"] {
            if a.get(o).is_some() {
                return Err(format!("{o}: a stream is as long as --duration says"));
            }
        }
    }
    if a.get("--post").is_some() && soft.is_none() {
        return Err("--post: with --soft-trigger".into());
    }
    if a.get("--trigger").is_none() && soft.is_none() {
        if a.get("--pretrigger").is_some() {
            return Err("--pretrigger: with --trigger or --soft-trigger".into());
        }
        if a.get("--arm").is_some() {
            return Err("--arm: with --trigger".into());
        }
    }
    // analog only: its own rate / samples do
    let rate = a.get("--rate").or(if logic { None } else { a.get("--analog-rate") });
    let samples = a
        .get("--samples")
        .or(if logic { None } else { a.get("--analog-samples") });
    // how long, as a time: so many samples, where nothing streams
    let lasts = a.get("--duration").map(length).transpose()?;
    let timed = lasts.filter(|_| !stream && soft.is_none());
    if timed.is_some() && samples.is_some() {
        return Err("--duration: --samples says how long (one of the two)".into());
    }
    let samples = match (timed, rate) {
        (Some(s), Some(rate)) => Some((wireskein_io::pyfmt::round(s * parse_count(rate)? as f64) as u64).max(1)),
        _ => samples.map(parse_count).transpose()?,
    };
    if !logic && a.get("--analog").is_none() {
        return Err(format!(
            "give the lines to take{}, such as --channels TX=D0,RX=D1{}",
            if stream || rate.is_some() && samples.is_some() {
                ""
            } else {
                ", --rate and --samples"
            },
            if stream { "" } else { " --rate 1M --samples 100k" }
        ));
    }
    if stream && soft.is_some() && rate.is_none() {
        return Err("--soft-trigger: give --rate".into());
    }
    // (one of several devices: until the others are done)
    let along = stream && soft.is_none() && a.has("--and") && a.get("--duration").is_none();
    if stream && soft.is_none() && (rate.is_none() || a.get("--duration").is_none() && !along) {
        return Err("--mode stream: give --rate and --duration".into());
    }
    if !stream && (rate.is_none() || samples.is_none()) {
        let need = match (logic, timed.is_some()) {
            (true, true) => "--rate",
            (true, false) => "--rate and --samples (or --duration)",
            (false, true) => "--analog-rate (or --rate)",
            (false, false) => "--analog-rate (or --rate) and --analog-samples (or --samples, --duration)",
        };
        return Err(format!("give {need}"));
    }
    let mut req = Request::new(chans, parse_count(rate.unwrap_or("0"))?, samples.unwrap_or(0));
    req.mode = Mode::parse(mode).map_err(|e| err_text(&e))?;
    req.fast = parse_fast(a.get("--fast"))?;
    req.duration_s = lasts.filter(|_| timed.is_none());
    if along {
        req.duration_s = Some(wireskein_capture::soft::UNTIL_STOPPED_S);
    }
    req.on_loss_stop = a.get("--on-loss").unwrap_or("stop") == "stop";
    let segments = a
        .get("--segments")
        .map(|s| {
            s.parse::<u64>()
                .map_err(|_| format!("argument --segments: invalid int value: '{s}'"))
        })
        .transpose()?;
    if let Some(spec) = soft {
        // the windows: --pretrigger and --post (or --samples in all) in samples or a time; --segments of them (0:
        // until --duration or Ctrl-C)
        let mut t = wireskein_capture::soft::SoftTrigger::parse(spec).map_err(|e| format!("--soft-trigger: {e}"))?;
        let len = |o: &str| {
            a.get(o)
                .map(|v| wireskein_capture::soft::Len::parse(v).map_err(|e| format!("argument {o}: {e}")))
                .transpose()
        };
        t.pre = len("--pretrigger")?.unwrap_or(wireskein_capture::soft::Len::Samples(0));
        t.post = match (len("--post")?, req.samples) {
            (Some(p), _) => p,
            (None, n) if n > 0 => {
                let pre = t.pre.samples(req.rate_hz as f64);
                if n <= pre {
                    return Err("--soft-trigger: --samples in all must be more than --pretrigger".into());
                }
                wireskein_capture::soft::Len::Samples(n - pre)
            }
            _ => return Err("--soft-trigger: give --post (samples or a time after it) or --samples".into()),
        };
        t.count = match segments.unwrap_or(1) {
            0 => None,
            n => Some(n),
        };
        if t.count.is_none() && a.get("--duration").is_none() {
            return Err("--soft-trigger with --segments 0 (until stopped): give --duration".into());
        }
        if a.get("--duration").is_none() {
            let what = match spec.trim() {
                "end" => "taking".to_string(),
                s => format!("waiting for {s}"),
            };
            eprintln!("note: {what} until Ctrl-C (--duration S: at most S seconds)");
        }
        req.samples = 0;
        req.soft_trigger = Some(t);
    } else {
        req.segments = segments;
    }
    if let Some(text) = a.get("--analog") {
        let (list, _) = parse_channels(text)?;
        for (name, id) in list {
            let (id, fe) = id.split_once('@').unwrap_or((&id, ""));
            let fe = if fe.is_empty() {
                None
            } else {
                Some(
                    fe.parse::<u8>()
                        .map_err(|_| format!("--analog {text}: @FRONTEND is a number"))?,
                )
            };
            req.analog.push((name.clone(), id.to_string(), fe));
        }
    }
    req.analog_rate_hz = a.get("--analog-rate").map(parse_count).transpose()?;
    req.analog_samples = a.get("--analog-samples").map(parse_count).transpose()?;
    if let Some(t) = a.get("--trigger") {
        let parts: Vec<&str> = t.split(':').collect();
        if parts.len() == 3 {
            let v = parts[2].trim_end_matches(['V', 'v']).parse::<f64>();
            let Ok(v) = v else {
                return Err(format!("trigger {t}: NAME:KIND:VOLTS (VDD:fall:2.9)"));
            };
            req.trigger = Some((parts[0].to_string(), parts[1].to_string()));
            req.trigger_volts = Some(v);
        } else {
            let Some((name, kind)) = t.rsplit_once(':') else {
                let kinds = wireskein_capture::request::TRIGGERS;
                let (line, kind) = t.split_once('=').unwrap_or((t, ""));
                let kind = kinds.iter().find(|k| **k == kind).unwrap_or(&"fall");
                return Err(format!(
                    "trigger {t}: write NAME:KIND, such as {line}:{kind} (the kinds: {})",
                    kinds.join(", ")
                ));
            };
            req.trigger = Some((name.to_string(), kind.to_string()));
        }
    }
    if soft.is_none() {
        req.pretrigger = a.get("--pretrigger").map(parse_count).transpose()?;
    }
    req.arm_now = a.get("--arm") == Some("now");
    req.timeout_s = a
        .get("--timeout")
        .map(|s| {
            s.parse::<f64>()
                .map_err(|_| format!("argument --timeout: invalid float value: '{s}'"))
        })
        .transpose()?
        .unwrap_or(10.0);
    req.resolution = resolution;
    req.threshold_v = a
        .get("--threshold")
        .map(|s| {
            s.trim_end_matches(['V', 'v'])
                .parse::<f64>()
                .map_err(|_| format!("argument --threshold: invalid volts: '{s}'"))
        })
        .transpose()?;
    req.glitch_filter_ns = a
        .get("--glitch-filter")
        .map(|s| {
            s.parse::<u32>()
                .map_err(|_| format!("argument --glitch-filter: invalid int value: '{s}'"))
        })
        .transpose()?;
    Ok(req)
}

fn run(
    a: &Args,
    source: &str,
    registry: &wireskein_capture::Registry,
    out: &Path,
    preset: Option<&wireskein_view::capture::Settings>,
) -> Result<ExitCode, String> {
    let mut req = match preset {
        // the request the app makes of the form (the core's), the link's options from here
        Some(s) => {
            let mut r = wireskein_view::capture::request_of(s, None, wireskein_view::Lang::En).map_err(|p| p.text)?;
            r.fast = parse_fast(a.get("--fast"))?;
            if let Some(t) = a.get("--timeout") {
                r.timeout_s = t
                    .parse::<f64>()
                    .map_err(|_| format!("argument --timeout: invalid float value: '{t}'"))?;
            }
            r
        }
        None => args_request(a)?,
    };
    if let Some(k) = a.get("--keep") {
        req.keep = Keep::parse(k).map_err(|e| err_text(&e))?;
    }
    // a tally (`--keep losses`) is a JSON document, not a recording
    let tally = req.keep == Keep::Losses;
    if tally && !out.extension().is_some_and(|e| e.eq_ignore_ascii_case("json")) {
        return Err(format!(
            "--keep losses writes a tally of the stream's losses (JSON), not a recording: name the output .json ({})",
            out.display()
        ));
    }
    let stream = req.mode == Mode::Stream;
    if stream && !tally {
        let full = std::path::absolute(out).map_err(|e| e.to_string())?;
        req.spool_dir = full.parent().map(PathBuf::from);
    }
    // the first Ctrl-C stops the capture as the app's stop does (a stream ends there and is written), a second ends
    // the program
    let ctl = wireskein_capture::Ctl::new();
    crate::interrupt::stop_on_ctrl_c(ctl.stop_flag());
    let got = registry
        .capture(source, &req, &wireskein_capture::Open::new("wireskein capture"), &ctl)
        .map_err(|e| err_text(&e))?;
    if crate::interrupt::was_heard() {
        eprintln!("note: stopped by Ctrl-C: the capture ends where it was stopped");
    }
    let mut extra = Map::new();
    extra.insert("source".into(), json!(source));
    extra.insert("requested_rate".into(), json!(req.rate_hz));
    if tally {
        // nothing on disk to remove: the tally's document, and what it says
        wireskein_capture::tally::write(&got, out, &extra).map_err(|e| err_text(&e))?;
        return Ok(say(out, &req, &got, false));
    }
    // what to measure and the pass conditions, as the app keeps them in a capture (view/hints.json,
    // view/conditions.json)
    let extras = preset.map(wireskein_view::plan::entry_files).unwrap_or_default();
    // a stream's files made into the record on disk a piece at a time and removed as they are (§85, §86): the room
    // for them and the record is not taken twice, nor the record held in memory
    let written = wireskein_capture::write_spending(&got, out, &extra, &extras).map_err(|e| err_text(&e));
    if let Some(d) = &got.temp_dir {
        let _ = std::fs::remove_dir_all(d);
    }
    written?;
    let wsk = wireskein_io::sniff_path(out).is_some_and(|k| k == wireskein_io::Kind::WireSkein);
    if let Some(n) = a.get("--note")
        && wsk
    {
        wireskein_io::attach::note(out, &J::from(n), &[]).map_err(|e| e.to_string())?;
    }
    let code = say(out, &req, &got, wsk);
    // the pass conditions: the recording summarised (with what to measure as its hints) and judged
    if let Some(s) = preset.filter(|s| s.conditions.any() && wsk) {
        let sum = crate::summary::of_file(out, None, Some("saved"), None, &Default::default(), None)?;
        for line in sum.text() {
            println!("{line}");
        }
        let _ = s;
        if sum.failed(false) {
            return Ok(ExitCode::FAILURE);
        }
    }
    Ok(code)
}

/// What was taken, how the link went, the losses (`wireskein_capture::said::said`, the lines Python's capture prints
/// too). Exit 1 when data was lost.
fn say(out: &Path, req: &Request, got: &Acquired, wsk: bool) -> ExitCode {
    let s = wireskein_capture::said::said(out, req, got, wsk);
    for (err, l) in &s.lines {
        if *err {
            eprintln!("{l}");
        } else {
            println!("{l}");
        }
    }
    if s.failed { ExitCode::FAILURE } else { ExitCode::SUCCESS }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_and_times_read_as_python_reads_them() {
        assert_eq!(parse_count("20M"), Ok(20_000_000));
        assert_eq!(parse_count("2.5k"), Ok(2500));
        assert_eq!((parse_count("1e3"), parse_count("2E6 Hz")), (Ok(1000), Ok(2_000_000)));
        assert!(parse_count("e3").is_err() && parse_count("1e").is_err());
        assert!(parse_count("20m").unwrap_err().contains("M for mega"));
        assert_eq!(seconds("500ms"), Ok(0.5));
        assert_eq!(seconds("2"), Ok(2.0));
        for (t, s) in [
            ("10m", 600.0),
            ("1.5 h", 5400.0),
            ("2min", 120.0),
            ("20ms", 0.02),
            ("3", 3.0),
        ] {
            assert_eq!(length(t), Ok(s), "{t}");
        }
        for t in ["m", "-1m", "1d", "0", "0h"] {
            assert!(length(t).is_err(), "{t}");
        }
        let (c, r) = parse_channels("A=GPIO30,B=GPIO31/any_low:64,C").unwrap();
        assert_eq!(c[2], ("C".into(), "C".into()));
        assert_eq!(r, vec![("B".to_string(), ("any_low".to_string(), 64))]);
    }

    #[test]
    fn a_software_trigger_from_the_command_line() {
        // the demo's counter: A = D3 rises at i % 16 == 8, B = D6 is high in [64, 128): the first match is 72
        let dir = std::env::temp_dir().join(format!("wsk-cli-soft-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("t.wireskein");
        let args: Vec<String> = [
            "--source",
            "demo:?lines=8",
            "--channels",
            "A=D3,B=D6",
            "--rate",
            "1M",
            "--soft-trigger",
            "A=rise,B=1",
            "--pretrigger",
            "20us",
            "--post",
            "100",
            "--segments",
            "2",
            "-o",
            out.to_str().unwrap(),
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        assert_eq!(format!("{:?}", capture(&args)), format!("{:?}", ExitCode::SUCCESS));
        let back = wireskein_io::read(&out).unwrap();
        assert_eq!(back.layout, "segments");
        let w: Vec<(Option<i64>, i64)> = back.parts.iter().map(|p| (p.tick0, p.ticks)).collect();
        assert_eq!(w, vec![(Some(52), 120), (Some(180), 120)]);
        assert_eq!(back.parts[1].meta["trigger_tick"], 20);
        assert_eq!(back.meta["soft_trigger"]["spec"], "A=rise,B=1");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
