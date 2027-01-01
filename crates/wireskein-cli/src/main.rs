//! `wireskein-rs`: WireSkein's command line in plain Rust (bench/notes/2026-11-24-rust-plan.ja.md §3, R5), the
//! subcommands of `wireskein` (src/wireskein/cli.py) with the same arguments, output, messages and exit codes:
//!
//!     wireskein-rs analyze CAPTURE [--mode final|all|select] [--select PATH ...] [--hint NAMES|JSON|@FILE]
//!                  [--alternatives] [--depth transport|frames|protocol|device] [--out FILE] [--threshold N=V ...]
//!                  [--window FROM TO] [--segment PATH [--markers JSON] [--events]] [--split S|off] [--items FILE]
//!                  [--pins A,B] [--part K]
//!     wireskein-rs decode CAPTURE --spec JSON|@FILE|FILE [--out FILE] [--split S|off] [--items FILE] [--pins A,B]
//!     wireskein-rs segments CAPTURE [--hint H] [--threshold N=V ...] [--markers JSON] [--results] [--events]
//!                  [--out FILE]
//!     wireskein-rs verify RUN_DIR [--junit FILE] [--json FILE] [--log] [--allow-unchecked] [-v] [--mark]
//!     wireskein-rs survey CAPTURE [--part K] [--pins A,B] [--bins N] [--top N] [--plan] [--split S] [--json]
//!                  [--out FILE]
//!     wireskein-rs convert IN... [-o] OUT [--from S] [--to S] [--pins A,B] [--part K] [--every S]
//!     wireskein-rs info FILE.wireskein
//!     wireskein-rs states FILE|RUN_DIR [--section GLOB] [--pin P ...] [--part K] [--tol X] [--min-periods N]
//!                  [--max-odd N] [--json]
//!     wireskein-rs annotate FILE [--save] [--hint H] [--threshold N=V ...]
//!     wireskein-rs align FILE --reference LOGIC --via CH [--to OTHER] [--threshold V|LOW,HIGH] [--max-ppm X]
//!                  [--max-offset T] [--apply-to A,B] [--save]
//!     wireskein-rs note FILE.wireskein TEXT [--json] [--kind K]
//!     wireskein-rs attach FILE.wireskein NAME [SRC | --text TEXT] [--replace]
//!     wireskein-rs capture --source oep:ADDRESS --channels NAME=ID[/MODE:D],... --rate R (--samples N |
//!                  --mode stream --duration T | --mode repeat --segments K --samples N) [--trigger NAME:KIND]
//!                  [--pretrigger N] [--arm pretrigger|now] [--timeout S] [--on-loss stop|continue]
//!                  [--glitch-filter NS] [--note TEXT] -o OUT
//!     wireskein-rs capture --source KIND:ADDRESS --channels ... --rate R --soft-trigger SPEC [--pretrigger N|T]
//!                  (--post N|T | --samples N) [--segments K (0: until --duration)] [--duration T] -o OUT
//!     wireskein-rs mcp [--file PATH] [--timeout S]
//!     wireskein-rs --version
//!     wireskein-rs --definitions DIR ... SUBCOMMAND ...   (a definitions directory: devices/, protocols/, markers/)
//!
//! The analysis is the Rust core's (wireskein-core), the rest wireskein-analysis, wireskein-io and wireskein-verify;
//! a definitions directory's protocol tables run by the core's `declared` after the engine, its marker dialects read
//! as the apps read them (`wireskein_view::drafts::dialect_value`), and by verify's checks of a protocol of one's own.
//! Not here (Python's only, `wireskein`): gui; capture from a probe the Rust OEP client does not open (a broker,
//! `tcp://HOST` without a port).

mod analyze;
mod capture;
mod files;
mod given;
mod gui;
mod image;
mod interrupt;
mod mcp;
mod measure;
mod notes;
mod summary;
mod views;

use std::process::ExitCode;

const PROG: &str = "wireskein-rs";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// What the definitions directories given hold (WIRESKEIN_DEFINITIONS, then --definitions), read once by main.
pub struct Definitions {
    /// each one's `devices/`
    pub device_dirs: Vec<String>,
    /// their protocol tables (`protocols/*.toml`, each directory's in its order: `{"path", "text"}`), read and
    /// checked as they were added (Python's `plugins.add_definitions`)
    pub tables: Vec<serde_json::Value>,
    /// their marker dialects (`markers/*.toml`) after WireSkein's own, as `wireskein_analysis::segments::dialects`
    /// takes them (Python's `markers.load_dialects`: one of the same name later in place of the one before); why
    /// not, when one is not read (said by the subcommand that reads them, as Python's)
    pub dialects: Result<serde_json::Value, String>,
}

impl Default for Definitions {
    fn default() -> Self {
        Definitions {
            device_dirs: vec![],
            tables: vec![],
            dialects: Ok(wireskein_analysis::segments::heading()),
        }
    }
}

static DEFINITIONS: std::sync::OnceLock<Definitions> = std::sync::OnceLock::new();

/// The definitions directories' contents (none given: WireSkein's own alone).
pub fn defs() -> &'static Definitions {
    DEFINITIONS.get_or_init(Definitions::default)
}

/// The device pack directories of the definitions directories given (none: WireSkein's packs only).
pub fn device_dirs() -> &'static [String] {
    &defs().device_dirs
}

/// The hints with what the definitions directories give the core: their device packs (`device_dirs`, read beside
/// `devices`) and their protocol tables (`wireskein_core::declared::HINTS_KEY`, run after the engine); the hints as
/// given when there are none (or the hints are not an object).
pub fn with_device_dirs(hints: &serde_json::Value) -> serde_json::Value {
    let d = defs();
    let mut add = serde_json::Map::new();
    if !d.device_dirs.is_empty() {
        add.insert("device_dirs".into(), serde_json::json!(d.device_dirs));
    }
    if !d.tables.is_empty() {
        add.insert(wireskein_core::declared::HINTS_KEY.into(), serde_json::json!(d.tables));
    }
    match hints {
        _ if add.is_empty() => hints.clone(),
        serde_json::Value::Null => serde_json::Value::Object(add),
        serde_json::Value::Object(m) => {
            let mut m = m.clone();
            m.extend(add);
            serde_json::Value::Object(m)
        }
        _ => hints.clone(),
    }
}

/// The marker dialects for a subcommand that reads marker lines (None: WireSkein's own alone); why not as its error.
pub fn dialects() -> Result<Option<&'static serde_json::Value>, String> {
    match &defs().dialects {
        Ok(v) if v.as_object().is_some_and(|m| m.len() > 1) => Ok(Some(v)),
        Ok(_) => Ok(None),
        Err(e) => Err(e.clone()),
    }
}

/// What the definitions directories hold, read (Python's `plugins.add_definitions` and what reads them): tables at
/// a directory's top are refused, the protocol tables read and checked at once (one in error, or a name declared
/// twice, refuses them all: exit 1), the marker dialects read when a subcommand reads marker lines.
fn definitions(dirs: &[String]) -> Result<Definitions, String> {
    let tomls = |d: &std::path::Path| -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(d)
            .into_iter()
            .flatten()
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "toml"))
            .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().to_string()))
            .collect();
        v.sort();
        v
    };
    let mut out = Definitions::default();
    let mut seen: Vec<std::path::PathBuf> = vec![];
    let mut names: Vec<(String, String)> = vec![];
    let mut dialects = wireskein_analysis::segments::heading();
    let mut dialect_err = None;
    for d in dirs {
        let p = std::path::Path::new(d);
        let Ok(p) = p
            .canonicalize()
            .map_err(|_| ())
            .and_then(|p| if p.is_dir() { Ok(p) } else { Err(()) })
        else {
            return Err(format!("{d}: not a directory"));
        };
        let top = tomls(&p);
        if !top.is_empty() {
            return Err(format!(
                "{d}: protocol tables at its top ({}): a protocol on the wire itself is part of WireSkein's \
                 analysis engine, not an extension point (docs/protocols.md §5)",
                top.join(", ")
            ));
        }
        // (a directory given twice is read once, as Python's)
        if seen.contains(&p) {
            continue;
        }
        seen.push(p.clone());
        for f in tomls(&p.join("protocols")) {
            let path = p.join("protocols").join(&f);
            let at = path.to_string_lossy().to_string();
            let text = std::fs::read_to_string(&path).map_err(|e| format!("{at}: {e}"))?;
            let t = wireskein_core::declared::Declared::parse(&text, &at)?;
            if let Some((_, before)) = names.iter().find(|(n, _)| *n == t.name) {
                return Err(format!("{at}: {} is declared twice ({before})", t.name));
            }
            names.push((t.name.clone(), at.clone()));
            out.tables.push(serde_json::json!({"path": at, "text": text}));
        }
        for f in tomls(&p.join("markers")) {
            let path = p.join("markers").join(&f);
            let at = path.to_string_lossy().to_string();
            let got = std::fs::read_to_string(&path)
                .map_err(|e| format!("{at}: {e}"))
                .and_then(|text| wireskein_view::drafts::dialect_value(&f, &text).map_err(|e| format!("{at}: {e}")));
            match got {
                Ok((name, v)) => {
                    if let Some(m) = dialects.as_object_mut() {
                        m.insert(name, v);
                    }
                }
                Err(e) => {
                    dialect_err.get_or_insert(e);
                }
            }
        }
        let dev = p.join("devices");
        if dev.is_dir() {
            let dev = dev.to_string_lossy().to_string();
            if !out.device_dirs.contains(&dev) {
                out.device_dirs.push(dev);
            }
        }
    }
    out.dialects = match dialect_err {
        Some(e) => Err(e),
        None => Ok(dialects),
    };
    Ok(out)
}

/// The arguments of a subcommand: its positionals, the options with a value (each time given), the flags, the
/// options with a list of values (nargs="*" / 2).
#[derive(Debug, Default)]
pub struct Args {
    pub pos: Vec<String>,
    vals: Vec<(String, String)>,
    flags: Vec<String>,
    lists: Vec<(String, Vec<String>)>,
}

/// What a subcommand takes: options with a value, flags, options with a list ("*": every value up to the next
/// option; a number: that many).
pub struct Takes {
    pub values: &'static [&'static str],
    pub flags: &'static [&'static str],
    pub lists: &'static [(&'static str, Option<usize>)],
}

/// The option of the file to write: the same whichever name it is given by.
const OUT: [&str; 3] = ["-o", "--output", "--out"];
/// The channels to read, by the names a command may have for them.
const LINES: [&str; 3] = ["--pins", "--pin", "--lines"];

impl Args {
    /// The last value given for an option.
    pub fn get(&self, k: &str) -> Option<&str> {
        self.vals.iter().rev().find(|(a, _)| a == k).map(|(_, v)| v.as_str())
    }
    /// Every value given for a repeatable option, in order.
    pub fn all(&self, k: &str) -> Vec<&str> {
        self.vals
            .iter()
            .filter(|(a, _)| a == k)
            .map(|(_, v)| v.as_str())
            .collect()
    }
    pub fn has(&self, k: &str) -> bool {
        self.flags.iter().any(|f| f == k)
    }
    pub fn list(&self, k: &str) -> Option<&[String]> {
        self.lists.iter().rev().find(|(a, _)| a == k).map(|(_, v)| v.as_slice())
    }

    /// The arguments as `takes` reads them (`--opt value` or `--opt=value`).
    pub fn parse(args: &[String], takes: &Takes) -> Result<Args, String> {
        let mut out = Args::default();
        let mut i = 0;
        let is_opt = |s: &str| s.starts_with('-') && s.len() > 1 && s.parse::<f64>().is_err();
        while i < args.len() {
            let a = &args[i];
            i += 1;
            if !is_opt(a) {
                out.pos.push(a.clone());
                continue;
            }
            if a == "-h" || a == "--help" {
                print_usage();
                std::process::exit(0);
            }
            let (mut name, inline) = match a.split_once('=') {
                Some((n, v)) if n.starts_with("--") => (n.to_string(), Some(v.to_string())),
                _ => (a.clone(), None),
            };
            // (the file to write and the channels to read are each one option by three names, in every command)
            for same in [OUT, LINES] {
                if same.contains(&name.as_str())
                    && let Some(own) = takes.values.iter().find(|v| same.contains(v))
                {
                    name = own.to_string();
                }
            }
            // (so are a time range as --window FROM TO and as --from FROM --to TO)
            let window = takes.lists.iter().any(|(k, _)| *k == "--window");
            let from_to = ["--from", "--to"].iter().all(|k| takes.values.contains(k));
            if name == "--window" && from_to && !window {
                let two: Vec<String> = inline.into_iter().chain(args[i..].iter().cloned()).take(2).collect();
                if two.len() < 2 || two.iter().any(|v| is_opt(v)) {
                    return Err("argument --window: expected 2 arguments".into());
                }
                i += 2 - usize::from(a.contains('='));
                out.vals
                    .extend(["--from", "--to"].map(String::from).into_iter().zip(two));
                continue;
            }
            let ranged = window && ["--from", "--to"].contains(&name.as_str());
            if takes.flags.contains(&name.as_str()) {
                if let Some(v) = inline {
                    return Err(format!("argument {name}: ignored explicit argument {v:?}"));
                }
                out.flags.push(name);
            } else if takes.values.contains(&name.as_str()) || ranged {
                let v = match inline {
                    Some(v) => v,
                    None => {
                        let Some(v) = args.get(i).filter(|v| !is_opt(v)) else {
                            let said = match name.as_str() {
                                "--out" => "--out/-o/--output",
                                "-o" => "-o/--output/--out",
                                "--pins" => "--pins/--pin/--lines",
                                "--pin" => "--pin/--pins/--lines",
                                "--lines" => "--lines/--pins/--pin",
                                _ => &name,
                            };
                            return Err(format!("argument {said}: expected one argument"));
                        };
                        i += 1;
                        v.clone()
                    }
                };
                // (a file to write, told before the work and not after it)
                if ["--out", "--items", "--junit", "--json"].contains(&name.as_str())
                    && let Some(why) = no_place(&v)
                {
                    let said = if name == "--out" { "--out/-o/--output" } else { &name };
                    return Err(format!("argument {said}: {why}"));
                }
                out.vals.push((name, v));
            } else if let Some((_, n)) = takes.lists.iter().find(|(k, _)| *k == name) {
                let mut vs: Vec<String> = inline.into_iter().collect();
                while i < args.len() && n.is_none_or(|n| vs.len() < n) && !is_opt(&args[i]) {
                    vs.push(args[i].clone());
                    i += 1;
                }
                if let Some(n) = n
                    && vs.len() != *n
                {
                    return Err(format!("argument {name}: expected {n} arguments"));
                }
                out.lists.push((name, vs));
            } else {
                let lists = takes.lists.iter().map(|(k, _)| *k);
                let mut there: Vec<&str> = takes.flags.iter().chain(takes.values).copied().chain(lists).collect();
                there.retain(|o| o.starts_with("--"));
                there.sort_unstable();
                let near = match name.starts_with("--") {
                    true => wireskein_io::meant(&name, &there),
                    false => String::new(),
                };
                return Err(format!(
                    "unrecognized arguments: {}{near}",
                    if near.is_empty() { a } else { &name }
                ));
            }
        }
        if takes.lists.iter().any(|(k, _)| *k == "--window") {
            match (out.get("--from"), out.get("--to")) {
                (Some(_), None) => return Err("argument --from: needs --to too (or --window FROM TO)".into()),
                (from, Some(to)) => {
                    let w = vec![from.unwrap_or("0").to_string(), to.to_string()];
                    out.lists.push(("--window".into(), w));
                }
                _ => {}
            }
        }
        let written = |k: &str| OUT.contains(&k) || ["--items", "--junit", "--json"].contains(&k);
        let read = out.vals.iter().filter(|(k, _)| !written(k)).map(|(_, v)| v);
        let read: Vec<&String> = out.pos.iter().chain(read).collect();
        let over = out.vals.iter().filter(|(k, _)| written(k));
        if let Some(why) = over.into_iter().find_map(|(_, to)| over_input(to, &read)) {
            return Err(why);
        }
        Ok(out)
    }
}

/// Why this is not run: it would write over a file it reads (Python's `cli._over_input`).
pub fn over_input(to: &str, read: &[&String]) -> Option<String> {
    let real = |p: &str| std::fs::canonicalize(p).ok().filter(|p| p.is_file());
    let at = real(to)?;
    let same = read.iter().any(|r| real(r).is_some_and(|r| r == at));
    same.then(|| format!("{to}: the file it reads is not written over; name another"))
}

/// A subcommand's -h / --help: what it takes, on stdout (exit 0, as argparse's).
fn print_usage() {
    let mut it = std::env::args().skip(1);
    let mut cmd = String::new();
    while let Some(a) = it.next() {
        if a == "--definitions" {
            it.next();
        } else if !a.starts_with("--definitions=") {
            cmd = a;
            break;
        }
    }
    match help_of(&cmd) {
        Some(all) => print!("{}", all.replace("{PROG}", PROG)),
        None => println!("usage: {PROG} {cmd} [options] ..."),
    }
}

/// Why no file can be written there; None: one can (Python's `cli._no_place`).
pub fn no_place(path: &str) -> Option<String> {
    let p = std::path::Path::new(path);
    let folder = match p.parent() {
        Some(d) if !d.as_os_str().is_empty() => d,
        _ => std::path::Path::new("."),
    };
    match () {
        _ if path == "-" => None,
        _ if !folder.is_dir() => Some(format!("{path}: there is no folder {}", folder.display())),
        _ if p.is_dir() => Some(format!("{path}: a directory, not a file")),
        _ if !writable(if p.exists() { p } else { folder }) => {
            Some(format!("{path}: may not be written there (permission denied)"))
        }
        _ => None,
    }
}

#[cfg(unix)]
fn writable(p: &std::path::Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(at) = std::ffi::CString::new(p.as_os_str().as_bytes()) else {
        return true;
    };
    // SAFETY: `at` is a string ended by a NUL, alive over the call
    unsafe { libc::access(at.as_ptr(), libc::W_OK) == 0 }
}

#[cfg(not(unix))]
fn writable(p: &std::path::Path) -> bool {
    p.is_dir() || std::fs::metadata(p).is_ok_and(|m| !m.permissions().readonly())
}

/// The part an option names, from 0 (none given: None); else what is wrong is said.
pub fn part_of(a: &Args, cmd: &str) -> Result<Option<usize>, ExitCode> {
    let Some(v) = a.get("--part") else {
        return Ok(None);
    };
    v.parse().map(Some).map_err(|_| match v.parse::<i64>() {
        Ok(_) => usage_error(cmd, "argument --part: the parts are numbered from 0"),
        Err(_) => usage_error(cmd, &format!("argument --part: invalid int value: '{v}'")),
    })
}

/// `no_place` of a recording, which stdout is no place for.
pub fn no_place_for_recording(path: &str) -> Option<String> {
    match path {
        "-" => Some("-: a recording is written to a file, not to stdout".into()),
        _ => no_place(path),
    }
}

/// A usage error (argparse's): exit 2.
pub fn usage_error(cmd: &str, msg: &str) -> ExitCode {
    let at = if cmd.is_empty() {
        PROG.to_string()
    } else {
        format!("{PROG} {cmd}")
    };
    if !cmd.is_empty() {
        eprintln!("usage: {at} ... (see {at} -h)");
    }
    eprintln!("{at}: error: {msg}");
    ExitCode::from(2)
}

/// A failure of the command (Python's `sys.exit(f"wireskein {cmd}: {e}")`): exit 1.
pub fn fail(cmd: &str, msg: &str) -> ExitCode {
    eprintln!("{PROG} {cmd}: {msg}");
    ExitCode::FAILURE
}

/// A document written to FILE (its length in characters said on stderr, as Python's) or printed.
pub fn emit(text: &str, out: Option<&str>) -> Result<(), String> {
    match out.filter(|f| *f != "-") {
        Some(f) => {
            std::fs::write(f, text).map_err(|e| format!("[Errno] {e}: {f:?}"))?;
            eprintln!("{} bytes -> {f}", text.chars().count());
        }
        None => println!("{text}"),
    }
    Ok(())
}

/// "A,B" -> ["A", "B"] (blanks dropped); None when empty.
pub fn names(v: Option<&str>) -> Option<Vec<String>> {
    let out: Vec<String> = v?
        .split(',')
        .map(|x| x.trim().to_string())
        .filter(|x| !x.is_empty())
        .collect();
    (!out.is_empty()).then_some(out)
}

/// --threshold NAME=V|NAME=LOW,HIGH|NAME=off|off (repeatable) -> which analog channels are read as logic.
pub fn thresholds(items: &[&str]) -> Result<wireskein_analysis::analog::Cuts, String> {
    let mut out = wireskein_analysis::analog::Cuts::default();
    for it in items {
        if *it == "off" {
            out.only = true;
            continue;
        }
        let Some((name, v)) = it.split_once('=') else {
            return Err(format!(
                "--threshold {}: give NAME=V, NAME=LOW,HIGH, NAME=off or off",
                wireskein_io::j::py_str_repr(it)
            ));
        };
        if v == "off" {
            out.off.push(name.to_string());
            continue;
        }
        if v.split(',').any(|x| x.trim().parse::<f64>().is_err()) {
            return Err(format!(
                "--threshold {}: give NAME=V, NAME=LOW,HIGH, NAME=off or off",
                wireskein_io::j::py_str_repr(it)
            ));
        }
        let (lo, hi) = wireskein_analysis::analog::threshold_of(v)?;
        out.at.push((name.to_string(), lo, hi));
    }
    Ok(out)
}

/// A file's text, where an option names one (`@FILE`, `--preset FILE`): one that is not there in words (Python's
/// `cli._text_of`).
pub fn text_of_file(p: &str) -> Result<String, String> {
    std::fs::read_to_string(p).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => format!("{p}: no such file"),
        _ => wireskein_io::attach::os_error(&e, std::path::Path::new(p)),
    })
}

/// --markers: JSON or @file.json (Python's `cli.parse_markers`).
pub fn markers(text: Option<&str>) -> Result<Option<serde_json::Value>, String> {
    let Some(text) = text.filter(|t| !t.is_empty()) else {
        return Ok(None);
    };
    let body = match text.strip_prefix('@') {
        Some(p) => text_of_file(p)?,
        None => text.to_string(),
    };
    serde_json::from_str(&body)
        .map(Some)
        .map_err(|_| r#"--markers: not JSON; give {"pin": "D6", "dialect": "heading"}, or @file.json"#.to_string())
}

/// --hint as Python's `parse_hint` reads it: JSON, @file.json, protocol names ("rvswd", "uart,spi") or buses
/// ("uart(TX,9600)").
pub fn hint(text: Option<&str>) -> Result<serde_json::Value, String> {
    let Some(text) = text.filter(|t| !t.is_empty()) else {
        return Ok(serde_json::Value::Null);
    };
    let body = match text.strip_prefix('@') {
        Some(p) => text_of_file(p)?,
        None => text.to_string(),
    };
    let t = body.trim();
    if t.starts_with('{') || t.starts_with('[') {
        let doc: serde_json::Value = serde_json::from_str(t)
            .map_err(|e| format!("--hint: not JSON ({e}); give JSON, @file.json or protocol names"))?;
        given::hints(&doc, "--hint")?;
        return Ok(doc);
    }
    if let Some(buses) = given::short_spec(t, "--hint")? {
        return serde_json::from_str(&buses.dumps()).map_err(|e| e.to_string());
    }
    let names: Vec<&str> = t.split(',').map(|x| x.trim()).filter(|x| !x.is_empty()).collect();
    if names.is_empty()
        || !names
            .iter()
            .all(|x| x.chars().all(|c| matches!(c, '_' | '.') || c.is_alphanumeric()))
    {
        return Err(format!(
            "--hint: {} is neither JSON nor protocol names, nor buses as i2c(SCL,SDA)",
            wireskein_io::j::py_str_repr(text)
        ));
    }
    given::known_protocols(names.iter().copied(), "--hint")?;
    Ok(serde_json::json!({ "protocols": names }))
}

/// The hints a recording keeps (`view/hints.json`, docs/wireskein-format.md §5.6: its `hints`); None when it keeps
/// none (or not of a format this version reads).
pub fn saved_hints(path: &std::path::Path) -> Option<serde_json::Value> {
    let (_, data) = wireskein_io::markers::entries(path, "view/hints.json")
        .ok()?
        .into_iter()
        .find(|(n, _)| n == "view/hints.json")?;
    let v: serde_json::Value = serde_json::from_slice(&data).ok()?;
    (v["format"] == "wireskein-view-hints/1" && v["hints"].is_object()).then(|| v["hints"].clone())
}

/// The pass conditions a recording keeps (`view/conditions.json`, wireskein-format §5.12); None when it keeps none.
pub fn saved_conditions(path: &std::path::Path) -> Option<wireskein_view::plan::Conditions> {
    let name = wireskein_view::plan::CONDITIONS_ENTRY;
    let (_, data) = wireskein_io::markers::entries(path, name)
        .ok()?
        .into_iter()
        .find(|(n, _)| n == name)?;
    wireskein_view::plan::Conditions::of_bytes(&data)
}

/// --hint as `hint` reads it, or `saved`: the hints the recording keeps (`saved_hints`), none when it keeps none
/// (said on stderr: the analysis goes on unnarrowed).
pub fn hint_or_saved(text: Option<&str>, path: &std::path::Path) -> Result<serde_json::Value, String> {
    if text != Some("saved") {
        return hint(text);
    }
    Ok(saved_hints(path).unwrap_or_else(|| {
        eprintln!("note: no saved hints in {}", path.display());
        serde_json::Value::Null
    }))
}

/// The hints `hint` read, as the document gives them: JSON in its own keys' order.
pub fn hint_j(text: Option<&str>, hints: &serde_json::Value) -> wireskein_io::j::J {
    let body = match text.and_then(|t| t.strip_prefix('@')) {
        Some(p) => std::fs::read_to_string(p).ok(),
        None => text.map(String::from),
    };
    body.and_then(|b| {
        let t = b.trim();
        (t.starts_with('{') || t.starts_with('[')).then(|| wireskein_io::j::J::parse(t).ok())?
    })
    .unwrap_or_else(|| wireskein_io::write::j_of(hints))
}

/// The commands, then each one's options, each after a line `%% COMMAND` (written by tools/cli_help.py from Python's
/// parser).
const HELP: &str = include_str!("help.txt");

/// A command's help; the list of the commands for "".
fn help_of(cmd: &str) -> Option<&'static str> {
    let mut each = HELP.split("%% ").filter_map(|x| x.split_once('\n'));
    Some(each.find(|(name, _)| *name == cmd)?.1)
}

fn help() {
    println!("usage: {PROG} FILE");
    println!("       {PROG} [--definitions DIR] COMMAND ...");
    println!();
    println!("FILE alone is what `summary FILE` says: what the recording holds. The commands:");
    println!();
    println!("{}", help_of("").unwrap_or_default());
    println!("{PROG} COMMAND --help: the command's options.");
    println!(
        "--definitions DIR (repeatable; WIRESKEIN_DEFINITIONS too): a definitions directory's device packs (devices/), \
         protocol tables (protocols/) and marker dialects (markers/)."
    );
    println!(
        "Only in Python's `wireskein`: the screen in a browser (its gui), and capture from a probe only oep-client-python reaches."
    );
}

/// `wireskein verify`: the lines, the summary, the report and JUnit when asked; 1 when the run fails.
/// A directory removed when let go (`verify --checks`' run of its own).
struct TempDir(std::path::PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `verify --checks`: JSON, @FILE or FILE, an array of checks or {"checks": [...]} (run format §2.3; Python's `_checks`).
fn checks_of(text: &str) -> Result<wireskein_verify::J, String> {
    use wireskein_verify::J;
    let bare = !text.trim_start().starts_with(['[', '{']) && std::path::Path::new(text).is_file();
    let file = text.strip_prefix('@').or(bare.then_some(text));
    let body = match file {
        Some(f) => text_of_file(f)?,
        None => text.to_string(),
    };
    let doc = J::parse(&body).map_err(|_| {
        // (why, as the other options of JSON say it)
        let e = match serde_json::from_str::<serde_json::Value>(&body) {
            Err(e) => format!("not JSON: {e}"),
            Ok(_) => "not JSON".into(),
        };
        match file {
            Some(f) => format!("argument --checks: {f}: {e}"),
            None if text.trim_start().starts_with(['[', '{']) => format!("argument --checks: {e}"),
            None => format!("argument --checks: neither JSON nor a file: {text}"),
        }
    })?;
    let doc = match doc.get("checks") {
        J::List(_) if matches!(doc, J::Dict(_)) => doc.get("checks").clone(),
        _ => doc,
    };
    match &doc {
        J::List(cs)
            if cs
                .iter()
                .all(|c| matches!(c, J::Dict(_)) && c.get("kind").s().is_some()) =>
        {
            Ok(doc)
        }
        _ => Err(r#"argument --checks: not a list of checks ([{"kind": ...}, ...] or {"checks": [...]})"#.into()),
    }
}

fn verify_cmd(args: &[String]) -> ExitCode {
    let takes = Takes {
        values: &["--json", "--junit", "--checks", "--suite"],
        flags: &[
            "--log",
            "--allow-unchecked",
            "--mark",
            "-v",
            "--verbose",
            "-q",
            "--quiet",
        ],
        lists: &[],
    };
    let a = match Args::parse(args, &takes) {
        Ok(a) => a,
        Err(e) => return usage_error("verify", &e),
    };
    let [run] = a.pos.as_slice() else {
        return usage_error("verify", "give RUN_DIR (one)");
    };
    let run = std::path::Path::new(run);
    // (a protocol of one's own checked with the definitions directories' tables, as Python's verify reads them)
    wireskein_verify::decoded::set_protocol_tables(defs().tables.clone());
    // one capture against a list of checks: a run of its own in a directory let go after
    let mut tmp = None;
    let at = match a.get("--checks") {
        None if run.is_file() && run.file_name().is_some_and(|n| n != "run.json") => {
            let why = "is a capture, not a run: say what to check with --checks, such as --checks \
                '[{\"kind\": \"uart\", \"pin\": \"TX\", \"text\": \"ok\"}]' (or a file of it)";
            return fail("verify", &format!("{} {why}", run.display()));
        }
        None => run.to_path_buf(),
        Some(text) => {
            if run.is_dir() || run.file_name().is_some_and(|n| n == "run.json") {
                return usage_error("verify", "argument --checks: give a capture file, not a run");
            }
            if !run.is_file() {
                return fail("verify", &format!("{}: no such file", run.display()));
            }
            let kind = wireskein_io::sniff_path(run);
            if a.has("--mark") && kind.is_some_and(|k| k != wireskein_io::Kind::WireSkein) {
                let why =
                    "--mark writes into a WireSkein file, which this is not: make one of it first (wireskein convert)";
                return fail("verify", &format!("{}: {why}", run.display()));
            }
            let checks = match checks_of(text) {
                Ok(c) => c,
                Err(e) => return fail("verify", &e),
            };
            // (a directory of its own: one that is there is another's)
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
            let mark = now.map_or(0, |d| d.as_nanos());
            let dir = std::env::temp_dir().join(format!("wireskein-verify-{}-{mark:x}", std::process::id()));
            if let Err(e) = std::fs::create_dir(&dir)
                .map_err(|e| e.to_string())
                .and_then(|_| wireskein_verify::checks_run(run, &checks, &dir))
            {
                return fail("verify", &e);
            }
            tmp = Some(TempDir(dir.clone()));
            dir
        }
    };
    let mut rep = match wireskein_verify::verify(&at) {
        Ok(r) => r,
        Err(e) => return fail("verify", &e.to_string()),
    };
    if a.has("--mark")
        && let Err(e) = wireskein_verify::mark(&at, &rep)
    {
        return fail("verify", &e.to_string());
    }
    if tmp.take().is_some() {
        wireskein_verify::as_capture(&mut rep, run);
    }
    if !a.has("--log") {
        rep.remove("log");
    }
    let quiet = a.has("-q") || a.has("--quiet");
    for line in wireskein_verify::lines(&rep, !quiet, a.has("-v") || a.has("--verbose")) {
        println!("{line}");
    }
    println!("{}", wireskein_verify::summary_line(&rep));
    if rep.get("results").list().is_empty() {
        eprintln!("note: nothing was checked: the run has no expectations");
    }
    let allow = a.has("--allow-unchecked");
    let write = |f: &str, text: String| -> Result<(), String> {
        if f == "-" {
            println!("{text}");
            Ok(())
        } else {
            std::fs::write(f, text).map_err(|e| format!("{f}: {e}"))
        }
    };
    if let Some(f) = a.get("--json")
        && let Err(e) = write(f, rep.dumps())
    {
        return fail("verify", &e);
    }
    if let Some(f) = a.get("--junit")
        && let Err(e) = write(f, wireskein_verify::junit(&rep, allow, a.get("--suite")))
    {
        return fail("verify", &e);
    }
    if wireskein_verify::failed(&rep, allow) {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

/// Whether a panic is print!'s for a stdout its reader has closed (`wireskein-rs analyze FILE | head`).
fn stdout_closed(e: &(dyn std::any::Any + Send)) -> bool {
    let codes: &[&str] = if cfg!(windows) {
        &["(os error 232)", "(os error 109)"]
    } else {
        &["(os error 32)"]
    };
    e.downcast_ref::<String>()
        .is_some_and(|s| s.starts_with("failed printing to stdout") && codes.iter().any(|c| s.ends_with(c)))
}

/// `--window FROM TO` in seconds, its end after its start (Python's `cli.main`).
fn window_of(a: &Args) -> Result<Option<(f64, f64)>, String> {
    let Some(w) = a.list("--window") else {
        return Ok(None);
    };
    match (time_of(&w[0]), time_of(&w[1])) {
        (Some(x), Some(y)) if y > x => Ok(Some((x, y))),
        (Some(x), Some(y)) => Err(format!("argument --window: its end is not after its start: {x} {y}")),
        _ => Err(format!("argument --window: not a time: {}", w.join(" "))),
    }
}

/// A time of the command line, in seconds: a number, or one with its unit ("1.5ms", "300us"; Python's `cli._time`).
fn time_of(t: &str) -> Option<f64> {
    let x = t
        .trim()
        .parse::<f64>()
        .ok()
        .or_else(|| wireskein_analysis::seconds(t))?;
    x.is_finite().then_some(x)
}

/// Every command, in the order Python's `--help` lists them.
const COMMANDS: [&str; 18] = [
    "analyze", "decode", "segments", "verify", "survey", "convert", "capture", "gui", "mcp", "states", "measure",
    "image", "summary", "info", "note", "attach", "annotate", "align",
];

fn main() -> ExitCode {
    // the reader of stdout gone: no more to say, and no fault of the command's. Ended quietly, with the code a shell
    // gives a program SIGPIPE ends (141)
    let told = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |p| {
        if !stdout_closed(p.payload()) {
            told(p)
        }
    }));
    match std::panic::catch_unwind(run) {
        Ok(code) => code,
        Err(e) if stdout_closed(e.as_ref()) => ExitCode::from(141),
        Err(_) => ExitCode::from(101),
    }
}

fn run() -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    // --definitions DIR before the subcommand (Python's global option), after the environment's directories
    let mut defs: Vec<String> = std::env::var("WIRESKEIN_DEFINITIONS")
        .unwrap_or_default()
        .split(if cfg!(windows) { ';' } else { ':' })
        .filter(|x| !x.is_empty())
        .map(String::from)
        .collect();
    while let Some(a) = args.first() {
        if let Some(d) = a.strip_prefix("--definitions=") {
            defs.push(d.to_string());
            args.remove(0);
        } else if a == "--definitions" {
            if args.len() < 2 || args[1].starts_with('-') {
                return usage_error("", "argument --definitions: expected one argument");
            }
            defs.push(args[1].clone());
            args.drain(..2);
        } else {
            break;
        }
    }
    if !defs.is_empty() {
        // (through the environment too, as Python's: what reads it after, the verify's protocols of one's own)
        let sep = if cfg!(windows) { ";" } else { ":" };
        // SAFETY: before any thread is started
        unsafe { std::env::set_var("WIRESKEIN_DEFINITIONS", defs.join(sep)) };
    }
    match definitions(&defs) {
        Ok(d) => {
            DEFINITIONS.set(d).ok();
        }
        Err(e) => {
            eprintln!("{PROG}: {e}");
            return ExitCode::FAILURE;
        }
    }
    let Some(cmd) = args.first().map(|s| s.as_str()) else {
        // (Python's `cli.START`)
        eprintln!("Start here:");
        for (cmd, what) in [
            ("FILE", "what a recording holds: its buses, how well they are read"),
            ("analyze FILE", "the buses and everything on them, as JSON"),
            ("image FILE -o OUT.svg", "the waveform as a picture"),
            ("--help", "every command"),
        ] {
            eprintln!("  {PROG} {cmd:<23} {what}");
        }
        eprintln!("No recording yet? The demo device makes one:");
        eprintln!("  {PROG} capture --source demo:buses -o demo.wireskein");
        return ExitCode::from(2);
    };
    let rest = &args[1..];
    match cmd {
        "--version" => {
            println!("{PROG} {VERSION}");
            ExitCode::SUCCESS
        }
        "-h" | "--help" => {
            help();
            ExitCode::SUCCESS
        }
        "analyze" => analyze::analyze(rest),
        "decode" => analyze::decode(rest),
        "segments" => views::segments(rest),
        "verify" => verify_cmd(rest),
        "survey" => views::survey(rest),
        "states" => views::states(rest),
        "annotate" => views::annotate(rest),
        "align" => views::align(rest),
        "convert" => files::convert(rest),
        "info" => files::info(rest),
        "image" => image::image(rest),
        "measure" => measure::measure(rest),
        "summary" => summary::summary(rest),
        "note" => notes::note(rest),
        "attach" => notes::attach(rest),
        "capture" => capture::capture(rest),
        "mcp" => mcp::mcp(rest),
        "gui" => gui::gui(rest),
        // a file named without a command
        f if !f.starts_with('-') && (f.contains(['.', '/', '\\']) || std::path::Path::new(f).is_file()) => {
            summary::summary(&args)
        }
        _ => usage_error(
            "",
            &format!(
                "no such command: {}{} (choose from {})",
                wireskein_io::j::py_str_repr(cmd),
                wireskein_io::meant(cmd, &COMMANDS),
                COMMANDS.join(", ")
            ),
        ),
    }
}
