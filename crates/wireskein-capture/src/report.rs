//! A report of a device that could not be used: what was said to it and what it answered (`talk`), what went wrong,
//! and where (docs/device-report.md). One is written by itself when a device fails, into WireSkein's own folder, the
//! last `KEPT` of them; or to the file asked for (`--report`), whatever the capture ended in and with every byte.
//!
//! It is a zip: `report.txt` for a person, `report.json` and `talk.jsonl` for a program (`tools/device_report.py`
//! answers as the device did), `data/*.bin` the bytes of what was long. Serial numbers, the home folder, the user's
//! and the computer's names are written as others.

use crate::talk::{self, CUT, Entry, Said, Way};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub const FORMAT: &str = "wireskein-device-report/1";
/// `off`, or the folder reports are kept in.
pub const ENV: &str = "WIRESKEIN_REPORTS";
/// What a user is told to do with one.
pub const GUIDE: &str = "https://github.com/Open-Embedded-Probe/wireskein/blob/main/docs/device-report.md";
/// Reports kept by themselves.
const KEPT: usize = 10;
const NAME: &str = "wireskein-report-";

/// What a report says of how it came to be.
#[derive(Debug, Clone, Default)]
struct Asked {
    /// the program: `wireskein-rs capture`, `app`
    by: String,
    command: Vec<String>,
    to: Option<PathBuf>,
    /// what the program said it ended in, where that is no success
    problem: Option<String>,
}

static ASKED: Mutex<Option<Asked>> = Mutex::new(None);
/// The last failure a report was written of by itself, and where: said again, it is the same report.
static LAST: Mutex<Option<(talk::Failure, PathBuf)>> = Mutex::new(None);

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The file written to as things are said, there until the report is.
fn live(to: &Path) -> PathBuf {
    let mut name = to.file_name().unwrap_or_default().to_os_string();
    name.push(".txt");
    to.with_file_name(name)
}

/// A device is about to be asked something by `by` (with this command line): `to`, a report is written there whatever
/// it ends in (`end`).
pub fn begin(by: &str, command: &[String], to: Option<&Path>) -> crate::Result<()> {
    talk::begin();
    talk::keep_all(to.is_some());
    if let Some(p) = to {
        talk::live(Some(&live(p))).map_err(|e| crate::Error::Io(format!("--report {}: {e}", p.display())))?;
    }
    *lock(&ASKED) = Some(Asked {
        by: by.into(),
        command: command.to_vec(),
        to: to.map(PathBuf::from),
        problem: None,
    });
    Ok(())
}

/// What the program says it ended in.
pub fn trouble(text: &str) {
    if let Some(a) = lock(&ASKED).as_mut() {
        a.problem.get_or_insert(text.into());
    }
}

/// It has ended: the report written, where one was asked for or a device failed; what to tell the user of it, none
/// where there is none.
pub fn end() -> Vec<String> {
    let asked = lock(&ASKED).take().unwrap_or_default();
    if let Some(to) = &asked.to {
        let nothing = talk::said().first.is_empty();
        let wrote = if nothing { Ok(()) } else { write(to, &asked) };
        let _ = talk::live(None);
        talk::keep_all(false);
        return match wrote {
            Ok(()) if nothing => {
                let _ = std::fs::remove_file(live(to));
                vec!["report: nothing was said to a device, so there is none".into()]
            }
            Ok(()) => {
                let _ = std::fs::remove_file(live(to));
                vec![
                    format!(
                        "report: {} (what was said to the device, and its answers)",
                        to.display()
                    ),
                    format!("report: how to send it, and what is in it: {GUIDE}"),
                ]
            }
            Err(e) => vec![format!("report: {}: {e}", to.display())],
        };
    }
    let Some(f) = talk::failure() else { return vec![] };
    let mut last = lock(&LAST);
    let there = last.as_ref().filter(|(l, p)| *l == f && p.exists());
    let to = match there {
        Some((_, p)) => p.clone(),
        None => {
            let Some(to) = place(&f.source) else { return vec![] };
            // (nothing is said of a report that cannot be kept: the failure is what matters)
            if write(&to, &asked).is_err() {
                return vec![];
            }
            *last = Some((f, to.clone()));
            tidy(&to);
            to
        }
    };
    vec![
        format!("report: what was said to the device is kept in {}", to.display()),
        format!("report: should this device work? Send it: {GUIDE}"),
    ]
}

/// What was said to a device last, written to `to` after it: for a capture that gave a recording that looks wrong, where
/// nobody asked for a report before it. As much as is kept of itself, so the beginning of a long answer only.
pub fn keep(by: &str, to: &Path) -> Result<(), String> {
    let said = talk::said();
    if said.first.is_empty() && said.before.is_empty() {
        return Err("nothing was said to a device".into());
    }
    let asked = Asked {
        by: by.into(),
        ..Asked::default()
    };
    write(to, &asked)
}

/// The folder of the reports kept by themselves (None: none are).
fn folder() -> Option<PathBuf> {
    if cfg!(target_arch = "wasm32") {
        return None;
    }
    match std::env::var_os(ENV).filter(|v| !v.is_empty()) {
        Some(v) if ["off", "0", "no", "none"].iter().any(|o| v == *o) => None,
        Some(v) => Some(v.into()),
        None => crate::driver::wireskein_dir().map(|d| d.join("reports")),
    }
}

/// A new report's file there.
fn place(source: &str) -> Option<PathBuf> {
    let dir = folder()?;
    std::fs::create_dir_all(&dir).ok()?;
    let when: String = when(crate::clock::unix().as_secs())
        .chars()
        .filter(|c| *c != ':' && *c != '-')
        .collect();
    let kind = source.split(':').next().unwrap_or_default();
    let named = |n: u32| match n {
        1 => dir.join(format!("{NAME}{when}-{kind}.zip")),
        n => dir.join(format!("{NAME}{when}-{kind}-{n}.zip")),
    };
    (1..100).map(named).find(|p| !p.exists())
}

/// The oldest of those beside `new` removed (their names tell when they were).
fn tidy(new: &Path) {
    let Some(files) = new.parent().and_then(|d| std::fs::read_dir(d).ok()) else {
        return;
    };
    let ours = |p: &PathBuf| {
        let n = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        n.starts_with(NAME) && n.ends_with(".zip")
    };
    let mut all: Vec<PathBuf> = files.flatten().map(|f| f.path()).filter(ours).collect();
    all.sort();
    let over = all.len().saturating_sub(KEPT);
    for p in all.iter().take(over) {
        let _ = std::fs::remove_file(p);
    }
}

/// Seconds since the Unix epoch as a date and a time (UTC): `2026-12-30T14:22:33Z`.
fn when(secs: u64) -> String {
    // (days to a date: years that begin in March, so that a leap day is their last)
    let (days, s) = (secs / 86_400 + 719_468, secs % 86_400);
    let (era, d) = (days / 146_097, days % 146_097);
    let y = (d - d / 1460 + d / 36_524 - d / 146_096) / 365;
    let n = d - (365 * y + y / 4 - y / 100);
    let m = (5 * n + 2) / 153;
    let day = n - (153 * m + 2) / 5 + 1;
    let month = if m < 10 { m + 3 } else { m - 9 };
    let year = y + era * 400 + u64::from(month <= 2);
    let (h, min, sec) = (s / 3600, s / 60 % 60, s % 60);
    format!("{year:04}-{month:02}-{day:02}T{h:02}:{min:02}:{sec:02}Z")
}

/// The system it ran on, as far as it is told without asking a program.
fn system() -> String {
    let mut s = format!("{} {}", std::env::consts::OS, std::env::consts::ARCH);
    let told = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    let name = told.lines().find_map(|l| l.strip_prefix("PRETTY_NAME="));
    if let Some(n) = name {
        s += &format!(" ({})", n.trim_matches('"'));
    }
    let plist = std::fs::read_to_string("/System/Library/CoreServices/SystemVersion.plist").unwrap_or_default();
    let version = plist.split("<key>ProductVersion</key>").nth(1);
    let version = version.and_then(|v| v.split("<string>").nth(1)?.split("</string>").next());
    if let Some(v) = version {
        s += &format!(" (macOS {v})");
    }
    s
}

/// What is written as something else.
struct Mask {
    /// in any place: a text's own word, and in bytes one as long
    serials: Vec<(String, String)>,
    home: Vec<String>,
    /// whole words only, in text
    words: Vec<(String, &'static str)>,
}

impl Mask {
    fn new(serials: &[String]) -> Mask {
        let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        let home: Vec<String> = ["HOME", "USERPROFILE"].into_iter().filter_map(env).collect();
        let user = ["USER", "USERNAME", "LOGNAME"].into_iter().find_map(env);
        let host = env("COMPUTERNAME")
            .or_else(|| env("HOSTNAME"))
            .or_else(|| std::fs::read_to_string("/etc/hostname").ok());
        Mask::of(serials, home, user, host)
    }
    fn of(serials: &[String], home: Vec<String>, user: Option<String>, host: Option<String>) -> Mask {
        // (longer ones first: one may hold another)
        let mut all = serials.to_vec();
        all.sort_by_key(|s| std::cmp::Reverse(s.len()));
        let serials = all.into_iter().enumerate().map(|(k, s)| {
            let n = (k + 1).to_string();
            let to = format!("{}{n}", "X".repeat(s.len().saturating_sub(n.len())));
            (s, to)
        });
        let home = home.into_iter().map(|h| h.trim_end_matches(['/', '\\']).to_string());
        let mut home: Vec<String> = home.filter(|h| h.len() > 3).collect();
        // (as Rust writes a path in quotes)
        home.extend(home.clone().iter().map(|h| h.replace('\\', "\\\\")));
        home.sort_by_key(|h| std::cmp::Reverse(h.len()));
        home.dedup();
        let word = |w: Option<String>, to| {
            let w = w.map(|w| w.trim().to_string());
            let common = ["root", "user", "localhost", "admin", "pi"];
            w.filter(|w| w.len() >= 2 && !common.contains(&w.as_str()))
                .map(|w| (w, to))
        };
        Mask {
            serials: serials.collect(),
            home,
            words: word(user, "USER").into_iter().chain(word(host, "HOST")).collect(),
        }
    }

    fn text(&self, s: &str) -> String {
        let mut s = s.to_string();
        for (from, to) in &self.serials {
            s = s.replace(from, to);
        }
        for h in &self.home {
            s = s.replace(h, "~");
        }
        for (w, to) in &self.words {
            s = whole_words(&s, w, to);
        }
        by_id(&s)
    }

    /// Bytes as long as they were: how long an answer is, is part of what it says.
    fn data(&self, b: &[u8]) -> Vec<u8> {
        let mut out = b.to_vec();
        for (from, to) in &self.serials {
            over(&mut out, from.as_bytes(), to.as_bytes());
        }
        for h in &self.home {
            over(&mut out, h.as_bytes(), "x".repeat(h.len()).as_bytes());
        }
        out
    }
}

/// Each `from` in `b` made `to`, as long as it.
fn over(b: &mut [u8], from: &[u8], to: &[u8]) {
    let mut at = 0;
    while at + from.len() <= b.len() {
        if b[at..].starts_with(from) {
            b[at..at + from.len()].copy_from_slice(to);
            at += from.len();
        } else {
            at += 1;
        }
    }
}

fn whole_words(s: &str, word: &str, to: &str) -> String {
    let part = |c: char| c.is_alphanumeric();
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(k) = rest.find(word) {
        let (before, after) = (&rest[..k], &rest[k + word.len()..]);
        let last = before.chars().next_back().or(out.chars().next_back());
        out += before;
        let whole = !last.is_some_and(part) && !after.chars().next().is_some_and(part);
        out += if whole { to } else { word };
        rest = after;
    }
    out + rest
}

/// The serial number in a port's name on Linux (`/dev/serial/by-id/usb-Maker_Model_SERIAL-if00`).
fn by_id(s: &str) -> String {
    const AT: &str = "/dev/serial/by-id/";
    let mut out = String::new();
    let mut rest = s;
    while let Some(k) = rest.find(AT) {
        let from = k + AT.len();
        out += &rest[..from];
        rest = &rest[from..];
        let end = rest
            .find(|c: char| !(c.is_ascii_alphanumeric() || "_-.:+".contains(c)))
            .unwrap_or(rest.len());
        let name = &rest[..end];
        let tail = name.find("-if").or_else(|| name.find("-port")).unwrap_or(name.len());
        match name[..tail].rfind('_') {
            Some(u) => out += &format!("{}_XXXX{}", &name[..u], &name[tail..]),
            None => out += name,
        }
        rest = &rest[end..];
    }
    out + rest
}

/// An entry as its line of `talk.jsonl`; its bytes, where they are long, go to a file of their own.
fn entry(e: &Entry, m: &Mask, files: &mut Vec<(String, Vec<u8>)>) -> Value {
    let mut v = json!({"t": (e.at * 1e6).round() / 1e6, "of": e.of, "way": e.way.mark()});
    if e.until > e.at {
        v["until"] = json!((e.until * 1e6).round() / 1e6);
    }
    if e.again > 0 {
        v["again"] = json!(e.again);
    }
    if !matches!(e.way, Way::Out | Way::In) {
        v["text"] = json!(m.text(&e.text));
        return v;
    }
    let data = m.data(&e.data);
    v["bytes"] = json!(e.bytes);
    let shown = |b: &u8| matches!(b, b' '..=b'~' | b'\n' | b'\r' | b'\t');
    if data.len() > CUT {
        let name = format!("data/{:05}.bin", files.len() + 1);
        v["file"] = json!(name);
        files.push((name, data));
    } else if data.iter().all(shown) {
        v["text"] = json!(String::from_utf8_lossy(&data));
    } else {
        v["hex"] = json!(data.iter().map(|b| format!("{b:02x}")).collect::<String>());
    }
    v
}

/// The report's files.
fn files(said: &Said, asked: &Asked, m: &Mask) -> Vec<(String, Vec<u8>)> {
    let at = when(crate::clock::unix().as_secs());
    let command: Vec<String> = asked.command.iter().map(|a| m.text(a)).collect();
    let failure = said.failure.as_ref();
    let problem = asked.problem.as_ref().map(|p| m.text(p));
    let doc = json!({
        "format": FORMAT,
        "wireskein": env!("CARGO_PKG_VERSION"),
        "by": asked.by,
        "at": at,
        "system": m.text(&system()),
        "command": command,
        "failure": failure.map(|f| json!({"source": m.text(&f.source), "kind": f.kind, "text": m.text(&f.text)})),
        "problem": problem,
        "left_out": said.left_out,
        "every_byte": asked.to.is_some(),
    });
    let mut t = vec![
        "WireSkein device report".to_string(),
        String::new(),
        format!("wireskein  {} ({})", env!("CARGO_PKG_VERSION"), asked.by),
        format!("system     {}", m.text(&system())),
        format!("at         {at}"),
    ];
    if !command.is_empty() {
        t.push(format!("command    {}", command.join(" ")));
    }
    t.push(match (failure, &problem) {
        (Some(f), _) => format!("failed     {} ({}): {}", m.text(&f.source), f.kind, m.text(&f.text)),
        (None, Some(p)) => format!("ended in   {p}"),
        (None, None) => "failed     no: it ended as asked".into(),
    });
    let mut data = vec![];
    let mut lines = String::new();
    let mut part = |title: &str, es: &[Entry], key: &str| {
        if es.is_empty() {
            return;
        }
        t.push(String::new());
        t.push(format!("== {title}"));
        for e in es {
            let mut v = entry(e, m, &mut data);
            v["part"] = json!(key);
            lines += &v.to_string();
            lines.push('\n');
            let shown = Entry {
                text: m.text(&e.text),
                data: m.data(&e.data),
                ..e.clone()
            };
            t.push(shown.line());
        }
    };
    part("found out once", &said.facts, "fact");
    part("before it", &said.before, "before");
    part("said (seconds, kind, > to the device, < from it)", &said.first, "said");
    if said.left_out > 0 {
        part(
            &format!("the last of it ({} left out)", said.left_out),
            &said.last,
            "last",
        );
    } else {
        part("and on", &said.last, "said");
    }
    t.push(String::new());
    let mut out = vec![
        ("report.txt".to_string(), t.join("\n").into_bytes()),
        ("report.json".into(), format!("{doc:#}\n").into_bytes()),
        ("talk.jsonl".into(), lines.into_bytes()),
    ];
    out.extend(data);
    out
}

fn write(to: &Path, asked: &Asked) -> Result<(), String> {
    let said = talk::said();
    let m = Mask::new(&said.secrets);
    wireskein_io::write::zip_of(to, &files(&said, asked, &m))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(when(0), "1970-01-01T00:00:00Z");
        assert_eq!(when(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(when(1_798_640_553), "2026-12-30T14:22:33Z");
    }

    #[test]
    fn what_tells_who_and_where_is_not_written() {
        let m = Mask::of(
            &["DHO9S2601".into(), "C0FFEE".into()],
            vec!["/home/alice".into(), "C:\\Users\\alice".into()],
            Some("alice".into()),
            Some("alices-pc\n".into()),
        );
        assert_eq!(m.text("RIGOL,DHO924S,DHO9S2601,1.0"), "RIGOL,DHO924S,XXXXXXXX1,1.0");
        assert_eq!(m.data(b"\0C0FFEE\n"), b"\0XXXXX2\n");
        assert_eq!(m.data(b"\x12/home/alice/a"), b"\x12xxxxxxxxxxx/a");
        assert_eq!(
            m.text("open /home/alice/x.zip on alices-pc by alice"),
            "open ~/x.zip on HOST by USER"
        );
        assert_eq!(m.text(r#""C:\\Users\\alice\\a""#), r#""~\\a""#);
        assert_eq!(m.text("malice alicea"), "malice alicea");
        assert_eq!(
            m.text("meter:/dev/serial/by-id/usb-FTDI_FT232R_USB_UART_A50285BI-if00-port0?def=x"),
            "meter:/dev/serial/by-id/usb-FTDI_FT232R_USB_UART_XXXX-if00-port0?def=x"
        );
    }

    #[test]
    fn a_report_says_what_was_said() {
        let e = |way, text: &str, data: &[u8], bytes| Entry {
            at: 0.5,
            until: 0.5,
            of: "scope".into(),
            way,
            text: text.into(),
            data: data.to_vec(),
            bytes,
            again: 0,
        };
        let long = vec![7u8; 5000];
        let said = Said {
            facts: vec![e(Way::Note, "lib.so: not there", b"", 0)],
            first: vec![
                e(Way::Out, "", b"*IDN?\n", 6),
                e(Way::In, "", b"A,B,SN1234,1\n", 13),
                e(Way::In, "", &long, 5000),
                e(Way::In, "", &[0, 255], 9),
            ],
            secrets: vec!["SN1234".into()],
            failure: Some(talk::Failure {
                source: "scope:1.2.3.4".into(),
                kind: "timeout",
                text: "SN1234 did not answer".into(),
            }),
            ..Said::default()
        };
        let m = Mask::of(&said.secrets, vec![], None, None);
        let asked = Asked {
            by: "test".into(),
            command: vec!["capture".into()],
            ..Asked::default()
        };
        let f = files(&said, &asked, &m);
        let text = |k: usize| String::from_utf8(f[k].1.clone()).unwrap();
        assert!(
            !text(0).contains("SN1234") && text(0).contains("XXXXX1 did not answer"),
            "{}",
            text(0)
        );
        assert!(text(1).contains("wireskein-device-report/1") && !text(1).contains("SN1234"));
        let lines: Vec<Value> = text(2).lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(lines[0]["part"], "fact");
        assert_eq!((&lines[1]["way"], &lines[1]["text"]), (&json!(">"), &json!("*IDN?\n")));
        assert_eq!(lines[2]["text"], "A,B,XXXXX1,1\n");
        assert_eq!(
            (&lines[3]["file"], &lines[3]["bytes"]),
            (&json!("data/00001.bin"), &json!(5000))
        );
        assert_eq!((&lines[4]["hex"], &lines[4]["bytes"]), (&json!("00ff"), &json!(9)));
        assert_eq!(f[3], ("data/00001.bin".to_string(), long));
    }
}
