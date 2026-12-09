//! A rule's notice shown by the system's notifications too (`automation::Automation::system_notices`, gui study
//! §18.135): the system's own way, tried in turn, started without waiting (a thread takes its end), as a sound is
//! played (`sound.rs`). No notification crate: the text goes to the program as its arguments or its environment,
//! never through a shell, so nothing in it is read as a command.

use std::process::{Command, Stdio};

/// The program tried, with its arguments and environment, for a title and a text.
struct Way {
    program: &'static str,
    args: Vec<String>,
    env: Vec<(&'static str, String)>,
}

/// The ways tried, in turn.
fn ways(title: &str, text: &str) -> Vec<Way> {
    #[cfg(target_os = "linux")]
    {
        // libnotify's (desktops of freedesktop's notifications: GNOME, KDE, Xfce, ...); "--" so a text starting
        // with "-" is not read as an option
        vec![Way {
            program: "notify-send",
            args: vec!["--app-name=WireSkein".into(), "--".into(), title.into(), text.into()],
            env: vec![],
        }]
    }
    #[cfg(target_os = "macos")]
    {
        // the texts as the script's arguments (never part of its source)
        vec![Way {
            program: "osascript",
            args: [
                "-e",
                "on run argv",
                "-e",
                "display notification (item 2 of argv) with title (item 1 of argv)",
                "-e",
                "end run",
                title,
                text,
            ]
            .map(String::from)
            .to_vec(),
            env: vec![],
        }]
    }
    #[cfg(target_os = "windows")]
    {
        // a toast by Windows PowerShell's own app id (one of WireSkein's would have to be installed first); the
        // texts from the environment
        const SCRIPT: &str = "$m=[Windows.UI.Notifications.ToastNotificationManager,Windows.UI.Notifications,\
ContentType=WindowsRuntime];\
$x=$m::GetTemplateContent([Windows.UI.Notifications.ToastTemplateType]::ToastText02);\
$t=$x.GetElementsByTagName('text');\
[void]$t.Item(0).AppendChild($x.CreateTextNode($env:WIRESKEIN_NOTICE_TITLE));\
[void]$t.Item(1).AppendChild($x.CreateTextNode($env:WIRESKEIN_NOTICE_TEXT));\
$n=[Windows.UI.Notifications.ToastNotification,Windows.UI.Notifications,ContentType=WindowsRuntime]::new($x);\
$m::CreateToastNotifier('{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\\WindowsPowerShell\\v1.0\\powershell.exe').Show($n)";
        vec![Way {
            program: "powershell",
            args: ["-NoProfile", "-NonInteractive", "-Command", SCRIPT]
                .map(String::from)
                .to_vec(),
            env: vec![
                ("WIRESKEIN_NOTICE_TITLE", title.into()),
                ("WIRESKEIN_NOTICE_TEXT", text.into()),
            ],
        }]
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        let _ = (title, text);
        vec![]
    }
}

/// The notice shown by the first way that starts. Err: none did (what was tried).
pub fn show(title: &str, text: &str) -> Result<(), String> {
    let mut tried = vec![];
    for w in ways(title, text) {
        match Command::new(w.program)
            .args(&w.args)
            .envs(w.env.iter().map(|(k, v)| (*k, v.as_str())))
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
            Err(_) => tried.push(w.program),
        }
    }
    Err(tried.join(", "))
}
