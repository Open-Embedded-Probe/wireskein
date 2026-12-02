//! What the app keeps for its user between runs, in a small JSON file in the OS's config directory
//! (`$XDG_CONFIG_HOME/wireskein/gui.json` or `~/.config/...` on Linux, `%APPDATA%\wireskein\gui.json` on Windows,
//! `~/Library/Application Support/wireskein/gui.json` on macOS): the language, the theme, the recent files, the
//! panels' layout and the named ones, the keys, the snapping of markers, the channel layouts of the recordings seen,
//! the capture form and its presets, the definitions directories of the analysis, the names given to the tabs of
//! the recordings opened.
//! A file that cannot be read is left alone and the defaults are used.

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
    /// the panels as they were left (egui_dock's state)
    pub dock: Option<serde_json::Value>,
    /// layouts of panels kept by name
    pub layouts: BTreeMap<String, serde_json::Value>,
    pub keymap: Option<Keymap>,
    pub snap: bool,
    /// a recording's channel layout (names, colours, order, groups, buses) by its path, the latest last
    pub channels: Vec<(String, serde_json::Value)>,
    /// the capture forms kept by name
    pub capture_presets: Vec<wireskein_view::capture::Preset>,
    /// the capture form as it was left
    pub capture_form: Option<wireskein_view::capture::Settings>,
    /// the definitions directories the analysis reads (their device packs)
    pub definitions: Vec<String>,
    /// the automation API served at the start (turned on or off in the File menu)
    pub listen: bool,
    /// the name given to a recording's tab by the recording's path, the latest last (its tab is named so again
    /// when it is opened again)
    pub tab_names: Vec<(String, String)>,
}

/// The config file's path (None where the OS gives no place for it).
pub fn path() -> Option<PathBuf> {
    let env = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let base = if cfg!(windows) {
        env("APPDATA")
    } else if cfg!(target_os = "macos") {
        env("HOME").map(|h| h.join("Library/Application Support"))
    } else {
        env("XDG_CONFIG_HOME").or_else(|| env("HOME").map(|h| h.join(".config")))
    }?;
    Some(base.join("wireskein").join("gui.json"))
}

impl Config {
    pub fn load_from(p: &std::path::Path) -> Config {
        std::fs::read(p)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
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
        c.save_to(&p).unwrap();
        let r = Config::load_from(&p);
        assert_eq!(r.lang, Some(Lang::Ja));
        assert_eq!(r.recent.len(), RECENT_MAX);
        assert_eq!(r.recent[0], "f3");
        assert_eq!(r.channels_of("f3"), Some(&serde_json::json!({"x": 1})));
        assert_eq!((r.tab_name_of("f3"), r.tab_name_of("f4")), (Some("boot log"), None));
        // a broken file: the defaults
        std::fs::write(&p, "{nope").unwrap();
        assert!(Config::load_from(&p).recent.is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }
}
