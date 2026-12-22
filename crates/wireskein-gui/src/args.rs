//! The command line.

use std::path::PathBuf;

pub const USAGE: &str = "\
wireskein-gui [FILE | RUN_DIR ...] [options]

  FILE                  a recording (.wireskein, .sr, .vcd); a directory or run.json opens a test run; more than
                        one: each in a tab of its own. With the app already open (for this user and settings
                        directory), they are handed to it and open in its tabs; this start ends there
  --new-instance        an app of its own even when one is open (also with --no-config, --synth, --bench, --shot)
  --part K              the part of the recording to open (0 first)
  --synth N             a made-up recording of N changes (1e8, 1e9) instead of a file
  --lines L             its lines (16)
  --lang CODE           the language of the screen (en, ja; else the one kept, else the system's, else English)
  --light | --dark      the theme
  --layout NAME         a layout kept or one of: standard, list, two
  --size WxH            the window's size (1600x960)
  --bench OUT.txt       the bench: zooms and a sweep over the recording, its numbers to OUT.txt, then exit
  --shot OUT.png        a screenshot once everything is read, then exit
  --present auto|novsync|fifo|immediate|mailbox   the present mode (the bench: novsync)
  --latency N           frames the CPU may run ahead of the GPU (1)
  --backend dx12|vulkan|gl|metal   wgpu's backend (as WGPU_BACKEND)
  --listen              serve the automation API on 127.0.0.1 (provisional; its token in gui-remote.json beside
                        the config file, only the user can read it)
  --port N              the API's port (0: any free one, the default; the token file tells it)
  --listen-file PATH    where the token file goes (else WIRESKEIN_GUI_REMOTE, else beside the config file)
  --no-config           neither read nor write the config file
  --where               where the settings are kept (WIRESKEIN_CONFIG_DIR when set; else a portable app's
                        wireskein-config beside it; else the OS's config directory), then exit
  --measures FILE.py    Python's functions for the measurements' items of one's own (provider python; again for
                        more; else WIRESKEIN_MEASURES, files separated as PATH; src/wireskein/measures.py)
  --version             the version
  -h, --help            this";

/// What the command line asks.
#[derive(Clone, Debug, Default)]
pub struct Args {
    /// the first file given (opened at the start)
    pub file: Option<PathBuf>,
    /// the files given after it, each opened in a tab of its own
    pub more_files: Vec<PathBuf>,
    /// an app of its own, even with one open (`--new-instance`)
    pub new_instance: bool,
    pub part: usize,
    pub synth: Option<u64>,
    pub lines: usize,
    pub lang: Option<String>,
    pub dark: Option<bool>,
    pub layout: Option<String>,
    pub size: (f32, f32),
    /// `--size` given (else the main window's size and place as it was left, from the config)
    pub size_given: bool,
    pub bench: Option<PathBuf>,
    pub shot: Option<PathBuf>,
    pub present: Option<String>,
    pub latency: Option<u32>,
    pub backend: Option<String>,
    pub no_config: bool,
    /// the automation API served (`remote`), on this port (0: any free one), its token written to this file
    pub listen: bool,
    pub port: u16,
    pub listen_file: Option<PathBuf>,
    /// Python's files of functions for the items of one's own (`--measures`, else WIRESKEIN_MEASURES)
    pub measures: Vec<String>,
}

/// What the command line wants done.
// (made once, at the start: its size does not matter)
#[allow(clippy::large_enum_variant)]
pub enum Parsed {
    Run(Args),
    Print(String),
    Fail(String),
}

pub fn parse(args: &[String]) -> Parsed {
    let mut a = Args {
        lines: 16,
        size: (1600.0, 960.0),
        ..Default::default()
    };
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].clone();
        let mut next = |what: &str| -> Result<String, String> {
            i += 1;
            args.get(i).cloned().ok_or(format!("{what} needs a value"))
        };
        let r: Result<(), String> = (|| {
            match arg.as_str() {
                "--part" => a.part = next("--part")?.parse().map_err(|_| "--part K: a number")?,
                "--synth" => a.synth = Some(next("--synth")?.parse::<f64>().map_err(|_| "--synth N: a number")? as u64),
                "--lines" => a.lines = next("--lines")?.parse().map_err(|_| "--lines L: a number")?,
                "--lang" => a.lang = Some(next("--lang")?),
                "--light" => a.dark = Some(false),
                "--dark" => a.dark = Some(true),
                "--layout" => a.layout = Some(next("--layout")?),
                "--bench" => a.bench = Some(PathBuf::from(next("--bench")?)),
                "--shot" => a.shot = Some(PathBuf::from(next("--shot")?)),
                "--present" => a.present = Some(next("--present")?),
                "--latency" => a.latency = next("--latency")?.parse().ok(),
                "--backend" => a.backend = Some(next("--backend")?),
                "--no-config" => a.no_config = true,
                "--new-instance" => a.new_instance = true,
                "--measures" => a.measures.push(next("--measures")?),
                "--listen" => a.listen = true,
                "--port" => a.port = next("--port")?.parse().map_err(|_| "--port N: a port number")?,
                "--listen-file" => a.listen_file = Some(PathBuf::from(next("--listen-file")?)),
                "--size" => {
                    let s = next("--size")?;
                    a.size_given = true;
                    let (w, h) = s.split_once('x').ok_or("--size WxH")?;
                    a.size = (
                        w.parse().map_err(|_| "--size WxH")?,
                        h.parse().map_err(|_| "--size WxH")?,
                    );
                }
                f if f.starts_with('-') => return Err(format!("unknown option {f}")),
                f if a.file.is_none() => a.file = Some(PathBuf::from(f)),
                f => a.more_files.push(PathBuf::from(f)),
            }
            Ok(())
        })();
        if let Err(e) = r {
            return Parsed::Fail(e);
        }
        i += 1;
    }
    Parsed::Run(a)
}

/// The arguments, `--version` and `--help` answered first.
pub fn from_env() -> Parsed {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version" || a == "-V") {
        return Parsed::Print(format!("wireskein-gui {}", env!("CARGO_PKG_VERSION")));
    }
    if args.iter().any(|a| a == "-h" || a == "--help") {
        return Parsed::Print(USAGE.into());
    }
    if args.iter().any(|a| a == "--where") {
        return Parsed::Print(match crate::config::place() {
            Some((d, why)) => format!("{} ({why})", d.display()),
            None => "nowhere: the OS gives no config directory (settings not kept)".into(),
        });
    }
    parse(&args)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> Parsed {
        parse(&s.split_whitespace().map(String::from).collect::<Vec<_>>())
    }

    #[test]
    fn options_and_errors() {
        let Parsed::Run(a) = p("x.wireskein --part 2 --synth 1e8 --size 800x600 --light --bench b.txt") else {
            panic!()
        };
        assert_eq!(a.file.unwrap().to_string_lossy(), "x.wireskein");
        assert_eq!(
            (a.part, a.synth, a.size, a.dark),
            (2, Some(100_000_000), (800.0, 600.0), Some(false))
        );
        assert!(a.bench.is_some());
        assert!(a.more_files.is_empty() && !a.new_instance);
        // more files: the first opened first, the others each in a tab of its own
        let Parsed::Run(a) = p("a.sr --new-instance b.vcd c.wireskein") else {
            panic!()
        };
        assert_eq!(a.file.unwrap().to_string_lossy(), "a.sr");
        assert_eq!(a.more_files, vec![PathBuf::from("b.vcd"), PathBuf::from("c.wireskein")]);
        assert!(a.new_instance);
        let Parsed::Run(a) = p("--listen --port 8123 --listen-file r.json") else {
            panic!()
        };
        assert_eq!((a.listen, a.port), (true, 8123));
        assert_eq!(a.listen_file.unwrap().to_string_lossy(), "r.json");
        assert!(matches!(p("--port x"), Parsed::Fail(_)));
        assert!(matches!(p("--part"), Parsed::Fail(_)));
        assert!(matches!(p("--nope"), Parsed::Fail(_)));
    }
}
