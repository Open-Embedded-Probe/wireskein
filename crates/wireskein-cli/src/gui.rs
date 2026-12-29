//! `wireskein-rs gui`: the desktop app, `wireskein-gui`, started with the arguments as they are given (its own say what
//! is wrong with them). The one beside this command, as every package has the two, else the one on PATH.

use crate::PROG;
use std::path::PathBuf;
use std::process::ExitCode;

const APP: &str = "wireskein-gui";

/// The app: beside this command, else by its name (looked for on PATH as it is started).
fn app() -> PathBuf {
    let name = format!("{APP}{}", std::env::consts::EXE_SUFFIX);
    std::env::current_exe()
        .ok()
        .map(|me| me.with_file_name(&name))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| name.into())
}

/// Waits for the app as it would be waited for started by its own name, and ends with its exit code. (With the app
/// already open, it hands the files over and ends at once.)
pub fn gui(args: &[String]) -> ExitCode {
    if args.first().is_some_and(|a| a == "-h" || a == "--help") {
        crate::print_usage();
        return ExitCode::SUCCESS;
    }
    match std::process::Command::new(app()).args(args).status() {
        // (ended by a signal: no code of its own)
        Ok(s) => s.code().map_or(ExitCode::FAILURE, |c| {
            u8::try_from(c).map_or(ExitCode::FAILURE, ExitCode::from)
        }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            eprintln!(
                "{PROG} gui: no desktop app: {APP} is neither beside {PROG} nor on PATH (each release's installers and \
                 portable app hold both)"
            );
            ExitCode::FAILURE
        }
        Err(e) => {
            eprintln!("{PROG} gui: {APP}: {e}");
            ExitCode::FAILURE
        }
    }
}
