//! An address opened in the user's browser (Help): by what the system opens everything with, started without waiting.
//! (egui's own way, its `links` feature, brings the whole of the Unicode tables for reading any address: ours are
//! the few of `wireskein_view::links`.)

use crate::sound::quiet;
use std::process::Stdio;

/// What opens an address, and its arguments before it.
const OPENER: (&str, &[&str]) = if cfg!(target_os = "windows") {
    ("rundll32", &["url.dll,FileProtocolHandler"])
} else if cfg!(target_os = "macos") {
    ("open", &[])
} else {
    ("xdg-open", &[])
};

/// The address opened. Err: why nothing was started.
pub fn open(url: &str) -> Result<(), String> {
    let (program, before) = OPENER;
    let mut child = quiet(program)
        .args(before)
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("{program}: {e}"))?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}
