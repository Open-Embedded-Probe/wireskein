//! wireskein-gui: WireSkein's desktop app (`wireskein-gui --help`).

// no console window on Windows when started from the desktop; what it prints goes to the console it was started
// from (`console`)
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::process::ExitCode;
use wireskein_gui::args::{self, Parsed};

/// Windows: a program of the windows subsystem has no console of its own; the one it was started from is attached
/// so `--version`, `--help` and errors are seen (a pipe or a file given as its output is used as it is).
fn console() {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn AttachConsole(process: u32) -> i32;
        }
        const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
        // SAFETY: no preconditions; it fails harmlessly when there is no parent console or one is attached
        unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
    }
}

fn main() -> ExitCode {
    console();
    match args::from_env() {
        Parsed::Print(s) => {
            println!("{s}");
            ExitCode::SUCCESS
        }
        Parsed::Fail(e) => {
            eprintln!("wireskein-gui: {e}\n\n{}", args::USAGE);
            ExitCode::from(2)
        }
        Parsed::Run(a) => match wireskein_gui::run(a) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("wireskein-gui: {e}");
                ExitCode::FAILURE
            }
        },
    }
}
