//! `sigrok:` - a device sigrok supports, through a sigrok-cli program run as its own process (nothing of sigrok is
//! linked in: its command line and the .sr it writes are the whole contract). Several programs may be known: the
//! `sigrok-cli` on PATH, and forks built for one kind of device (a vendor's libsigrok with its own driver, its
//! command line under another name) given by their full paths ([`tools`]).
//!
//! The address is `DRIVER[:KEY=VALUE...][?cli=NAME|PATH]`: what `sigrok-cli -d` takes (`fx2lafw`,
//! `fx2lafw:conn=3.40`, `wch-ch32h417-libusb:conn=usb/4-1.4.3`), and the program by its name among the tools
//! (`?cli=u3logicanalyzer-cli`) or its path. Without `cli`, the first tool whose drivers include DRIVER.
//!
//! What a device can do is read from `-d DRIVER --show` (its channels, sample rates, triggers, a capture ratio,
//! voltage thresholds); a capture is `--samples N` into a .sr read back (logic lines as bits, analog lines as
//! volts kept in microvolts). Fewer samples than asked is a loss, what came kept.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use wireskein_capture::driver::{
    self, Caps, Ctl, Device, Driver, Found, Hold, LineCap, MemoryCaps, Open, Progress, RateLimit, Stage, StreamCaps,
    Thresholds,
};
use wireskein_capture::flow::{Flow, Shape};
use wireskein_capture::ratio::Ratio;
use wireskein_capture::spool::{Format, Spool, SpoolWorker};
use wireskein_capture::stream::{self, Chunk, Until};
use wireskein_capture::tally::{Taker, Tally};
use wireskein_capture::{Acquired, AnalogChan, Chan, Data, Error, Keep, Loss, Mode, Request, Result, talk};

/// The name a sigrok-cli on PATH is known by.
pub const PATH_TOOL: &str = "sigrok-cli";
/// The environment variable of more tools: entries split as PATH is (`:` / `;`), each `NAME=PATH` or `PATH`.
pub const ENV: &str = "WIRESKEIN_SIGROK_CLI";
/// The tools file in WireSkein's config directory (shared by the command lines, the app and Python).
pub const FILE: &str = "sigrok-cli.json";

const SCAN_S: u64 = 30;
const SHOW_S: u64 = 30;
/// what opening a device may take beyond its samples (a firmware sent, its USB device found again), seconds
const OPEN_S: f64 = 10.0;
/// The raw value of 0 V in an analog line sigrok gives (µV, unsigned 32 bits: half way).
pub(crate) const ANALOG_ZERO: i64 = 1 << 31;
const TRIGGER: [(&str, &str); 5] = [("rise", "r"), ("fall", "f"), ("both", "e"), ("high", "1"), ("low", "0")];

/// A sigrok-cli program: the name a source chooses it by, and where it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tool {
    pub name: String,
    pub path: PathBuf,
}

impl Tool {
    /// A tool by its path, named by its file's stem (`u3logicanalyzer-cli`) unless `name` is given.
    pub fn new(path: impl Into<PathBuf>, name: Option<&str>) -> Tool {
        let path = path.into();
        let name = match name {
            Some(n) if !n.trim().is_empty() => n.trim().to_string(),
            _ => path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "sigrok-cli".into()),
        };
        Tool { name, path }
    }
}

/// The tools file's content.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolsFile {
    pub tools: Vec<Tool>,
}

/// Where the tools file is (`sigrok-cli.json` in WireSkein's directory, `driver::wireskein_dir`: a portable app's
/// beside it).
pub fn tools_file() -> Option<PathBuf> {
    driver::wireskein_dir().map(|c| c.join(FILE))
}

/// The tools the file lists (none when there is no file); an unreadable file is an error.
pub fn load_tools_file(path: &Path) -> Result<Vec<Tool>> {
    match std::fs::read_to_string(path) {
        Ok(t) => serde_json::from_str::<ToolsFile>(&t)
            .map(|f| f.tools)
            .map_err(|e| Error::Value(format!("{}: {e}", path.display()))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(vec![]),
        Err(e) => Err(Error::Io(format!("{}: {e}", path.display()))),
    }
}

/// The tools written to the file (its directory made).
pub fn save_tools_file(path: &Path, tools: &[Tool]) -> Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(|e| Error::Io(format!("{}: {e}", d.display())))?;
    }
    let text = serde_json::to_string_pretty(&ToolsFile { tools: tools.to_vec() }).expect("tools as JSON");
    std::fs::write(path, text + "\n").map_err(|e| Error::Io(format!("{}: {e}", path.display())))
}

/// `WIRESKEIN_SIGROK_CLI`'s tools.
pub fn env_tools() -> Vec<Tool> {
    let Some(v) = std::env::var_os(ENV) else { return vec![] };
    let sep = if cfg!(windows) { ';' } else { ':' };
    v.to_string_lossy()
        .split(sep)
        .filter(|e| !e.trim().is_empty())
        .map(|e| match e.split_once('=') {
            Some((n, p)) if !n.contains(['/', '\\']) => Tool::new(p, Some(n)),
            _ => Tool::new(e, None),
        })
        .collect()
}

/// `name` found on PATH.
pub fn on_path(name: &str) -> Option<PathBuf> {
    let exts: Vec<String> = if cfg!(windows) {
        vec![".exe".into(), String::new()]
    } else {
        vec![String::new()]
    };
    std::env::split_paths(&std::env::var_os("PATH")?)
        .find_map(|d| exts.iter().map(|x| d.join(format!("{name}{x}"))).find(|p| p.is_file()))
}

/// The files sigrok-cli's installers put it in, in the order looked at: Windows' (`sigrok-cli-x86_64-installer.exe`:
/// `sigrok\\sigrok-cli` under Program Files, PATH left alone) under each of `bases`; macOS's package managers'
/// (an app started from the Finder has not their PATH); a Linux host's own.
pub fn usual_places(bases: &[PathBuf]) -> Vec<PathBuf> {
    if cfg!(windows) {
        return bases
            .iter()
            .map(|b| b.join("sigrok").join("sigrok-cli").join("sigrok-cli.exe"))
            .collect();
    }
    let mut out: Vec<PathBuf> = ["/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin", "/usr/bin"]
        .iter()
        .map(|d| Path::new(d).join(PATH_TOOL))
        .collect();
    out.extend(bases.iter().map(|b| b.join(".local").join("bin").join(PATH_TOOL)));
    out
}

/// The directories [`usual_places`] looks under here: Windows' Program Files (64 and 32 bits) and the user's own
/// programs, elsewhere the user's home.
fn usual_bases() -> Vec<PathBuf> {
    let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    if cfg!(windows) {
        let mut out: Vec<PathBuf> = ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"]
            .iter()
            .filter_map(|k| var(k))
            .collect();
        out.extend(var("LOCALAPPDATA").map(|d| d.join("Programs")));
        out
    } else {
        var("HOME").into_iter().collect()
    }
}

/// A sigrok-cli not on PATH, in one of the places its installers put it.
pub fn in_usual_place() -> Option<PathBuf> {
    usual_places(&usual_bases()).into_iter().find(|p| p.is_file())
}

/// Where a tool comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// `sigrok-cli` on PATH
    Path,
    /// `sigrok-cli` where its installer puts it (`usual_places`), not on PATH
    Usual,
    /// the tools file (added in the app's settings)
    File,
    /// `WIRESKEIN_SIGROK_CLI`
    Env,
}

/// Every tool known with where it comes from, each name once (the first kept): `sigrok-cli` on PATH, then the
/// tools file's, then `WIRESKEIN_SIGROK_CLI`'s, then a `sigrok-cli` where its installer puts it (`usual_places`).
pub fn tools_with_origin() -> Vec<(Tool, Origin)> {
    tools_in(tools_file().as_deref())
}

/// The same with the tools file at `file` (None: none).
pub fn tools_in(file: Option<&Path>) -> Vec<(Tool, Origin)> {
    let mut all = vec![];
    if let Some(p) = on_path(PATH_TOOL) {
        all.push((Tool::new(p, Some(PATH_TOOL)), Origin::Path));
    }
    if let Some(f) = file {
        all.extend(
            load_tools_file(f)
                .unwrap_or_default()
                .into_iter()
                .map(|t| (t, Origin::File)),
        );
    }
    all.extend(env_tools().into_iter().map(|t| (t, Origin::Env)));
    if let Some(p) = in_usual_place() {
        all.push((Tool::new(p, Some(PATH_TOOL)), Origin::Usual));
    }
    let mut out: Vec<(Tool, Origin)> = vec![];
    for t in all {
        if !out.iter().any(|o| o.0.name == t.0.name) {
            out.push(t);
        }
    }
    out
}

/// Every tool known ([`tools_with_origin`]).
pub fn tools() -> Vec<Tool> {
    tools_with_origin().into_iter().map(|t| t.0).collect()
}

/// `path` added to the tools file at `file` as `name` (its file's stem when empty): refused when it is no file,
/// or when a tool of that name is there already (the one on PATH included).
pub fn add_tool(file: &Path, path: &Path, name: Option<&str>) -> Result<Tool> {
    if !path.is_file() {
        return Err(Error::NotFound(format!("{}: no such program", path.display())));
    }
    let t = Tool::new(path, name);
    if !t.name.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)) {
        return Err(Error::Value(format!("{}: a name of letters, digits, . _ -", t.name)));
    }
    let mut have = load_tools_file(file)?;
    if have.iter().any(|o| o.name == t.name) || (t.name == PATH_TOOL && on_path(PATH_TOOL).is_some()) {
        return Err(Error::Value(format!(
            "{}: a sigrok-cli of that name is known already",
            t.name
        )));
    }
    have.push(t.clone());
    save_tools_file(file, &have)?;
    Ok(t)
}

/// The tool `name` taken out of the tools file at `file`.
pub fn remove_tool(file: &Path, name: &str) -> Result<()> {
    let mut have = load_tools_file(file)?;
    have.retain(|t| t.name != name);
    save_tools_file(file, &have)
}

/// An address with its tool set to `cli` (None: taken out, the first tool with its driver chosen).
pub fn with_cli(address: &str, cli: Option<&str>) -> String {
    let spec = address.split_once('?').map(|x| x.0).unwrap_or(address);
    match cli {
        Some(c) => format!("{spec}?cli={c}"),
        None => spec.to_string(),
    }
}

/// A tool's process, its output taken in full, ended after `limit` (killed: Error::Timeout).
fn run(tool: &Tool, args: &[String], limit: Duration) -> Result<(bool, String, String)> {
    let mut child = spawn(tool, args, Stdio::null())?;
    let out = child.stdout.take();
    let err = child.stderr.take();
    let read = |r: Option<std::process::ChildStdout>| {
        std::thread::spawn(move || {
            let mut s = String::new();
            if let Some(mut r) = r {
                let _ = r.read_to_string(&mut s);
            }
            s
        })
    };
    let o = read(out);
    let e = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(mut r) = err {
            let _ = r.read_to_string(&mut s);
        }
        s
    });
    let t0 = Instant::now();
    let status = loop {
        if let Some(s) = child.try_wait().map_err(|e| Error::Io(e.to_string()))? {
            break s;
        }
        if t0.elapsed() > limit {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Error::Timeout(format!(
                "{} {}: no answer in {} s",
                tool.path.display(),
                args.join(" "),
                limit.as_secs()
            )));
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let (out, err) = (o.join().unwrap_or_default(), e.join().unwrap_or_default());
    talk::note("sigrok", &format!("{status}"));
    talk::came("sigrok", out.as_bytes());
    talk::note("sigrok", &format!("its messages: {err}"));
    Ok((status.success(), out, err))
}

fn spawn(tool: &Tool, args: &[String], stdin: Stdio) -> Result<Child> {
    talk::note("sigrok", &format!("run {} {}", tool.path.display(), args.join(" ")));
    Command::new(&tool.path)
        .args(args)
        .stdin(stdin)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| Error::NotFound(format!("{} ({}): {e}", tool.path.display(), tool.name)))
}

/// One device of a scan (`sigrok-cli --scan`'s line): its `-d` spec, label, serial, channels.
#[derive(Debug, Clone, PartialEq)]
pub struct Scanned {
    pub spec: String,
    pub label: String,
    pub serial: Option<String>,
    pub channels: Vec<String>,
}

/// A `SPEC - LABEL [S/N: X] with N channels: A B C` line (None: another line).
pub fn parse_device_line(line: &str) -> Option<Scanned> {
    let line = line.trim_end();
    if line.starts_with(char::is_whitespace) || line.is_empty() {
        return None;
    }
    let (spec, rest) = line.split_once(" - ")?;
    if spec.contains(' ') {
        return None;
    }
    let (label, chans) = match rest.rsplit_once(" with ") {
        Some((l, c)) if c.contains("channel") => (l, c.split_once(':').map(|x| x.1).unwrap_or("")),
        _ => (rest, ""),
    };
    let (label, serial) = match label.split_once(" [S/N: ") {
        Some((l, s)) => {
            let s = s.trim_end_matches(']').trim();
            talk::secret(s);
            (l.trim(), Some(s.to_string()))
        }
        None => (label.trim(), None),
    };
    Some(Scanned {
        spec: spec.into(),
        label: label.into(),
        serial,
        channels: chans.split_whitespace().map(String::from).collect(),
    })
}

/// The devices a scan's output names.
pub fn parse_scan(text: &str) -> Vec<Scanned> {
    text.lines().filter_map(parse_device_line).collect()
}

/// The drivers a tool's `-L` lists.
pub fn parse_drivers(text: &str) -> Vec<String> {
    let mut out = vec![];
    let mut inside = false;
    for l in text.lines() {
        if l.starts_with("Supported hardware drivers") {
            inside = true;
            continue;
        }
        if inside {
            if !l.starts_with(char::is_whitespace) || l.trim().is_empty() {
                break;
            }
            if let Some(d) = l.split_whitespace().next() {
                out.push(d.to_string());
            }
        }
    }
    out
}

/// What `-d DRIVER --show` says, as far as a capture needs.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Shown {
    pub device: Option<Scanned>,
    pub logic: Vec<String>,
    pub analog: Vec<String>,
    /// the listed rates (Hz), or a range's (min, max) when it gives one
    pub rates: Vec<u64>,
    pub range: Option<(u64, u64)>,
    pub triggers: Vec<String>,
    pub captureratio: bool,
    /// voltage_threshold's values as written (`1.00-1.00`) and the volts each is, where its low and high agree
    pub thresholds: Vec<(String, f64)>,
    pub continuous: bool,
}

/// `20 kHz`, `1 GHz`, `156.25 MHz` -> Hz.
pub fn parse_rate(text: &str) -> Option<u64> {
    let t = text.split('(').next()?.trim();
    let (num, unit) = t.split_once(' ').unwrap_or((t, "Hz"));
    let mult = match unit.trim().to_ascii_lowercase().as_str() {
        "hz" => 1.0,
        "khz" => 1e3,
        "mhz" => 1e6,
        "ghz" => 1e9,
        _ => return None,
    };
    Some((num.parse::<f64>().ok()? * mult).round() as u64)
}

pub fn parse_show(text: &str) -> Shown {
    let mut s = Shown::default();
    let mut lines = text.lines().peekable();
    let mut in_groups = false;
    while let Some(l) = lines.next() {
        let t = l.trim();
        if s.device.is_none()
            && let Some(d) = parse_device_line(l)
        {
            s.device = Some(d);
            continue;
        }
        if l.starts_with("Channel groups") {
            in_groups = true;
            continue;
        }
        if !l.starts_with(char::is_whitespace) {
            in_groups = false;
        }
        if in_groups {
            if let Some((g, rest)) = t.split_once(": channels ") {
                let v: Vec<String> = rest.split_whitespace().map(String::from).collect();
                if g.eq_ignore_ascii_case("logic") {
                    s.logic = v;
                } else if g.eq_ignore_ascii_case("analog") {
                    s.analog = v;
                }
            }
            continue;
        }
        if let Some(r) = t.strip_prefix("samplerate (") {
            // samplerate (1 Hz - 1 GHz in steps of 1 Hz)
            let r = r.trim_end_matches(')');
            let (lo, hi) = r.split_once(" - ").unwrap_or((r, r));
            let hi = hi.split(" in steps").next().unwrap_or(hi);
            if let (Some(a), Some(b)) = (parse_rate(lo), parse_rate(hi)) {
                s.range = Some((a, b));
            }
        } else if t.starts_with("samplerate - supported samplerates") {
            while let Some(n) = lines.peek() {
                match parse_rate(n.trim()) {
                    Some(r) if n.starts_with("      ") => {
                        s.rates.push(r);
                        lines.next();
                    }
                    _ => break,
                }
            }
        } else if let Some(r) = t.strip_prefix("Supported triggers:") {
            let names: HashMap<&str, &str> = TRIGGER.iter().map(|(n, c)| (*c, *n)).collect();
            s.triggers = r
                .split_whitespace()
                .filter_map(|c| names.get(c).map(|n| n.to_string()))
                .collect();
        } else if t.starts_with("captureratio") {
            s.captureratio = true;
        } else if t.starts_with("continuous:") {
            s.continuous = true;
        } else if let Some(r) = t.strip_prefix("voltage_threshold:") {
            for v in r.split(',') {
                let v = v.trim().trim_end_matches(" (current)").trim();
                if let Some((a, b)) = v.split_once('-')
                    && let (Ok(x), Ok(y)) = (a.parse::<f64>(), b.parse::<f64>())
                    && (x - y).abs() < 1e-9
                {
                    s.thresholds.push((v.to_string(), x));
                }
            }
        }
    }
    if s.logic.is_empty()
        && s.analog.is_empty()
        && let Some(d) = &s.device
    {
        for c in &d.channels {
            if c.starts_with('A') && c[1..].chars().all(|x| x.is_ascii_digit()) {
                s.analog.push(c.clone());
            } else {
                s.logic.push(c.clone());
            }
        }
    }
    s.rates.sort_unstable();
    s.rates.dedup();
    s
}

/// An address: (the `-d` spec, the tool asked for).
pub fn parse_address(address: &str) -> Result<(String, Option<String>)> {
    let (spec, query) = address.split_once('?').unwrap_or((address, ""));
    let mut cli = None;
    for kv in query.split('&').filter(|s| !s.is_empty()) {
        match kv.split_once('=') {
            Some(("cli", v)) if !v.is_empty() => cli = Some(v.to_string()),
            _ => {
                return Err(Error::Value(format!(
                    "sigrok:{address}: {kv}: the only option after ? is cli=NAME|PATH"
                )));
            }
        }
    }
    if spec.is_empty() {
        return Err(Error::Value(
            "sigrok:DRIVER[:KEY=VALUE...][?cli=NAME|PATH], e.g. sigrok:fx2lafw".into(),
        ));
    }
    Ok((spec.to_string(), cli))
}

/// The `sigrok` kind: sigrok-cli programs, each device found by one of them.
pub struct Sigrok {
    /// these tools, or (None) every tool known at each listing and opening ([`tools`]: a tool added in the app's
    /// settings or the tools file is seen at once)
    fixed: Option<Vec<Tool>>,
    drivers: Mutex<HashMap<PathBuf, Vec<String>>>,
}

impl Sigrok {
    pub fn new(tools: Vec<Tool>) -> Sigrok {
        Sigrok {
            fixed: Some(tools),
            drivers: Mutex::new(HashMap::new()),
        }
    }
    /// With every tool known, read again each time ([`tools`]).
    pub fn from_config() -> Sigrok {
        Sigrok {
            fixed: None,
            drivers: Mutex::new(HashMap::new()),
        }
    }
    pub fn tools(&self) -> Vec<Tool> {
        self.fixed.clone().unwrap_or_else(tools)
    }
    /// The drivers `tool` has (`-L`), asked once.
    pub fn drivers_of(&self, tool: &Tool) -> Result<Vec<String>> {
        if let Some(d) = self.drivers.lock().unwrap().get(&tool.path) {
            return Ok(d.clone());
        }
        let (_, out, _) = run(tool, &["-L".into()], Duration::from_secs(SHOW_S))?;
        let d = parse_drivers(&out);
        self.drivers.lock().unwrap().insert(tool.path.clone(), d.clone());
        Ok(d)
    }
    /// The tool an address asks for: by its name or path, or the first that has its driver.
    pub fn tool_for(&self, spec: &str, cli: Option<&str>) -> Result<Tool> {
        let tools = self.tools();
        let names = || {
            tools
                .iter()
                .map(|t| format!("{} ({})", t.name, t.path.display()))
                .collect::<Vec<_>>()
                .join(", ")
        };
        if let Some(c) = cli {
            if let Some(t) = tools.iter().find(|t| t.name == c) {
                return Ok(t.clone());
            }
            let p = PathBuf::from(c);
            if c.contains(['/', '\\']) {
                return if p.is_file() {
                    Ok(Tool::new(p, None))
                } else {
                    Err(Error::NotFound(format!("cli={c}: no such program")))
                };
            }
            return Err(Error::NotFound(format!(
                "cli={c}: no sigrok-cli of that name (known: {}; add one with its full path in the app's settings, \
                 the tools file or {ENV})",
                if tools.is_empty() { "none".into() } else { names() }
            )));
        }
        if tools.is_empty() {
            return Err(Error::NotFound(format!(
                "no sigrok-cli: none on PATH, where its installer puts it, in the tools file ({}) or {ENV}",
                tools_file().map(|p| p.display().to_string()).unwrap_or_default()
            )));
        }
        let driver = spec.split(':').next().unwrap_or(spec);
        for t in &tools {
            if self
                .drivers_of(t)
                .map(|d| d.iter().any(|x| x == driver))
                .unwrap_or(false)
            {
                return Ok(t.clone());
            }
        }
        Err(Error::NotFound(format!(
            "driver {driver}: none of the sigrok-cli programs has it (known: {})",
            names()
        )))
    }
}

impl Driver for Sigrok {
    fn kind(&self) -> &'static str {
        "sigrok"
    }
    fn about(&self) -> &'static str {
        "a device sigrok supports, through a sigrok-cli program (the one on PATH or a fork by its path): \
         sigrok:DRIVER[:KEY=VALUE...][?cli=NAME|PATH]"
    }
    fn list(&self) -> Result<Vec<Found>> {
        // (no sigrok-cli: no device of its, not a failure - most hosts have none and need none)
        let scans: Vec<_> = self
            .tools()
            .iter()
            .map(|t| {
                let t = t.clone();
                std::thread::spawn(move || (run(&t, &["--scan".into()], Duration::from_secs(SCAN_S)), t))
            })
            .collect();
        let mut found = vec![];
        let mut failed = vec![];
        for h in scans {
            let Ok((got, t)) = h.join() else { continue };
            match got {
                Ok((_, out, err)) => {
                    for d in parse_scan(&out) {
                        let mut facts = Map::new();
                        facts.insert("model".into(), json!(d.label));
                        if let Some(s) = &d.serial {
                            facts.insert("serial".into(), json!(s));
                        }
                        facts.insert("channels".into(), json!(d.channels));
                        facts.insert("sigrok_cli".into(), json!(t.name));
                        facts.insert("sigrok_cli_path".into(), json!(t.path.to_string_lossy()));
                        found.push(Found {
                            source: format!("sigrok:{}?cli={}", d.spec, t.name),
                            label: format!(
                                "{}{} ({} lines, {})",
                                d.label,
                                d.serial.as_ref().map(|s| format!(" [{s}]")).unwrap_or_default(),
                                d.channels.len(),
                                t.name
                            ),
                            facts,
                        });
                    }
                    if !err.trim().is_empty() && out.trim().is_empty() {
                        failed.push(format!("{}: {}", t.name, err.trim()));
                    }
                }
                Err(e) => failed.push(format!("{}: {e}", t.name)),
            }
        }
        if found.is_empty() && !failed.is_empty() {
            return Err(Error::Runtime(failed.join("; ")));
        }
        Ok(found)
    }
    fn open(&self, address: &str, _how: &Open) -> Result<Box<dyn Device>> {
        let (spec, cli) = parse_address(address)?;
        let tool = self.tool_for(&spec, cli.as_deref())?;
        Ok(Box::new(SigrokDevice {
            tool,
            spec,
            shown: None,
        }))
    }
}

pub struct SigrokDevice {
    tool: Tool,
    spec: String,
    shown: Option<Shown>,
}

/// A device by its place on USB (`conn=BUS.ADDRESS`), which changes each time it is plugged in or its link comes
/// back: the driver of the spec (None: named another way).
fn by_place(spec: &str) -> Option<&str> {
    let mut words = spec.split(':');
    let driver = words.next()?;
    let conn = words.find_map(|w| w.strip_prefix("conn="))?;
    let (bus, at) = conn.split_once('.')?;
    // (three digits at most: VENDOR.PRODUCT, the other form, has four)
    let number = |t: &str| (1..=3).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_digit());
    (number(bus) && number(at)).then_some(driver)
}

/// Which of a driver's devices there are now is the one that was at a place on USB it is no longer at: the only one
/// like it (`was`: as it was seen before; None: not seen, the only one of the driver).
fn found_again<'a>(now: &'a [Scanned], driver: &str, was: Option<&Scanned>) -> Option<&'a Scanned> {
    let mut like = now.iter().filter(|d| {
        d.spec.split(':').next() == Some(driver) && was.is_none_or(|w| w.label == d.label && w.serial == d.serial)
    });
    like.next().filter(|_| like.next().is_none())
}

impl SigrokDevice {
    /// The device looked for again where its place on USB may have changed: whether it is at another now.
    fn look_again(&mut self) -> bool {
        let Some(driver) = by_place(&self.spec) else {
            return false;
        };
        let args = vec!["-d".into(), driver.to_string(), "--scan".into()];
        let Ok((_, out, _)) = run(&self.tool, &args, Duration::from_secs(SCAN_S)) else {
            return false;
        };
        let was = self.shown.as_ref().and_then(|s| s.device.as_ref());
        match found_again(&parse_scan(&out), driver, was) {
            Some(d) if d.spec != self.spec => {
                self.spec = d.spec.clone();
                true
            }
            _ => false,
        }
    }

    /// Whether the device left its place on USB (a cable, a hub: gone, or back at another one): what ended a capture
    /// that ended by itself, when it did. Not known of one named another way: false.
    fn link_lost(&self, shown: &Shown) -> bool {
        let seen = shown.device.as_ref().map(|d| d.spec.as_str());
        let Some((spec, driver)) = [Some(self.spec.as_str()), seen]
            .into_iter()
            .flatten()
            .find_map(|s| Some((s, by_place(s)?)))
        else {
            return false;
        };
        let args = vec!["-d".into(), driver.to_string(), "--scan".into()];
        match run(&self.tool, &args, Duration::from_secs(SCAN_S)) {
            Ok((true, out, _)) => !parse_scan(&out).iter().any(|d| d.spec == spec),
            _ => false,
        }
    }

    fn show(&mut self) -> Result<&Shown> {
        if self.shown.is_none() {
            let ask = |d: &SigrokDevice| {
                let args = vec!["-d".into(), d.spec.clone(), "--show".into()];
                let (ok, out, err) = run(&d.tool, &args, Duration::from_secs(SHOW_S))?;
                Ok::<_, Error>((ok, parse_show(&out), err))
            };
            let (mut ok, mut s, mut err) = ask(self)?;
            if (!ok || (s.logic.is_empty() && s.analog.is_empty())) && self.look_again() {
                (ok, s, err) = ask(self)?;
            }
            if !ok || (s.logic.is_empty() && s.analog.is_empty()) {
                return Err(Error::NotFound(format!(
                    "sigrok:{} ({}): no device found{}",
                    self.spec,
                    self.tool.name,
                    if err.trim().is_empty() {
                        String::new()
                    } else {
                        format!(": {}", err.trim())
                    }
                )));
            }
            self.shown = Some(s);
        }
        Ok(self.shown.as_ref().unwrap())
    }
}

/// Where a sigrok driver's devices keep their samples, which `--show` does not say.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Keeps {
    /// nowhere: they cross USB as they are taken, and a host that is late loses them
    Live,
    /// in the device's own memory, read out once done: its bytes where one size is known
    Memory(Option<u64>),
}

/// What is known of a sigrok driver's devices beyond `--show`: public facts (the makers' data, sigrok.org's wiki of
/// each device).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Known {
    pub keeps: Keeps,
    /// the fastest by the lines, fewest first: (up to so many lines, Hz); empty: `--show`'s fastest whatever the lines
    pub limits: &'static [(usize, u64)],
    /// those lines are the first so many of the device, not any (`Caps::from_first`)
    pub from_first: bool,
}

/// The driver's devices (`spec`: `DRIVER[:KEY=VALUE...]`); a driver not here is taken to send its samples as it takes
/// them, the side on which nothing is lost by being wrong.
pub fn known(spec: &str) -> Known {
    let any = |keeps| Known {
        keeps,
        limits: &[],
        from_first: false,
    };
    match spec.split(':').next().unwrap_or(spec) {
        // an FX2 sends a byte a sample, or two with a line past D7 on: 24 MB/s of USB either way
        "fx2lafw" => Known {
            keeps: Keeps::Live,
            limits: &[(8, 24_000_000), (16, 12_000_000)],
            from_first: true,
        },
        "saleae-logic16" => Known {
            keeps: Keeps::Live,
            limits: &[(3, 100_000_000), (6, 50_000_000), (9, 32_000_000), (16, 16_000_000)],
            from_first: false,
        },
        "dreamsourcelab-dslogic" => Known {
            keeps: Keeps::Memory(None),
            limits: &[(4, 400_000_000), (8, 200_000_000), (16, 100_000_000)],
            from_first: true,
        },
        "kingst-la2016" => any(Keeps::Memory(Some(128 << 20))),
        "chronovu-la" => any(Keeps::Memory(Some(8 << 20))),
        "asix-sigma"
        | "hantek-4032l"
        | "ikalogic-scanalogic2"
        | "lecroy-logicstudio"
        | "link-mso19"
        | "ols"
        | "p-ols"
        | "pipistrello-ols"
        | "sysclk-lwla"
        | "sysclk-sla5032"
        | "zeroplus-logic-cube" => any(Keeps::Memory(None)),
        // saleae-logic-pro, ftdi-la, greatfet, ikalogic-scanaplus, wch-ch32h417-libusb (a fork's), and any other
        _ => any(Keeps::Live),
    }
}

/// What a device's `--show` says, as caps: one-shot (sigrok-cli keeps what it takes, `Known` how the device does),
/// the rates listed (or any up to the range's top), its triggers, a pretrigger when it has a capture ratio.
pub fn caps_of(s: &Shown, known: Known) -> Caps {
    let max_hz = s.rates.last().copied().or(s.range.map(|r| r.1)).unwrap_or(u64::MAX);
    let mut lines: Vec<LineCap> = s
        .logic
        .iter()
        .map(|id| LineCap {
            id: id.clone(),
            analog: false,
        })
        .collect();
    lines.extend(s.analog.iter().map(|id| LineCap {
        id: id.clone(),
        analog: true,
    }));
    let mut extra = Map::new();
    if let Some((lo, hi)) = s.range {
        extra.insert("rate_range".into(), json!([lo, hi]));
    }
    let n = s.logic.len().max(1);
    let mut limits: Vec<RateLimit> = known
        .limits
        .iter()
        .map(|&(lines, hz)| RateLimit {
            lines,
            max_hz: hz.min(max_hz),
        })
        .collect();
    // (a device of more lines than the known ones: as its --show says)
    if limits.last().is_none_or(|l| l.lines < n) {
        limits = vec![RateLimit { lines: n, max_hz }];
    }
    let min_hz = s.range.map_or(0, |r| r.0);
    let (stream, memory) = match known.keeps {
        Keeps::Live => (
            Some(StreamCaps {
                limits,
                min_hz,
                pretrigger: s.captureratio,
                ..StreamCaps::default()
            }),
            None,
        ),
        Keeps::Memory(bytes) => (
            None,
            Some(MemoryCaps {
                limits,
                min_hz,
                bytes,
                pretrigger: s.captureratio,
                ..MemoryCaps::default()
            }),
        ),
    };
    // taken until stopped (`--continuous`): sigrok-cli ends its file on a key, which it takes from a pipe on Unix
    // (on Windows from a console, not tried: it could only be killed, whatever that leaves of the file)
    let modes = if known.keeps == Keeps::Live && s.continuous && cfg!(unix) {
        vec![Mode::OneShot, Mode::Stream]
    } else {
        vec![Mode::OneShot]
    };
    Caps {
        lines,
        from_first: known.from_first,
        rates: s.rates.clone(),
        stream,
        memory,
        modes,
        triggers: s.triggers.clone(),
        thresholds: if s.thresholds.is_empty() {
            Thresholds::Fixed
        } else {
            Thresholds::Steps(s.thresholds.iter().map(|t| t.1).collect())
        },
        extra,
        ..Caps::default()
    }
}

/// `req` with the device's analog lines named among its logic ones (`--channels V=A0`: sigrok's analog ids ride
/// with the logic ones, one rate for the device) as analog lines (`--analog V=A0`), in their order after those
/// already analog. A line both logic and analog stays logic.
pub fn analog_among(req: &Request, s: &Shown) -> Request {
    let is_analog = |id: &str| s.analog.iter().any(|a| a == id) && !s.logic.iter().any(|l| l == id);
    if !req.channels.iter().any(|(_, id)| is_analog(id)) {
        return req.clone();
    }
    let mut r = req.clone();
    let (analog, logic): (Vec<_>, Vec<_>) = req.channels.iter().cloned().partition(|(_, id)| is_analog(id));
    r.channels = logic;
    r.analog.extend(analog.into_iter().map(|(name, id)| (name, id, None)));
    r
}

/// What a sample's changes are counted to take in memory, bytes (a clock of a quarter of the rate on one line: a
/// change of 8 bytes every other sample).
const HELD_BYTES: f64 = 4.0;

/// The command line of one capture into the .sr `out` (None: its logic samples as they are, on its output).
pub fn capture_args(spec: &str, s: &Shown, req: &Request, out: Option<&Path>) -> Result<Vec<String>> {
    let mut a: Vec<String> = vec![
        "-d".into(),
        spec.into(),
        "--config".into(),
        format!("samplerate={}", req.rate_hz),
    ];
    if let Some(v) = req.threshold_v {
        let (text, _) = s
            .thresholds
            .iter()
            .find(|t| (t.1 - v).abs() < 1e-9)
            .ok_or_else(|| Error::Value(format!("threshold {v} V: not one this device takes")))?;
        a.extend(["--config".into(), format!("voltage_threshold={text}")]);
    }
    if req.trigger.is_some()
        && let Some(p) = req.pretrigger
        && s.captureratio
    {
        let pct = (100.0 * p as f64 / req.samples.max(1) as f64).round().clamp(0.0, 100.0) as u64;
        a.extend(["--config".into(), format!("captureratio={pct}")]);
    }
    let ids: Vec<&str> = req
        .channels
        .iter()
        .map(|(_, id)| id.as_str())
        .chain(req.analog.iter().map(|(_, id, _)| id.as_str()))
        .collect();
    match (req.mode, req.duration()) {
        (Mode::Stream, None) => a.push("--continuous".into()),
        (Mode::Stream, Some(d)) => a.extend(["--time".into(), ((d * 1000.0).ceil() as u64).to_string()]),
        _ => a.extend(["--samples".into(), req.samples.to_string()]),
    }
    a.extend(["-C".into(), ids.join(",")]);
    if let Some((name, kind)) = &req.trigger {
        let id = req
            .channels
            .iter()
            .find(|(n, id)| n == name || id == name)
            .map(|(_, id)| id.clone())
            .ok_or_else(|| Error::Value(format!("trigger {name}: not one of the lines asked for")))?;
        let code = TRIGGER
            .iter()
            .find(|(n, _)| n == kind)
            .map(|(_, c)| *c)
            .ok_or_else(|| Error::Value(format!("trigger {kind}: rise, fall, both, high or low")))?;
        a.extend(["-t".into(), format!("{id}={code}"), "-w".into()]);
    }
    match out {
        Some(p) => a.extend([
            "-O".into(),
            "srzip".into(),
            "-o".into(),
            p.to_string_lossy().into_owned(),
        ]),
        None => a.extend(["-O".into(), "binary".into()]),
    }
    Ok(a)
}

/// A line's changes as bits (bit j of byte j / 8, little endian), `n` samples.
pub fn bits_of(initial: u8, edges: &[i64], n: u64) -> Vec<u8> {
    let mut out = vec![0u8; n.div_ceil(8) as usize];
    let mut level = initial & 1;
    let mut at = 0u64;
    let fill = |from: u64, to: u64, out: &mut [u8]| {
        for j in from..to.min(n) {
            out[(j / 8) as usize] |= 1 << (j % 8);
        }
    };
    for &e in edges {
        let e = e.max(0) as u64;
        if level == 1 {
            fill(at, e, &mut out);
        }
        level ^= 1;
        at = e;
    }
    if level == 1 {
        fill(at, n, &mut out);
    }
    out
}

/// Ends sigrok-cli with what it took: a key where it waits for one (`--continuous`: its last samples written too),
/// else SIGINT (it dies of it, the file there up to what it had written; elsewhere than on Unix, killed).
fn interrupt(child: &mut Child, key: &mut Option<std::process::ChildStdin>) {
    if let Some(mut k) = key.take()
        && k.write_all(b"q").is_ok()
    {
        return;
    }
    #[cfg(unix)]
    {
        let _ = rustix::process::kill_process(rustix::process::Pid::from_child(child), rustix::process::Signal::INT);
    }
    #[cfg(not(unix))]
    {
        let _ = child.kill();
    }
}

impl Device for SigrokDevice {
    fn facts(&self) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert("driver".into(), json!(format!("sigrok:{}", self.spec)));
        // the tool by its name only: a capture's meta carries no path of the host it was taken on
        m.insert("sigrok_cli".into(), json!(self.tool.name));
        if let Some(d) = self.shown.as_ref().and_then(|s| s.device.as_ref()) {
            m.insert("model".into(), json!(d.label));
            if let Some(s) = &d.serial {
                m.insert("serial".into(), json!(s));
            }
        }
        m
    }
    fn hold(&self) -> Hold {
        Hold::Lock {
            what: "the USB interface sigrok-cli claims while it runs".into(),
        }
    }
    fn caps(&mut self) -> Result<Caps> {
        let known = known(&self.spec);
        Ok(caps_of(self.show()?, known))
    }
    fn capture(&mut self, req: &Request, ctl: &Ctl) -> Result<Acquired> {
        match self.take(req, ctl) {
            // (sigrok-cli's words when nothing is where it was told to look)
            Err(Error::Runtime(e)) if e.contains("No devices found") && !ctl.stopped() && self.look_again() => {
                self.take(req, ctl)
            }
            got => got,
        }
    }
    fn close(self: Box<Self>) -> Result<()> {
        Ok(())
    }
}

impl SigrokDevice {
    fn take(&mut self, req: &Request, ctl: &Ctl) -> Result<Acquired> {
        let caps = self.caps()?;
        let req = &analog_among(req, self.shown.as_ref().unwrap());
        caps.check(req)?;
        if !req.resolution.is_empty() || req.glitch_filter_ns.is_some() {
            return Err(Error::Value(
                "sigrok keeps every line as samples: no reduced lines or glitch filter".into(),
            ));
        }
        let shown = self.shown.clone().unwrap();
        if req.mode == Mode::Stream && req.analog.is_empty() {
            return self.stream(req, ctl, &shown);
        }
        let dir = tempdir()?;
        let out = dir.join("c.sr");
        let args = capture_args(&self.spec, &shown, req, Some(&out))?;
        // `--continuous` runs until a key comes, and /dev/null counts as one at once: a pipe held open here
        let keyed = args.iter().any(|a| a == "--continuous");
        let mut child = spawn(&self.tool, &args, if keyed { Stdio::piped() } else { Stdio::null() })?;
        let mut key = child.stdin.take();
        let so = child.stdout.take();
        let out_text = std::thread::spawn(move || {
            let mut s = String::new();
            if let Some(mut r) = so {
                let _ = r.read_to_string(&mut s);
            }
            s
        });
        let err = child.stderr.take();
        let err = std::thread::spawn(move || {
            let mut s = String::new();
            if let Some(mut r) = err {
                let _ = r.read_to_string(&mut s);
            }
            s
        });
        let t0 = Instant::now();
        // the longest it may take: the samples at the rate, the time it waits for its trigger, and a margin
        // (firmware sent on opening, its USB device found again); with a trigger, its wait is the request's timeout
        // (none for a stream until stopped)
        let stream = req.mode == Mode::Stream;
        let asked_s = match req.mode {
            Mode::Stream => req.duration().unwrap_or(f64::INFINITY),
            _ => req.samples as f64 / req.rate_hz.max(1) as f64,
        };
        let limit = asked_s + req.timeout_s.max(1.0) + OPEN_S;
        let mut stopped_at = None;
        let mut stopped = false;
        let mut timed_out = false;
        let mut asked_again = false;
        let status = loop {
            if let Some(s) = child.try_wait().map_err(|e| Error::Io(e.to_string()))? {
                break s;
            }
            let el = t0.elapsed().as_secs_f64();
            if ctl.stopped() && !stopped {
                stopped = true;
                stopped_at = Some(el);
                interrupt(&mut child, &mut key);
            }
            // (a key not taken: interrupted)
            if keyed && !asked_again && stopped_at.is_some_and(|s| el > s + 10.0) {
                asked_again = true;
                interrupt(&mut child, &mut None);
            }
            // (a stream stopped: its file ended within the time it took to come, and some)
            if el
                > stopped_at
                    .filter(|_| stream)
                    .map_or(limit + if stopped { 10.0 } else { 0.0 }, |s| s * 2.0 + 30.0)
            {
                if !stopped {
                    stopped = true;
                    timed_out = true;
                    interrupt(&mut child, &mut key);
                } else {
                    let _ = child.kill();
                }
            }
            if let Some(r) = ctl.room() {
                // read back whole once it ends: a bit a sample and line, and its changes
                let samples = el * req.rate_hz as f64;
                r.holds((samples * (req.channels.len() as f64 / 8.0 + HELD_BYTES)) as u64);
            }
            ctl.tell(&Progress {
                stage: Stage::Taking,
                elapsed_s: el,
                bytes: std::fs::metadata(&out).map_or(0, |m| m.len()),
                of_bytes: None,
                backlog: 0,
                losses: 0,
            });
            std::thread::sleep(Duration::from_millis(50));
        };
        let err = err.join().unwrap_or_default();
        talk::note("sigrok", &format!("its messages: {err}"));
        let _ = out_text.join();
        let read = if out.is_file() {
            std::fs::File::open(&out)
                .map_err(|e| e.to_string())
                .and_then(wireskein_io::sr::read_from)
        } else {
            Err("no file written".into())
        };
        let _ = std::fs::remove_dir_all(&dir);
        let cap = match read {
            Ok(c) => c,
            // a trigger that never came: killed at the timeout, or sigrok-cli's own wait ended with nothing written
            Err(_) if req.trigger.is_some() && (timed_out || (!stopped && status.success())) => {
                return Err(Error::Timeout(format!(
                    "{}: no trigger came{}",
                    self.tool.name,
                    if timed_out {
                        format!(" in {} s (--timeout)", req.timeout_s)
                    } else {
                        " (sigrok-cli stopped waiting)".into()
                    }
                )));
            }
            Err(_) if stopped && !timed_out => {
                return Err(Error::Runtime(format!(
                    "{}: stopped before it wrote anything",
                    self.tool.name
                )));
            }
            Err(e) => {
                return Err(Error::Runtime(format!(
                    "{} failed ({}): {}",
                    self.tool.name,
                    status.code().map(|c| c.to_string()).unwrap_or_else(|| "killed".into()),
                    if err.trim().is_empty() {
                        e
                    } else {
                        err.trim().to_string()
                    }
                )));
            }
        };
        let part = cap
            .parts
            .first()
            .ok_or_else(|| Error::Runtime(format!("{}: an empty .sr", self.tool.name)))?;
        let n = part.ticks.max(0) as u64;
        let mut chans = vec![];
        for (name, id) in &req.channels {
            let l = part
                .lines
                .iter()
                .find(|l| &l.name == id)
                .ok_or_else(|| Error::Runtime(format!("{}: line {id} not in its capture", self.tool.name)))?;
            chans.push(Chan::Bits {
                name: name.clone(),
                data: Data::Mem(bits_of(l.initial, &l.edges, n)),
                n,
                step: 1,
                pin: 0,
            });
        }
        for (name, id, _) in &req.analog {
            let a =
                part.analog.iter().find(|a| &a.name == id).ok_or_else(|| {
                    Error::Runtime(format!("{}: analog line {id} not in its capture", self.tool.name))
                })?;
            // µV as unsigned raw values (wireskein-format §4.2), 0 V at 2^31: a negative voltage below it
            let volts = a.volts().unwrap_or_default();
            let data: Vec<u8> = volts
                .iter()
                .map(|v| ((v * 1e6).round() + ANALOG_ZERO as f64).clamp(0.0, u32::MAX as f64) as u32)
                .flat_map(u32::to_le_bytes)
                .collect();
            chans.push(Chan::Analog(Box::new(AnalogChan {
                name: name.clone(),
                data,
                n: volts.len() as u64,
                rate: Ratio::new(a.rate_hz.0 as i128, a.rate_hz.1.max(1) as i128),
                t0: Ratio::new(a.t0_ticks.0 as i128, a.t0_ticks.1.max(1) as i128),
                width: 32,
                value_bits: None,
                zero: Some(ANALOG_ZERO),
                scale_nv: Some(1000),
                unit: "V",
                float: false,
                acquisition: Map::new(),
            })));
        }
        let mut lost = vec![];
        // a stream ends when it is stopped; one that ended by itself before (its device gone, or behind) lost the rest
        if stream && !stopped && (n as f64) < asked_s * req.rate_hz as f64 * 0.99 {
            lost.push(Loss::new(
                0,
                format!(
                    "{} ended by itself after {n} samples{}",
                    self.tool.name,
                    if err.trim().is_empty() {
                        String::new()
                    } else {
                        format!(": {}", err.trim())
                    }
                ),
                true,
            ));
        }
        let mut link = false;
        if !stream && n < req.samples && !(req.fill && (stopped || status.success())) {
            link = !stopped && self.link_lost(&shown);
            lost.push(Loss::new(
                0,
                format!(
                    "{}{} gave {n} of the {} samples asked for{}",
                    if link { LINK_LOST } else { "" },
                    self.tool.name,
                    req.samples,
                    if stopped {
                        " (stopped)".to_string()
                    } else if err.trim().is_empty() {
                        String::new()
                    } else {
                        format!(": {}", err.trim())
                    }
                ),
                true,
            ));
        }
        let mut meta = Map::new();
        let pc: Map<String, Value> = req.channels.iter().map(|(n, id)| (n.clone(), json!(id))).collect();
        meta.insert("probe_channels".into(), Value::Object(pc));
        let mut probe = self.facts();
        let shown_args: Vec<String> = args
            .iter()
            .map(|a| {
                if Path::new(a) == out {
                    "OUT.sr".to_string()
                } else {
                    a.clone()
                }
            })
            .collect();
        probe.insert("command".into(), json!(shown_args));
        if !err.trim().is_empty() {
            probe.insert("stderr".into(), json!(err.trim()));
        }
        if let Some(v) = req.threshold_v {
            probe.insert("threshold_v".into(), json!(v));
        }
        meta.insert("probe".into(), Value::Object(probe));
        if link {
            meta.insert("ended_by".into(), json!("link"));
        }
        let rate = cap.tick_hz;
        Ok(Acquired {
            tick_hz: (rate.0.max(1) as u64, rate.1.max(1) as u64),
            channels: chans,
            meta,
            parts: None,
            lost,
            layout: "timeline".into(),
            temp_dir: None,
            samples: Some(n),
        })
    }
}

/// The samples of the short capture that says how many bytes one takes.
const UNIT_SAMPLES: u64 = 1000;
/// A loss's words when the device's link went (`ended_by: link`), before what sigrok-cli says.
pub(crate) const LINK_LOST: &str = "the device's USB connection was lost; ";
/// How long a stream asked to stop may take: by its key, then by an interrupt, seconds (then killed).
const STOP_S: (f64, f64) = (2.0, 4.0);

/// How long a stream that runs may give nothing before it is taken as stopped by itself, seconds: the timeout, and
/// what 1 MiB of its samples takes (written in lots, few a minute at a low rate).
fn quiet_s(req: &Request, width: usize) -> f64 {
    req.timeout_s.max(5.0) + (1u64 << 20) as f64 / (req.rate_hz.max(1) as f64 * (width / 8) as f64)
}

impl SigrokDevice {
    /// The bytes a sample takes in this device's logic data with these lines (an FX2: 2 with a line past D7), which
    /// raw samples do not say: a short capture's .sr does.
    fn unit_bytes(&self, shown: &Shown, req: &Request) -> Result<usize> {
        let mut q = Request::new(req.channels.clone(), req.rate_hz, UNIT_SAMPLES);
        q.threshold_v = req.threshold_v;
        let dir = tempdir()?;
        let out = dir.join("unit.sr");
        let got = capture_args(&self.spec, shown, &q, Some(&out)).and_then(|args| {
            let limit = UNIT_SAMPLES as f64 / req.rate_hz.max(1) as f64 + OPEN_S;
            run(&self.tool, &args, Duration::from_secs_f64(limit))
        });
        let unit = std::fs::File::open(&out)
            .map_err(|e| e.to_string())
            .and_then(wireskein_io::sr::unit_bytes);
        let _ = std::fs::remove_dir_all(&dir);
        let (_, _, err) = got?;
        match unit {
            Ok(n @ 1..=8) => Ok(n),
            Ok(n) => Err(Error::Runtime(format!(
                "{}: a sample of {n} bytes: up to 8 read",
                self.tool.name
            ))),
            Err(e) => Err(Error::Runtime(format!(
                "{} failed: {}",
                self.tool.name,
                if err.trim().is_empty() { &e } else { err.trim() }
            ))),
        }
    }

    /// A stream of logic lines: sigrok-cli's raw samples taken from its output as they come, through the spool as any
    /// streaming device's. (Not a .sr: sigrok-cli writes the whole zip again for each packet it adds, slower the
    /// longer it runs - its demo at 12 MS/s falls behind within 5 s, and then does not take the key that ends it.)
    fn stream(&self, req: &Request, ctl: &Ctl, shown: &Shown) -> Result<Acquired> {
        let positions: Vec<usize> = req
            .channels
            .iter()
            .map(|(_, id)| {
                let k = shown.logic.iter().position(|l| l == id);
                k.ok_or_else(|| Error::Value(format!("{id}: no such line on this device")))
            })
            .collect::<Result<_>>()?;
        let width = 8 * self.unit_bytes(shown, req)?;
        if let Some(k) = positions.iter().find(|k| **k >= width) {
            return Err(Error::Runtime(format!(
                "{}: samples of {width} bits, line {} not in them",
                self.tool.name, shown.logic[*k]
            )));
        }
        let dir = match req.keep {
            Keep::Losses => None,
            Keep::All => {
                let base = req.spool_dir.clone().unwrap_or_else(std::env::temp_dir);
                Some(stream::temp_dir(&base, ".wireskein-sigrok-stream-")?)
            }
        };
        let got = self.stream_into(req, ctl, shown, (width, positions), dir.as_deref());
        if let (Err(_), Some(d)) = (&got, &dir) {
            let _ = std::fs::remove_dir_all(d);
        }
        got
    }

    fn stream_into(
        &self,
        req: &Request,
        ctl: &Ctl,
        shown: &Shown,
        (width, positions): (usize, Vec<usize>),
        dir: Option<&Path>,
    ) -> Result<Acquired> {
        let nothing = || Error::Runtime(format!("{}: stopped before it wrote anything", self.tool.name));
        if ctl.stopped() {
            return Err(nothing());
        }
        let args = capture_args(&self.spec, shown, req, None)?;
        // `--continuous` runs until a key comes, and /dev/null counts as one at once: a pipe held open here
        let keyed = req.duration().is_none();
        let mut child = spawn(&self.tool, &args, if keyed { Stdio::piped() } else { Stdio::null() })?;
        let mut key = child.stdin.take();
        let mut out = child.stdout.take().expect("piped");
        let mut err = child.stderr.take().expect("piped");
        let err = std::thread::spawn(move || {
            let mut s = String::new();
            let _ = err.read_to_string(&mut s);
            s
        });
        let names: Vec<String> = req.channels.iter().map(|(n, _)| n.clone()).collect();
        let flow = Arc::new(Flow::new(Shape::from_env()));
        let (inlet, outlet) = stream::pipe(flow.clone());
        let taker = match dir {
            None => Taker::Tally(Tally::new(names, Some(width), req.on_loss_stop)),
            Some(d) => Taker::Spool(
                SpoolWorker::start_with(
                    Spool::new(
                        names,
                        positions.iter().map(|&k| k as u16).collect(),
                        (req.rate_hz, 1),
                        Format::Packed { width, positions },
                        req.on_loss_stop,
                        Some(d),
                    ),
                    flow.clone(),
                )
                // nothing dropped here: a host behind makes sigrok-cli wait, which says so itself
                .waits(),
            ),
        };
        let begun = Arc::new(AtomicBool::new(false));
        let begun_in = begun.clone();
        // since when more of a stream that runs is waited for (not while the host is behind)
        let awaited = Arc::new(Mutex::new(None::<Instant>));
        let awaited_in = awaited.clone();
        let reader = std::thread::spawn(move || {
            let mut at = 0u64;
            let wait = |since| *awaited_in.lock().unwrap_or_else(|e| e.into_inner()) = since;
            loop {
                wait((at > 0).then(Instant::now));
                let mut data = vec![0u8; 256 << 10];
                let n = match out.read(&mut data) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                wait(None);
                begun_in.store(true, Ordering::SeqCst);
                data.truncate(n);
                if !inlet.put(Chunk { at, data }) {
                    break;
                }
                at += n as u64;
            }
        });
        // the process: ended when the capture is, or when nothing comes (its trigger, its device), or no more
        let stop = ctl.stop_flag();
        let wait_s = OPEN_S + req.timeout_s.max(1.0);
        let quiet_s = quiet_s(req, width);
        let guard = std::thread::spawn(move || {
            let t0 = Instant::now();
            let mut asked: Option<f64> = None;
            let (mut again, mut late, mut quiet) = (false, false, false);
            loop {
                match child.try_wait() {
                    Ok(None) => {}
                    Ok(Some(s)) => return (s.code(), late, quiet),
                    Err(_) => return (None, late, quiet),
                }
                let el = t0.elapsed().as_secs_f64();
                match asked {
                    None => {
                        late = !begun.load(Ordering::SeqCst) && el > wait_s;
                        let since = *awaited.lock().unwrap_or_else(|e| e.into_inner());
                        let stop = stop.load(Ordering::SeqCst);
                        quiet = !stop && since.is_some_and(|t| t.elapsed().as_secs_f64() > quiet_s);
                        if late || quiet || stop {
                            asked = Some(el);
                            interrupt(&mut child, &mut key);
                        }
                    }
                    Some(s) if el > s + STOP_S.1 => {
                        let _ = child.kill();
                    }
                    Some(s) if el > s + STOP_S.0 && !again => {
                        again = true;
                        interrupt(&mut child, &mut None);
                    }
                    _ => {}
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        let until = Until {
            deadline: None,
            of_bytes: req
                .duration()
                .map(|d| (d * req.rate_hz as f64) as u64 * (width / 8) as u64),
            stage: Stage::Taking,
            on_loss_stop: req.on_loss_stop,
        };
        let got = stream::collect(&outlet, taker, &until, ctl, || None);
        // (an error of the spool's: nobody reads any more, the process is ended too)
        if got.is_err() {
            ctl.stop();
        }
        drop(outlet);
        let _ = reader.join();
        let (code, late, quiet) = guard.join().unwrap_or((None, false, false));
        let err = err.join().unwrap_or_default();
        talk::note("sigrok", &format!("its messages: {err}"));
        let (got, err) = (got?, err.trim());
        let samples = got.bytes / (width / 8) as u64;
        if samples == 0 {
            return Err(match (late, &req.trigger) {
                (true, Some(_)) => Error::Timeout(format!(
                    "{}: no trigger came in {} s (--timeout)",
                    self.tool.name, req.timeout_s
                )),
                (true, None) => Error::Timeout(format!("{}: no samples came in {wait_s} s", self.tool.name)),
                _ if ctl.stopped() => nothing(),
                _ => Error::Runtime(format!(
                    "{} failed ({}): {}",
                    self.tool.name,
                    code.map_or("killed".into(), |c| c.to_string()),
                    if err.is_empty() { "no samples came" } else { err }
                )),
            });
        }
        let mut lost = got.lost;
        let mut link = false;
        // it ends when it is stopped; one that ended by itself before (its device gone, or behind) lost the rest
        let asked = req.duration().map_or(f64::INFINITY, |d| d * req.rate_hz as f64);
        if !ctl.stopped() && (samples as f64) < asked * 0.99 {
            link = self.link_lost(shown);
            let mut l = Loss::new(
                got.parts.len() as i64 - 1,
                format!(
                    "{}{} {} after {samples} samples{}",
                    if link { LINK_LOST } else { "" },
                    self.tool.name,
                    if quiet {
                        format!("gave no more in {quiet_s:.0} s and was ended")
                    } else {
                        "ended by itself".into()
                    },
                    if err.is_empty() {
                        String::new()
                    } else {
                        format!(": {err}")
                    }
                ),
                true,
            );
            l.at_tick = got.tally.is_some().then_some(samples as i64);
            lost.push(l);
        }
        let mut meta = Map::new();
        let pc: Map<String, Value> = req.channels.iter().map(|(n, id)| (n.clone(), json!(id))).collect();
        meta.insert("probe_channels".into(), Value::Object(pc));
        let mut probe = self.facts();
        probe.insert("command".into(), json!(args));
        if !err.is_empty() {
            probe.insert("stderr".into(), json!(err));
        }
        if let Some(v) = req.threshold_v {
            probe.insert("threshold_v".into(), json!(v));
        }
        meta.insert("probe".into(), Value::Object(probe));
        meta.insert(
            "stream".into(),
            json!({"duration_s": req.duration(), "on_loss": if req.on_loss_stop { "stop" } else { "continue" },
                   "frames": got.chunks, "bytes": got.bytes, "read_s": (got.read_s * 1000.0).round() / 1000.0,
                   "stopped": got.stopped, "keep": req.keep.name(), "flow": flow.report()}),
        );
        if let Some(t) = got.tally {
            meta.insert("tally".into(), t);
        }
        if link {
            meta.insert("ended_by".into(), json!("link"));
        }
        Ok(Acquired {
            tick_hz: (req.rate_hz, 1),
            channels: got.parts.first().map(|p| p.channels.clone()).unwrap_or_default(),
            meta,
            parts: Some(got.parts),
            lost,
            layout: "timeline".into(),
            temp_dir: dir.map(Path::to_path_buf),
            samples: None,
        })
    }
}

fn tempdir() -> Result<PathBuf> {
    let base = std::env::temp_dir();
    for k in 0..1000u32 {
        let d = base.join(format!("wireskein-sigrok-{}-{k}", std::process::id()));
        if std::fs::create_dir(&d).is_ok() {
            return Ok(d);
        }
    }
    Err(Error::Io(format!("no temporary directory in {}", base.display())))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHOW_WCH: &str = "Driver functions:\n    Logic analyzer\nScan options:\n    conn\n\
wch-ch32h417-libusb:conn=usb/4-1.4.3 - CH32H417 WeAct Studio Logic Analyzer V2 [S/N: b5e3] with 16 channels: D0 D1 D2 D3 D4 D5 D6 D7 D8 D9 D10 D11 D12 D13 D14 D15\n\
Channel groups:\n    Logic: channels D0 D1 D2 D3 D4 D5 D6 D7 D8 D9 D10 D11 D12 D13 D14 D15\n\
Supported configuration options across all channel groups:\n    continuous: on, off\n    limit_samples: 0 (current)\n\
    samplerate - supported samplerates:\n      200 MHz (current)\n      156.25 MHz\n      4 MHz\n\
    Supported triggers: 0 1 r f e \n    captureratio: 0 (current)\n\
    voltage_threshold: 0.60-0.60, 1.00-1.00 (current), 1.50-1.50\n    usb_version:  - supported values:\n      2\n      3 (current)\n";

    const SHOW_DEMO: &str = "demo - Demo device with 13 channels: D0 D1 D2 D3 D4 D5 D6 D7 A0 A1 A2 A3 A4\n\
Channel groups:\n    Logic: channels D0 D1 D2 D3 D4 D5 D6 D7\n    Analog: channels A0 A1 A2 A3 A4\n    A0: channel A0\n\
Supported configuration options across all channel groups:\n    continuous: on, off\n\
    samplerate (1 Hz - 1 GHz in steps of 1 Hz)\n    Supported triggers: 0 1 r f e \n    captureratio: 20 (current)\n";

    #[test]
    fn a_sigrok_cli_is_looked_for_where_its_installer_puts_it() {
        let base = PathBuf::from(if cfg!(windows) {
            r"C:\Program Files"
        } else {
            "/home/someone"
        });
        let got = usual_places(std::slice::from_ref(&base));
        let want = if cfg!(windows) {
            base.join("sigrok").join("sigrok-cli").join("sigrok-cli.exe")
        } else {
            base.join(".local/bin/sigrok-cli")
        };
        assert!(got.contains(&want), "{got:?}");
    }

    /// No sigrok-cli at all: no device, not a failure (the app said so in red to everyone who has none).
    #[test]
    fn no_sigrok_cli_is_no_failure() {
        let none = Sigrok::new(vec![]);
        assert!(none.list().unwrap().is_empty());
        assert!(none.open("fx2lafw", &Open::new("test")).is_err());
    }

    #[test]
    fn a_scan_names_each_device_with_its_spec_serial_and_lines() {
        let s = parse_scan(
            "The following devices were found:\ndemo - Demo device with 8 channels: D0 D1 D2 D3 D4 D5 D6 D7\n\
             fx2lafw:conn=3.40 - Saleae Logic [S/N: Saleae Logic] with 8 channels: D0 D1 D2 D3 D4 D5 D6 D7\n",
        );
        assert_eq!(s.len(), 2);
        assert_eq!(s[1].spec, "fx2lafw:conn=3.40");
        assert_eq!(s[1].label, "Saleae Logic");
        assert_eq!(s[1].serial.as_deref(), Some("Saleae Logic"));
        assert_eq!(s[1].channels.len(), 8);
    }

    #[test]
    fn a_shown_device_gives_its_lines_rates_triggers_and_thresholds() {
        let s = parse_show(SHOW_WCH);
        assert_eq!(s.logic.len(), 16);
        assert_eq!(s.rates, vec![4_000_000, 156_250_000, 200_000_000]);
        assert_eq!(s.triggers, vec!["low", "high", "rise", "fall", "both"]);
        assert!(s.captureratio);
        assert_eq!(
            s.thresholds.iter().map(|t| t.1).collect::<Vec<_>>(),
            vec![0.6, 1.0, 1.5]
        );
        let c = caps_of(&s, known("demo"));
        assert_eq!(c.max_rate(16, false), Some(200_000_000));
        let d = parse_show(SHOW_DEMO);
        assert_eq!((d.logic.len(), d.analog.len()), (8, 5));
        assert_eq!(d.range, Some((1, 1_000_000_000)));
    }

    /// An FX2 sends its samples over USB as it takes them: 24 MS/s on D0 to D7, 12 with a line past them on; a device
    /// with a memory of its own says so, its size only where known; an unknown driver counts as sending them.
    #[test]
    fn a_driver_says_whether_its_samples_cross_usb_as_they_are_taken() {
        let ids: Vec<String> = (0..16).map(|k| format!("D{k}")).collect();
        let s = Shown {
            logic: ids.clone(),
            rates: vec![1_000_000, 6_000_000, 12_000_000, 16_000_000, 24_000_000],
            captureratio: true,
            ..Shown::default()
        };
        let c = caps_of(&s, known("fx2lafw:conn=3.40"));
        assert!(c.live(Mode::OneShot) && c.memory.is_none() && c.pretrigger());
        let most = |on: &[&str]| c.ceiling(Mode::OneShot, c.count(on.iter().copied()), false).unwrap();
        assert_eq!(most(&["D0", "D7"]), 24_000_000);
        assert_eq!(most(&["D8"]), 12_000_000);
        let mut r = Request::new(vec![("A".into(), "D8".into())], 24_000_000, 1_000_000_000);
        let e = c.check_field(&r).unwrap_err();
        assert!(e.reason.contains("12000000") && e.reason.contains("D8"), "{}", e.reason);
        r.rate_hz = 12_000_000;
        c.check_field(&r).unwrap();
        // a memory of a size not known refuses no length
        let c = caps_of(&s, known("ols"));
        assert!(!c.live(Mode::OneShot) && c.memory.as_ref().unwrap().samples_for(8).is_none());
        c.check_field(&r).unwrap();
        let c = caps_of(&s, known("kingst-la2016"));
        assert_eq!(c.memory.unwrap().samples_for(16), Some(64 << 20));
        assert!(caps_of(&s, known("some-new-one")).live(Mode::OneShot));
        // by how many lines, whichever they are
        let l16 = Shown {
            rates: vec![100_000_000],
            ..s
        };
        let c = caps_of(&l16, known("saleae-logic16"));
        assert_eq!(c.max_rate(c.count(["D15"].into_iter()), false), Some(100_000_000));
        assert_eq!(c.max_rate(9, false), Some(32_000_000));
    }

    #[test]
    fn a_capture_command_names_its_rate_lines_trigger_ratio_and_threshold() {
        let s = parse_show(SHOW_WCH);
        let mut req = Request::new(
            vec![("CLK".into(), "D0".into()), ("DAT".into(), "D3".into())],
            4_000_000,
            1000,
        );
        req.trigger = Some(("CLK".into(), "fall".into()));
        req.pretrigger = Some(250);
        req.threshold_v = Some(1.0);
        caps_of(&s, known("demo")).check(&req).unwrap();
        let a = capture_args("wch-ch32h417-libusb", &s, &req, Some(Path::new("o.sr"))).unwrap();
        let j = a.join(" ");
        assert!(j.contains("samplerate=4000000"), "{j}");
        assert!(j.contains("voltage_threshold=1.00-1.00"), "{j}");
        assert!(j.contains("captureratio=25"), "{j}");
        assert!(j.contains("-C D0,D3"), "{j}");
        assert!(j.contains("-t D0=f -w"), "{j}");
        req.rate_hz = 5_000_000;
        assert!(caps_of(&s, known("demo")).check(&req).is_err());
    }

    #[test]
    fn analog_lines_among_the_logic_ones_are_taken_as_analog() {
        let s = parse_show(SHOW_DEMO);
        let mut req = Request::new(
            vec![
                ("V".into(), "A0".into()),
                ("CLK".into(), "D0".into()),
                ("W".into(), "A2".into()),
            ],
            1_000_000,
            1000,
        );
        req.analog.push(("U".into(), "A1".into(), Some(3)));
        let r = analog_among(&req, &s);
        assert_eq!(r.channels, vec![("CLK".to_string(), "D0".to_string())]);
        assert_eq!(
            r.analog,
            vec![
                ("U".to_string(), "A1".to_string(), Some(3)),
                ("V".to_string(), "A0".to_string(), None),
                ("W".to_string(), "A2".to_string(), None)
            ]
        );
        caps_of(&s, known("demo")).check(&r).unwrap();
        assert!(caps_of(&s, known("demo")).check(&req).is_err());
        let a = capture_args("demo", &s, &r, Some(Path::new("o.sr"))).unwrap().join(" ");
        assert!(a.contains("-C D0,A1,A0,A2"), "{a}");
        let only_logic = Request::new(vec![("CLK".into(), "D0".into())], 1_000_000, 1000);
        assert_eq!(analog_among(&only_logic, &s).channels, only_logic.channels);
    }

    #[test]
    fn an_address_takes_its_tool_after_a_question_mark() {
        assert_eq!(
            parse_address("fx2lafw:conn=3.40?cli=u3").unwrap(),
            ("fx2lafw:conn=3.40".into(), Some("u3".into()))
        );
        assert_eq!(parse_address("demo").unwrap(), ("demo".into(), None));
        assert!(parse_address("demo?x=1").is_err());
        assert!(parse_address("").is_err());
    }

    #[test]
    fn tools_are_added_to_and_taken_out_of_their_file() {
        let d = std::env::temp_dir().join(format!("wireskein-sigrok-tools-{}", std::process::id()));
        let f = d.join("sigrok-cli.json");
        let exe = std::env::current_exe().unwrap();
        let t = add_tool(&f, &exe, Some("mine")).unwrap();
        assert_eq!(load_tools_file(&f).unwrap(), vec![t]);
        assert!(add_tool(&f, &exe, Some("mine")).is_err());
        assert!(add_tool(&f, &d.join("none"), None).is_err());
        assert!(add_tool(&f, &exe, Some("a b")).is_err());
        remove_tool(&f, "mine").unwrap();
        assert!(load_tools_file(&f).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&d);
        assert_eq!(with_cli("fx2lafw:conn=3.4?cli=a", Some("b")), "fx2lafw:conn=3.4?cli=b");
        assert_eq!(with_cli("fx2lafw?cli=a", None), "fx2lafw");
    }

    #[test]
    fn changes_become_bits() {
        assert_eq!(bits_of(0, &[2, 5], 10), vec![0b0001_1100, 0]);
        assert_eq!(bits_of(1, &[3], 9), vec![0b0000_0111, 0]);
    }

    #[test]
    fn a_tool_is_named_by_its_file_unless_named() {
        assert_eq!(
            Tool::new("/opt/x/u3logicanalyzer-cli", None).name,
            "u3logicanalyzer-cli"
        );
        assert_eq!(Tool::new("/opt/x/u3logicanalyzer-cli", Some("u3")).name, "u3");
    }

    /// Through the sigrok-cli on PATH's demo driver, when there is one (no hardware).
    #[test]
    fn the_demo_through_sigrok_cli() {
        let Some(p) = on_path(PATH_TOOL) else { return };
        let reg = wireskein_capture::Registry::new().with(Box::new(Sigrok::new(vec![Tool::new(p, Some(PATH_TOOL))])));
        let req = Request::new(
            vec![("A".into(), "D0".into()), ("B".into(), "D1".into())],
            1_000_000,
            4000,
        );
        let got = reg
            .capture("sigrok:demo", &req, &Open::new("test"), &Ctl::new())
            .unwrap();
        assert_eq!(got.samples, Some(4000));
        assert!(got.lost.is_empty());
        assert_eq!(got.channels.len(), 2);
        assert_eq!(got.meta["probe"]["sigrok_cli"], json!("sigrok-cli"));
    }

    /// A sigrok-cli stood in for by a script: with `--continuous` it takes until its input has something to read (a
    /// key; at once from /dev/null, as sigrok-cli 0.7.2 does); its samples (D0 and D1 clocks, `n` of them) on its output,
    /// the half of them at its end, or in the .sr made before; with `--samples` or `alone` it ends by itself.
    #[cfg(unix)]
    fn stand_in(name: &str, n: usize, alone: bool) -> (PathBuf, SigrokDevice) {
        use std::io::Write;
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("wsk-sigrok-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut z = zip::ZipWriter::new(std::fs::File::create(dir.join("made.sr")).unwrap());
        let meta = "[global]\nsigrok version=0.5.2\n\n[device 1]\ncapturefile=logic-1\ntotal probes=2\nsamplerate=1 MHz\n\
                    total analog=0\nprobe1=D0\nprobe2=D1\nunitsize=1\n";
        let bits: Vec<u8> = (0..n).map(|k| (k & 3) as u8).collect();
        for (f, d) in [
            ("version", b"2" as &[u8]),
            ("metadata", meta.as_bytes()),
            ("logic-1-1", &bits),
        ] {
            z.start_file(f, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(d).unwrap();
        }
        z.finish().unwrap();
        let cli = dir.join("sigrok-cli");
        let text = format!(
            "#!/usr/bin/env python3\n\
             import select, shutil, sys\n\
             dir = '{}'\n\
             def key(s):\n    return select.select([sys.stdin], [], [], s)[0]\n\
             raw = 'binary' in sys.argv\n\
             bits = bytes(k & 3 for k in range({n}))\n\
             def end():\n\
             \x20   if not raw:\n        shutil.copy(dir + '/made.sr', sys.argv[-1])\n\
             \x20   else:\n        sys.stdout.buffer.write(bits[{n} // 2:])\n        sys.stdout.flush()\n\
             \x20   sys.exit(0)\n\
             if '--scan' in sys.argv:\n    print('fx2lafw:conn=3.95 - Saleae Logic with 2 channels: D0 D1')\n    sys.exit(0)\n\
             open(dir + '/args', 'w').write(' '.join(sys.argv[1:]))\n\
             if raw:\n    sys.stdout.buffer.write(bits[:{n} // 2])\n    sys.stdout.flush()\n\
             if '--samples' in sys.argv or {}:\n    end()\n\
             if key(0):\n    sys.exit(0)\n\
             open(dir + '/began', 'w')\n\
             key(None)\n\
             end()\n",
            dir.display(),
            if alone { "True" } else { "False" },
        );
        std::fs::write(&cli, text).unwrap();
        std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o755)).unwrap();
        let ids: Vec<String> = ["D0", "D1"].map(String::from).to_vec();
        let dev = SigrokDevice {
            tool: Tool::new(&cli, Some("stand-in")),
            spec: "fx2lafw".into(),
            shown: Some(Shown {
                logic: ids,
                rates: vec![1_000_000, 24_000_000],
                continuous: true,
                ..Shown::default()
            }),
        };
        (dir, dev)
    }

    /// A device whose place on USB changed (plugged in again, its link back) is the only one like it now, never one of
    /// several, nor another when it was seen before.
    #[test]
    fn a_device_that_moved_on_usb_is_found_again() {
        assert_eq!(by_place("fx2lafw:conn=3.90"), Some("fx2lafw"));
        for s in [
            "fx2lafw",
            "fx2lafw:conn=0925.3881",
            "wch:conn=usb/4-1.4",
            "ols:conn=/dev/ttyACM0",
        ] {
            assert_eq!(by_place(s), None, "{s}");
        }
        let now = parse_scan(
            "fx2lafw:conn=3.108 - CWAV USBee AX [S/N: CWAV USBee AX] with 9 channels: D0 D1 D2 D3 D4 D5 D6 D7 A0\n\
             fx2lafw:conn=3.95 - Saleae Logic [S/N: Saleae Logic] with 8 channels: D0 D1 D2 D3 D4 D5 D6 D7\n",
        );
        let was = Scanned {
            spec: "fx2lafw:conn=3.90".into(),
            ..now[1].clone()
        };
        let at = |now: &[Scanned], was: Option<&Scanned>| found_again(now, "fx2lafw", was).map(|d| d.spec.clone());
        assert_eq!(at(&now, Some(&was)).as_deref(), Some("fx2lafw:conn=3.95"));
        assert_eq!(at(&now, None), None);
        assert_eq!(at(&now[..1], Some(&was)), None);
        assert_eq!(at(&now[..1], None).as_deref(), Some("fx2lafw:conn=3.108"));
    }

    /// The sigrok-cli of this computer, its demo device (no hardware): a stream until stopped, at a rate its .sr
    /// falls behind at, ends at once when stopped with all it took; lines past the first byte in 2-byte samples.
    #[test]
    #[cfg(unix)]
    #[ignore = "needs sigrok-cli"]
    fn sigrok_cli_s_demo_is_taken_until_stopped() {
        let mut dev = SigrokDevice {
            tool: Tool::new(Path::new(PATH_TOOL), None),
            spec: "demo:logic_channels=16:analog_channels=0".into(),
            shown: None,
        };
        let mut q = Request::new(
            vec![("A".into(), "D0".into()), ("B".into(), "D9".into())],
            12_000_000,
            0,
        );
        q.mode = Mode::Stream;
        q.duration_s = Some(wireskein_capture::soft::UNTIL_STOPPED_S);
        let ctl = Ctl::new();
        let (c2, asked) = (ctl.clone(), Arc::new(Mutex::new(None)));
        let a2 = asked.clone();
        let ctl2 = ctl.clone().hearing(move |p| {
            if p.elapsed_s > 8.0 && !c2.stopped() {
                *a2.lock().unwrap() = Some(Instant::now());
                c2.stop();
            }
        });
        let a = dev.capture(&q, &ctl2).unwrap();
        let took = asked.lock().unwrap().unwrap().elapsed().as_secs_f64();
        let p = a.all_parts();
        let n = p[0].samples.unwrap();
        println!(
            "{n} samples, ended {took:.2} s after the stop, {:?}, {}",
            a.lost, a.meta["stream"]
        );
        assert!(
            p.len() == 1 && a.lost.is_empty() && n > 85_000_000 && n < 100_000_000,
            "{n}"
        );
        a.discard();
        // a length of its own
        (q.rate_hz, q.duration_s) = (1_000_000, Some(1.5));
        let a = dev.capture(&q, &Ctl::new()).unwrap();
        let n = a.all_parts()[0].samples.unwrap();
        assert!(
            a.lost.is_empty() && (1_480_000..1_600_000).contains(&n),
            "{n} {:?}",
            a.lost
        );
        a.discard();
    }

    /// Until stopped: sigrok-cli runs open-ended, a stop ends it with what it took, and that is no loss; one that
    /// ends by itself lost the rest. A one-shot stopped short says so, unless its length was only the most wanted.
    #[test]
    #[cfg(unix)]
    fn a_capture_until_stopped_keeps_what_it_took_and_lost_nothing() {
        let mut q = Request::new(vec![("A".into(), "D0".into()), ("B".into(), "D1".into())], 1_000_000, 0);
        q.mode = Mode::Stream;
        q.duration_s = Some(wireskein_capture::soft::UNTIL_STOPPED_S);
        let (dir, mut dev) = stand_in("stop", 4000, false);
        assert_eq!(dev.caps().unwrap().modes, [Mode::OneShot, Mode::Stream]);
        // stopped once it runs
        let ctl = Ctl::new();
        let (c2, began) = (ctl.clone(), dir.join("began"));
        let ctl2 = ctl.clone().hearing(move |_| {
            if began.is_file() {
                c2.stop();
            }
        });
        let a = dev.capture(&q, &ctl2).unwrap();
        // every sample, those written at its end too, each line its bit
        let all = |a: &Acquired| {
            let p = a.all_parts();
            assert_eq!(
                (p.len(), p[0].samples, a.lost.len()),
                (1, Some(4000), 0),
                "{:?}",
                a.lost
            );
            for (k, c) in p[0].channels.iter().enumerate() {
                let Chan::Bits { data, .. } = c else { panic!("bits") };
                let b = data.bytes().unwrap();
                assert!((0..4000).all(|j| (b[j / 8] >> (j % 8)) & 1 == (j >> k) as u8 & 1));
            }
        };
        all(&a);
        a.discard();
        let args = std::fs::read_to_string(dir.join("args")).unwrap();
        assert!(args.contains("--continuous") && !args.contains("--samples"), "{args}");
        // the memory it would take read back over what there is: ended the same way
        let _ = std::fs::remove_file(dir.join("began"));
        let began = dir.join("began");
        let room =
            wireskein_capture::room::Room::with(|| None, move || Some(if began.is_file() { 1 } else { 1 << 30 }));
        let ctl = Ctl::new().with_room(std::sync::Arc::new(room));
        let a = dev.capture(&q, &ctl).unwrap();
        assert_eq!(ctl.ended(), Some(wireskein_capture::room::Full::Memory));
        all(&a);
        a.discard();
        let _ = std::fs::remove_dir_all(&dir);

        // it gives half of it, and then nothing: ended, and said
        let (dir, mut dev) = stand_in("quiet", 4000, false);
        q.timeout_s = 1.0;
        let t = Instant::now();
        let a = dev.capture(&q, &Ctl::new()).unwrap();
        assert!((5.0..30.0).contains(&t.elapsed().as_secs_f64()), "{:?}", t.elapsed());
        assert!(
            a.lost.len() == 1 && a.lost[0].reason.contains("gave no more in 6 s"),
            "{:?}",
            a.lost
        );
        a.discard();
        q.timeout_s = 10.0;
        let _ = std::fs::remove_dir_all(&dir);

        // its device gone: it ends by itself
        let (dir, mut dev) = stand_in("alone", 4000, true);
        let a = dev.capture(&q, &Ctl::new()).unwrap();
        assert!(
            a.lost.len() == 1 && a.lost[0].reason.contains("ended by itself"),
            "{:?}",
            a.lost
        );
        assert!(a.meta.get("ended_by").is_none());
        a.discard();
        // its place on USB empty since: its connection was lost
        for (spec, link) in [("fx2lafw:conn=3.90", true), ("fx2lafw:conn=3.95", false)] {
            dev.spec = spec.into();
            let a = dev.capture(&q, &Ctl::new()).unwrap();
            assert_eq!(a.meta.get("ended_by").is_some_and(|v| v == "link"), link, "{spec}");
            assert_eq!(
                a.lost[0].reason.contains("USB connection was lost"),
                link,
                "{:?}",
                a.lost
            );
            a.discard();
        }
        dev.spec = "fx2lafw".into();
        // fewer samples than asked: a loss; than the most wanted: not
        (q.mode, q.duration_s, q.samples) = (Mode::OneShot, None, 5000);
        assert_eq!(dev.capture(&q, &Ctl::new()).unwrap().lost.len(), 1);
        q.fill = true;
        assert_eq!(dev.capture(&q, &Ctl::new()).unwrap().lost.len(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
