//! Where a run's files are read from: its directory, or what a page was given of it (the web app has no paths).

use std::path::Path;
use wireskein_io::Capture;

/// A run's files: run.json, and the captures by the names it gives them.
pub trait Files {
    /// The run as its report names it.
    fn name(&self) -> String;
    /// run.json's text; why it cannot be read, as said to the user.
    fn run_json(&self) -> Result<String, String>;
    fn capture(&self, file: &str) -> Result<Capture, String>;
}

/// A run in a directory.
pub struct Dir<'a>(pub &'a Path);

impl Files for Dir<'_> {
    fn name(&self) -> String {
        crate::report::run_name(self.0)
    }
    fn run_json(&self) -> Result<String, String> {
        std::fs::read_to_string(self.0.join("run.json")).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound if self.0.is_dir() => format!(
                "{}: no run.json in it (a directory is read as a test run; for a recording, name its file)",
                self.0.display()
            ),
            std::io::ErrorKind::NotFound => format!("{}: no such file", self.0.display()),
            _ => format!("{}: {e}", self.0.display()),
        })
    }
    fn capture(&self, file: &str) -> Result<Capture, String> {
        wireskein_io::read(&self.0.join(file))
    }
}
