//! What the app keeps for its user between runs, in a small JSON file in the OS's config directory
//! (`$XDG_CONFIG_HOME/wireskein/gui.json` or `~/.config/...` on Linux, `%APPDATA%\wireskein\gui.json` on Windows,
//! `~/Library/Application Support/wireskein/gui.json` on macOS; a portable app's in `wireskein-config` beside it,
//! nothing written to the PC; `WIRESKEIN_CONFIG_DIR` for another directory): the language, the theme, the recent files, the
//! panels' layout and the named ones, the keys, the snapping of markers, the channel layouts of the recordings seen,
//! the capture form and its presets, what the devices opened were found to be, the rules of automated actions, the definitions directories of the analysis, the names given to the tabs of
//! the recordings opened, where the main window and the last window of tabs were and how large.
//! What cannot be read of it (damaged, or of another version) is left out, the rest used, and the file as it was kept
//! beside it (`gui.json.bad`).

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use wireskein_view::{Keymap, Lang};

/// The most recent files kept.
pub const RECENT_MAX: usize = 12;
/// The most recordings whose channel layout is kept.
pub const LAYOUTS_MAX: usize = 50;
/// The most tab names kept.
pub const TAB_NAMES_MAX: usize = 200;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub lang: Option<Lang>,
    pub dark: Option<bool>,
    /// paths opened, the latest first (recordings and runs)
    pub recent: Vec<String>,
    /// the panels as they were left while the arrangement is not fixed (egui_dock's state)
    pub dock: Option<serde_json::Value>,
    /// layouts of panels kept by name
    pub layouts: BTreeMap<String, serde_json::Value>,
    pub keymap: Option<Keymap>,
    pub snap: bool,
    /// the recording open read again when its file changes on its disk
    pub auto_reload: bool,
    /// a recording's channel layout (names, colours, order, groups, buses) by its path, the latest last
    pub channels: Vec<(String, serde_json::Value)>,
    /// the capture forms kept by name
    pub capture_presets: Vec<wireskein_view::capture::Preset>,
    /// the capture form as it was left
    pub capture_form: Option<wireskein_view::capture::Settings>,
    /// what each device opened was found to be, by its source (its channels and fastest rate: shown in the lists
    /// before it is opened again; an OEP probe's listing says neither)
    pub capture_known: BTreeMap<String, wireskein_view::capture::KnownDevice>,
    /// the definitions directories the analysis reads (their device packs)
    pub definitions: Vec<String>,
    /// the definitions written in the app (`wireskein_view::drafts`: their places and texts)
    pub drafts: Vec<wireskein_view::hints::DefinitionFile>,
    /// the rules of automated actions (`wireskein_view::automation`)
    pub auto_rules: Vec<wireskein_view::automation::Rule>,
    /// the rules' notices shown by the system's notifications too
    pub system_notices: bool,
    /// the automation API served at the start (turned on or off in the File menu)
    pub listen: bool,
    /// the name given to a recording's tab by the recording's path, the latest last (its tab is named so again
    /// when it is opened again)
    pub tab_names: Vec<(String, String)>,
    /// where the main window was and how large, as it was left (used at the start unless --size is given)
    pub main_window: Option<WindowPlace>,
    /// where the last window of tabs was and how large (a new one opens there)
    pub tab_window: Option<WindowPlace>,
    /// the arrangement fixed (None: kept by a version before it was one: `arrangement_carried`), what it shows and
    /// how large its parts are
    pub fixed: Option<bool>,
    pub shell: Option<ShellKept>,
    pub sizes: crate::shell::Sizes,
    /// the theme chosen (None: `dark`, a version before's)
    pub theme: Option<crate::prefs::Theme>,
    /// frame times and memory in the status line
    pub dev: bool,
}

/// What the fixed arrangement shows, as kept (the tools opened and the settings are the run's own): the ribbon's
/// tab and whether its band and the lists below are folded. `side`: what a version before this arrangement kept (the
/// item of its bar on the left), read and let go.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShellKept {
    pub side: crate::shell::Side,
    pub detail_open: bool,
    pub tab: wireskein_view::ribbon::RibbonTab,
    /// (by a name of its own since the band is folded at first: what a version before kept is that version's default)
    pub band_folded: bool,
    pub bottom_open: bool,
}

impl Default for ShellKept {
    fn default() -> Self {
        ShellKept {
            side: Default::default(),
            detail_open: true,
            tab: Default::default(),
            band_folded: true,
            bottom_open: true,
        }
    }
}

impl ShellKept {
    pub fn of(s: &crate::shell::Shell, screen: &wireskein_view::ribbon::Screen) -> ShellKept {
        ShellKept {
            side: Default::default(),
            detail_open: s.detail_open,
            tab: screen.tab,
            band_folded: screen.folded,
            bottom_open: screen.bottom_open,
        }
    }
    /// Put in place: the shell's part given back, the session's set.
    pub fn put(&self, screen: &mut wireskein_view::ribbon::Screen) -> crate::shell::Shell {
        screen.tab = self.tab;
        screen.folded = self.band_folded;
        screen.bottom_open = self.bottom_open;
        crate::shell::Shell {
            detail_open: self.detail_open,
            ..Default::default()
        }
    }
}

/// The fixed arrangement kept by a name (`Config::layouts` holds it, or a dock's state).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FixedKept {
    pub fixed: ShellKept,
    pub sizes: crate::shell::Sizes,
}

/// A window's place on the screen: its outer top-left corner (None: where the system puts it) and its inner size,
/// in points.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowPlace {
    pub pos: Option<[f32; 2]>,
    pub size: [f32; 2],
}

impl WindowPlace {
    /// A place that can be used: a size of at least 200 x 120, a corner not far off the screen's origin (a window
    /// left on a monitor since unplugged still comes back where it can be seen).
    pub fn sane(self) -> Option<WindowPlace> {
        let ok = |v: f32| v.is_finite();
        if !(ok(self.size[0]) && ok(self.size[1])) || self.size[0] < 200.0 || self.size[1] < 120.0 {
            return None;
        }
        let pos = self.pos.filter(|p| {
            ok(p[0]) && ok(p[1]) && p[0] > -10_000.0 && p[1] > -10_000.0 && p[0] < 20_000.0 && p[1] < 20_000.0
        });
        Some(WindowPlace {
            pos,
            size: [self.size[0].min(16_000.0), self.size[1].min(16_000.0)],
        })
    }
}

/// The config file's path (None where the OS gives no place for it): `gui.json` in WireSkein's directory
/// (`wireskein_capture::driver::wireskein_dir`: `WIRESKEIN_CONFIG_DIR`, else a portable app's `wireskein-config`
/// beside it, else the OS's config directory's `wireskein`).
pub fn path() -> Option<PathBuf> {
    Some(wireskein_capture::driver::wireskein_dir()?.join("gui.json"))
}

/// Where the settings are kept and why there, for `--where`: (the directory, "WIRESKEIN_CONFIG_DIR" | "portable" |
/// "user").
pub fn place() -> Option<(PathBuf, &'static str)> {
    use wireskein_capture::driver;
    let d = driver::wireskein_dir()?;
    let why = if std::env::var_os("WIRESKEIN_CONFIG_DIR").is_some_and(|v| !v.is_empty()) {
        "WIRESKEIN_CONFIG_DIR"
    } else if driver::portable_dir().is_some_and(|p| p == d) {
        "portable"
    } else {
        "user"
    };
    Some((d, why))
}

impl Config {
    pub fn load_from(p: &std::path::Path) -> Config {
        Self::read_from(p).0
    }
    /// The settings of a file, and whether some of it could not be read (left out: the defaults there).
    fn read_from(p: &std::path::Path) -> (Config, bool) {
        let Ok(b) = std::fs::read(p) else {
            return Default::default();
        };
        if let Ok(c) = serde_json::from_slice(&b) {
            return (c, false);
        }
        // each setting by itself, those that cannot be read left out
        let all: serde_json::Map<String, serde_json::Value> = serde_json::from_slice(&b).unwrap_or_default();
        let mut kept = serde_json::Map::new();
        for (k, v) in all {
            let one = serde_json::Map::from_iter([(k.clone(), v.clone())]);
            if serde_json::from_value::<Config>(one.into()).is_ok() {
                kept.insert(k, v);
            }
        }
        (serde_json::from_value(kept.into()).unwrap_or_default(), true)
    }
    /// The settings the app starts with; where some could not be read, the file as it was is copied beside it before
    /// it is written again: the copy.
    pub fn start_with(p: &std::path::Path) -> (Config, Option<PathBuf>) {
        let (c, unread) = Self::read_from(p);
        let copy = |n: usize| {
            p.with_extension(if n < 2 {
                "json.bad".into()
            } else {
                format!("json.bad{n}")
            })
        };
        let free = (1..100).map(copy).find(|q| !q.exists()).filter(|_| unread);
        (c, free.filter(|q| std::fs::copy(p, q).is_ok()))
    }
    pub fn save_to(&self, p: &std::path::Path) -> Result<(), String> {
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        // written beside and moved over, so a crash leaves the old one
        let tmp = p.with_extension("json.tmp");
        std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, p).map_err(|e| e.to_string())
    }
    /// The panels as a version before the fixed arrangement left them (`dock` with no `fixed`): kept by a name of
    /// their own, to come back to from "View > Arrangement"; this start begins with the fixed one.
    pub fn arrangement_carried(&mut self, lang: Lang) {
        if self.fixed.is_some() {
            return;
        }
        self.fixed = Some(true);
        if let Some(d) = self.dock.take() {
            let name = wireskein_view::text::tr("arrange.before", lang).to_string();
            self.layouts.insert(name, d);
        }
    }
    /// A path opened: first in the recent ones.
    pub fn opened(&mut self, p: &str) {
        self.recent.retain(|x| x != p);
        self.recent.insert(0, p.into());
        self.recent.truncate(RECENT_MAX);
    }
    /// A recording's channel layout kept (the oldest dropped past `LAYOUTS_MAX`).
    pub fn keep_channels(&mut self, p: &str, layout: serde_json::Value) {
        self.channels.retain(|(k, _)| k != p);
        self.channels.push((p.into(), layout));
        let n = self.channels.len();
        if n > LAYOUTS_MAX {
            self.channels.drain(..n - LAYOUTS_MAX);
        }
    }
    pub fn channels_of(&self, p: &str) -> Option<&serde_json::Value> {
        self.channels.iter().rev().find(|(k, _)| k == p).map(|(_, v)| v)
    }
    /// The name given to a recording's tab kept (None: let go); the oldest dropped past `TAB_NAMES_MAX`.
    pub fn keep_tab_name(&mut self, p: &str, name: Option<&str>) {
        self.tab_names.retain(|(k, _)| k != p);
        if let Some(n) = name {
            self.tab_names.push((p.into(), n.into()));
        }
        let n = self.tab_names.len();
        if n > TAB_NAMES_MAX {
            self.tab_names.drain(..n - TAB_NAMES_MAX);
        }
    }
    pub fn tab_name_of(&self, p: &str) -> Option<&str> {
        self.tab_names
            .iter()
            .rev()
            .find(|(k, _)| k == p)
            .map(|(_, v)| v.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kept_and_read_back() {
        let d = std::env::temp_dir().join(format!("wireskein-gui-config-{}", std::process::id()));
        let p = d.join("wireskein").join("gui.json");
        let mut c = Config {
            lang: Some(Lang::Ja),
            ..Default::default()
        };
        for k in 0..20 {
            c.opened(&format!("f{k}"));
        }
        c.opened("f3");
        c.keep_channels("f3", serde_json::json!({"x": 1}));
        c.keep_tab_name("f3", Some("boot log"));
        c.keep_tab_name("f4", Some("x"));
        c.keep_tab_name("f4", None);
        c.tab_window = Some(WindowPlace {
            pos: Some([40.0, 60.0]),
            size: [900.0, 700.0],
        });
        c.save_to(&p).unwrap();
        let r = Config::load_from(&p);
        assert_eq!(r.lang, Some(Lang::Ja));
        assert_eq!(r.recent.len(), RECENT_MAX);
        assert_eq!(r.recent[0], "f3");
        assert_eq!(r.channels_of("f3"), Some(&serde_json::json!({"x": 1})));
        assert_eq!((r.tab_name_of("f3"), r.tab_name_of("f4")), (Some("boot log"), None));
        assert_eq!(r.tab_window, c.tab_window);
        assert_eq!(r.main_window, None);
        // a place too small or far off: not used as it is
        let tiny = WindowPlace {
            pos: None,
            size: [50.0, 40.0],
        };
        assert_eq!(tiny.sane(), None);
        let far = WindowPlace {
            pos: Some([-90_000.0, 0.0]),
            size: [800.0, 600.0],
        };
        assert_eq!(far.sane().unwrap().pos, None);
        // a broken file: the defaults
        std::fs::write(&p, "{nope").unwrap();
        assert!(Config::load_from(&p).recent.is_empty());
        // one setting that cannot be read: the others kept, and the file as it was
        std::fs::write(&p, r#"{"recent": ["a"], "snap": "sometimes"}"#).unwrap();
        let (c, copy) = Config::start_with(&p);
        assert_eq!(c.recent, ["a"]);
        assert!(std::fs::read_to_string(copy.unwrap()).unwrap().contains("sometimes"));
        c.save_to(&p).unwrap();
        assert_eq!(Config::start_with(&p).1, None);
        let _ = std::fs::remove_dir_all(&d);
    }
}
