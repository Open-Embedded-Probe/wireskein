//! A rule's sound (`automation::Action::Sound`, gui study §18.132): the system's own sound played by the player the
//! system has, tried in turn, started without waiting (a thread takes its end). No audio crate: those need the sound
//! system's development files to build; the way a sound is played is kept here, to be put in place of later.

use std::process::{Command, Stdio};

/// The players tried, with their arguments, in turn.
fn players() -> &'static [(&'static str, &'static [&'static str])] {
    #[cfg(target_os = "linux")]
    {
        &[
            ("canberra-gtk-play", &["-i", "complete"]),
            ("paplay", &["/usr/share/sounds/freedesktop/stereo/complete.oga"]),
            ("pw-play", &["/usr/share/sounds/freedesktop/stereo/complete.oga"]),
        ]
    }
    #[cfg(target_os = "macos")]
    {
        &[("afplay", &["/System/Library/Sounds/Glass.aiff"])]
    }
    #[cfg(target_os = "windows")]
    {
        &[(
            "powershell",
            &[
                "-NoProfile",
                "-Command",
                "(New-Object Media.SoundPlayer 'C:\\Windows\\Media\\Windows Notify System Generic.wav').PlaySync()",
            ],
        )]
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        &[]
    }
}

/// A program of the system's started from the app: on Windows without a console window of its own (the app is
/// a GUI one, without a console, in release: PowerShell would open one for the while it runs).
pub(crate) fn quiet(program: &str) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c
}

/// The sound played by the first player that starts. Err: none did (what was tried).
pub fn play() -> Result<(), String> {
    let mut tried = vec![];
    for (program, args) in players() {
        match quiet(program)
            .args(*args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(mut child) => {
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
                return Ok(());
            }
            Err(_) => tried.push(*program),
        }
    }
    Err(tried.join(", "))
}
