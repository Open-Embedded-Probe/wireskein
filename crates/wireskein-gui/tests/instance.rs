//! The app's program itself, without a window: where its settings go (`--where`: a portable app's
//! `wireskein-config` beside it, `WIRESKEIN_CONFIG_DIR`, the user's config directory), and a start that hands its
//! files to the app open and ends (`single`), the app open stood in for by the library's first start.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};
use wireskein_gui::single::{self, Ask, Claim};

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("wsk-gui-instance-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// The program, with a home of its own and no settings directory given.
fn gui(exe: &Path, home: &Path) -> Command {
    let mut c = Command::new(exe);
    c.env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("APPDATA", home.join("AppData"))
        .env_remove("WIRESKEIN_CONFIG_DIR");
    c
}

fn said(c: &mut Command) -> String {
    let o = c.output().unwrap();
    assert!(o.status.success(), "{o:?}");
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

#[test]
fn settings_beside_a_portable_app_else_the_users() {
    let d = temp("where");
    let home = d.join("home");
    // the program copied to a folder of its own, as the portable archive unpacks
    let app = d.join("wireskein-x-portable");
    std::fs::create_dir_all(&app).unwrap();
    let exe = app.join(Path::new(env!("CARGO_BIN_EXE_wireskein-gui")).file_name().unwrap());
    // (a link where the filesystem allows it: the program is large unoptimised)
    if std::fs::hard_link(env!("CARGO_BIN_EXE_wireskein-gui"), &exe).is_err() {
        std::fs::copy(env!("CARGO_BIN_EXE_wireskein-gui"), &exe).unwrap();
    }
    // no folder beside it: the user's
    let s = said(gui(&exe, &home).arg("--where"));
    assert!(s.ends_with("(user)"), "{s}");
    if cfg!(target_os = "linux") {
        assert!(
            s.starts_with(&home.join(".config").join("wireskein").display().to_string()),
            "{s}"
        );
    }
    // the folder beside it: there, nothing in the home
    std::fs::create_dir(app.join("wireskein-config")).unwrap();
    let s = said(gui(&exe, &home).arg("--where"));
    assert_eq!(s, format!("{} (portable)", app.join("wireskein-config").display()));
    // the variable first
    let s = said(gui(&exe, &home).arg("--where").env("WIRESKEIN_CONFIG_DIR", d.join("v")));
    assert_eq!(s, format!("{} (WIRESKEIN_CONFIG_DIR)", d.join("v").display()));
    assert!(!home.exists(), "nothing written to the home");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_later_start_hands_its_files_over_and_ends() {
    let d = temp("hand");
    let conf = d.join("conf");
    let Claim::Primary(first) = single::claim(&conf, &Ask::default(), single::WAIT) else {
        panic!("the first start is the app")
    };
    // the program started on two files, from a working directory of its own
    let work = d.join("work");
    std::fs::create_dir_all(&work).unwrap();
    let t = Instant::now();
    let o = gui(Path::new(env!("CARGO_BIN_EXE_wireskein-gui")), &d.join("home"))
        .args(["a.sr", "sub/b.vcd", "--part", "2"])
        .env("WIRESKEIN_CONFIG_DIR", &conf)
        .current_dir(&work)
        .output()
        .unwrap();
    assert!(o.status.success(), "{o:?}");
    assert!(t.elapsed() < Duration::from_secs(20));
    let got = first.inbox.take();
    let want = Ask {
        paths: vec![
            work.join("a.sr").to_string_lossy().into_owned(),
            work.join("sub/b.vcd").to_string_lossy().into_owned(),
        ],
        part: 2,
    };
    assert_eq!(got, vec![want]);
    // started with nothing: still handed over (the app open comes to the front)
    let o = gui(Path::new(env!("CARGO_BIN_EXE_wireskein-gui")), &d.join("home"))
        .env("WIRESKEIN_CONFIG_DIR", &conf)
        .output()
        .unwrap();
    assert!(o.status.success(), "{o:?}");
    assert_eq!(first.inbox.take(), vec![Ask::default()]);
    drop(first);
    let _ = std::fs::remove_dir_all(&d);
}
