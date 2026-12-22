//! What a file opens with, as the system has it, and WireSkein put there: asked for in the settings with a button,
//! never done by itself. Linux: `xdg-mime` (the types of packaging/linux/wireskein.xml) and the desktop entries'
//! names; Windows: the registry's choice read, and the system's own "Default apps" opened (it lets no program
//! change them); macOS: not read, the settings say how the Finder changes it.

#[cfg(target_os = "linux")]
use std::path::PathBuf;

/// A kind of file the app opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    WireSkein,
    Sr,
    Vcd,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::WireSkein, Kind::Sr, Kind::Vcd];
    pub fn ext(self) -> &'static str {
        match self {
            Kind::WireSkein => ".wireskein",
            Kind::Sr => ".sr",
            Kind::Vcd => ".vcd",
        }
    }
    pub fn text_key(self) -> &'static str {
        match self {
            Kind::WireSkein => "settings.kind_wireskein",
            Kind::Sr => "settings.kind_sr",
            Kind::Vcd => "settings.kind_vcd",
        }
    }
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    fn mime(self) -> &'static str {
        match self {
            Kind::WireSkein => "application/x-wireskein",
            Kind::Sr => "application/x-sigrok-session",
            Kind::Vcd => "text/x-vcd",
        }
    }
}

/// What opens a kind of file now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Opens {
    /// not known (none set, or the system does not say)
    #[default]
    Unknown,
    Ours,
    Other(String),
}

/// A program's output, read (None: it is not there, or failed).
#[cfg(any(target_os = "linux", target_os = "windows"))]
fn said(program: &str, args: &[&str]) -> Option<String> {
    let o = crate::sound::quiet(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    o.status
        .success()
        .then(|| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

/// The name in a desktop entry (its `Name=`, of the entry's own group).
pub fn desktop_name(text: &str) -> Option<String> {
    let mut own = false;
    for l in text.lines() {
        let l = l.trim();
        if l.starts_with('[') {
            own = l == "[Desktop Entry]";
        } else if own && let Some(n) = l.strip_prefix("Name=") {
            return Some(n.trim().to_string());
        }
    }
    None
}

/// The program in a command as the registry writes it: `"C:\x\PulseView.exe" "%1"` → `PulseView`.
pub fn program_name(command: &str) -> Option<String> {
    let c = command.trim();
    let path = match c.strip_prefix('"') {
        Some(r) => r.split('"').next()?,
        None => match c.to_ascii_lowercase().find(".exe") {
            Some(i) => c.get(..i + 4)?,
            None => c.split_whitespace().next()?,
        },
    };
    let name = path.rsplit(['\\', '/']).next()?;
    let name = match name.len().checked_sub(4) {
        Some(i) if name.is_char_boundary(i) && name[i..].eq_ignore_ascii_case(".exe") => &name[..i],
        _ => name,
    };
    (!name.is_empty()).then(|| name.to_string())
}

/// The value `reg query` prints (its last column, after the type).
pub fn reg_value(text: &str) -> Option<String> {
    text.lines().find_map(|l| {
        let (_, v) = l.split_once("REG_SZ").or_else(|| l.split_once("REG_EXPAND_SZ"))?;
        let v = v.trim();
        (!v.is_empty()).then(|| v.to_string())
    })
}

/// The names a package may give the app's desktop entry.
#[cfg(target_os = "linux")]
const ENTRIES: [&str; 2] = ["wireskein-gui.desktop", "wireskein.desktop"];

/// A desktop entry's file, by its id, where the desktop looks for them.
#[cfg(target_os = "linux")]
fn entry(id: &str) -> Option<PathBuf> {
    let home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")));
    let dirs = std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
    home.into_iter()
        .chain(dirs.split(':').filter(|d| !d.is_empty()).map(PathBuf::from))
        .map(|d| d.join("applications").join(id))
        .find(|p| p.is_file())
}

/// What opens a kind of file now.
pub fn opens(kind: Kind) -> Opens {
    #[cfg(target_os = "linux")]
    {
        match said("xdg-mime", &["query", "default", kind.mime()]) {
            Some(id) if ENTRIES.contains(&id.as_str()) => Opens::Ours,
            Some(id) if !id.is_empty() => {
                let name = entry(&id)
                    .and_then(|p| std::fs::read_to_string(p).ok())
                    .and_then(|t| desktop_name(&t));
                Opens::Other(name.unwrap_or_else(|| id.trim_end_matches(".desktop").to_string()))
            }
            _ => Opens::Unknown,
        }
    }
    #[cfg(target_os = "windows")]
    {
        let ext = kind.ext();
        let chosen = format!(r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\{ext}\UserChoice");
        let id = said("reg", &["query", &chosen, "/v", "ProgId"])
            .and_then(|t| reg_value(&t))
            .or_else(|| said("reg", &["query", &format!(r"HKCR\{ext}"), "/ve"]).and_then(|t| reg_value(&t)));
        let Some(id) = id else { return Opens::Unknown };
        let command = said("reg", &["query", &format!(r"HKCR\{id}\shell\open\command"), "/ve"])
            .and_then(|t| reg_value(&t))
            .or_else(|| id.strip_prefix(r"Applications\").map(String::from));
        match command.as_deref().and_then(program_name) {
            Some(n) if n.to_ascii_lowercase().starts_with("wireskein") => Opens::Ours,
            Some(n) => Opens::Other(n),
            None => Opens::Unknown,
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        let _ = kind;
        Opens::Unknown
    }
}

/// Whether a button can put WireSkein there (macOS: the Finder's own way is told instead).
pub const CAN_SET: bool = cfg!(any(target_os = "linux", target_os = "windows"));

/// WireSkein made what opens a kind of file (Windows: the system's settings opened for it). Err: a text's key, or
/// why it could not be.
pub fn set_ours(kind: Kind) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        let Some(id) = ENTRIES.into_iter().find(|id| entry(id).is_some()) else {
            return Err("settings.no_desktop".into());
        };
        let ok = crate::sound::quiet("xdg-mime")
            .args(["default", id, kind.mime()])
            .status()
            .map_err(|e| format!("xdg-mime: {e}"))?;
        if ok.success() {
            Ok(())
        } else {
            Err(format!("xdg-mime: {ok}"))
        }
    }
    #[cfg(target_os = "windows")]
    {
        let _ = kind;
        crate::sound::quiet("explorer")
            .arg("ms-settings:defaultapps")
            .spawn()
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        let _ = kind;
        Err("settings.files_mac".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_read_from_what_the_systems_give() {
        assert_eq!(
            desktop_name(
                "[Desktop Entry]\nType=Application\nName=PulseView\nName[ja]=x\n[Desktop Action a]\nName=no\n"
            ),
            Some("PulseView".into())
        );
        assert_eq!(desktop_name("[Other]\nName=no\n"), None);
        assert_eq!(
            program_name(r#""C:\Program Files\sigrok\PulseView\pulseview.exe" "%1""#),
            Some("pulseview".into())
        );
        assert_eq!(program_name(r"C:\My Tools\gtkwave.EXE %1"), Some("gtkwave".into()));
        assert_eq!(program_name("wave.exe"), Some("wave".into()));
        assert_eq!(program_name(""), None);
        assert_eq!(
            reg_value("\r\nHKEY_CURRENT_USER\\x\r\n    ProgId    REG_SZ    WireSkein.sr\r\n\r\n"),
            Some("WireSkein.sr".into())
        );
        assert_eq!(reg_value("    (Default)    REG_SZ    \n"), None);
    }
}
