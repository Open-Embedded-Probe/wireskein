//! One app per user and settings directory (docs/tutorial.md §3.1, §5): a second start hands its files to the app
//! already open, which opens them in its tabs and comes to the front; the second start ends there. The OS's "open"
//! of a file (macOS's open events, `macos`) comes into the same inbox.
//!
//! The first start takes `gui-instance.lock` in the settings directory (a lock the OS lets go when the process
//! ends, however it ends), listens on 127.0.0.1 on a port of its own and writes `{"port", "token", "pid"}` to
//! `gui-instance.json` beside it, a file only the user can read (as the automation API's token file). A later start
//! finds the lock taken, reads the file and sends, on one connection:
//!
//! ```text
//! wireskein-gui-open/1
//! TOKEN
//! {"paths": [...], "part": K}
//! ```
//!
//! its paths made absolute from its own working directory; the app answers `ok` once they are in its inbox. A start
//! that cannot hand them over (no answer within `WAIT`, a filesystem without locks) runs as an app of its own: the
//! files open either way. Not tried at all with `--new-instance`, `--no-config`, `--synth`, `--bench`, `--shot`.

use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The lock the app open holds.
pub const LOCK: &str = "gui-instance.lock";
/// Where it says how to reach it.
pub const FILE: &str = "gui-instance.json";
/// The first line of a request.
pub const PROTO: &str = "wireskein-gui-open/1";
/// How long a later start tries to reach the app open (it may be starting itself).
pub const WAIT: Duration = Duration::from_secs(5);
/// The largest request taken.
const MAX_ASK: u64 = 1 << 20;

/// Files to open: another start's, or the OS's.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ask {
    pub paths: Vec<String>,
    /// the part of each recording (`--part`)
    pub part: usize,
}

type Wake = Arc<dyn Fn() + Send + Sync>;

/// What has come for the app to open, and how to wake it (its frame drawn) when more comes.
#[derive(Clone, Default)]
pub struct Inbox {
    inner: Arc<Mutex<(Vec<Ask>, Option<Wake>)>>,
}

impl Inbox {
    pub fn push(&self, a: Ask) {
        let wake = {
            let Ok(mut g) = self.inner.lock() else { return };
            g.0.push(a);
            g.1.clone()
        };
        if let Some(w) = wake {
            w();
        }
    }
    /// What came since the last time.
    pub fn take(&self) -> Vec<Ask> {
        self.inner
            .lock()
            .map(|mut g| std::mem::take(&mut g.0))
            .unwrap_or_default()
    }
    /// How to wake the app (woken at once when something already came).
    pub fn set_wake(&self, w: Wake) {
        let now = {
            let Ok(mut g) = self.inner.lock() else { return };
            g.1 = Some(w.clone());
            !g.0.is_empty()
        };
        if now {
            w();
        }
    }
}

/// The app open: its lock held, its port served.
pub struct Primary {
    pub inbox: Inbox,
    pub port: u16,
    token: String,
    file: PathBuf,
    stop: Arc<AtomicBool>,
    // held while the app runs (let go by the OS when it ends)
    _lock: File,
}

impl Drop for Primary {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // the accepting thread woken to see it
        let _ = TcpStream::connect_timeout(&([127, 0, 0, 1], self.port).into(), Duration::from_millis(200));
        if std::fs::read_to_string(&self.file).is_ok_and(|t| t.contains(&self.token)) {
            let _ = std::fs::remove_file(&self.file);
        }
    }
}

/// What a start is.
pub enum Claim {
    /// the first: it runs the app and takes what later starts send
    Primary(Primary),
    /// its files handed to the app open: this start ends
    Handed,
    /// an app of its own, with why it could not be either (the files open here)
    Alone(String),
}

#[derive(Serialize, Deserialize)]
struct Doc {
    app: String,
    proto: String,
    port: u16,
    token: String,
    pid: u32,
}

/// Paths made absolute from `cwd` (the app open has a working directory of its own).
pub fn absolute(paths: &[PathBuf], cwd: &Path) -> Vec<String> {
    paths
        .iter()
        .map(|p| {
            if p.is_absolute() { p.clone() } else { cwd.join(p) }
                .to_string_lossy()
                .into_owned()
        })
        .collect()
}

/// This start's place among the apps of the settings directory `dir`: the first one, or one whose `ask` is handed
/// to the first (tried for up to `wait`).
pub fn claim(dir: &Path, ask: &Ask, wait: Duration) -> Claim {
    if let Err(e) = std::fs::create_dir_all(dir) {
        return Claim::Alone(format!("{}: {e}", dir.display()));
    }
    let lock = match std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join(LOCK))
    {
        Ok(f) => f,
        Err(e) => return Claim::Alone(format!("{}: {e}", dir.join(LOCK).display())),
    };
    match lock.try_lock() {
        Ok(()) => match serve(dir, lock) {
            Ok(p) => Claim::Primary(p),
            Err(e) => Claim::Alone(e),
        },
        Err(std::fs::TryLockError::WouldBlock) => match hand(dir, ask, wait) {
            Ok(()) => Claim::Handed,
            Err(e) => Claim::Alone(e),
        },
        Err(std::fs::TryLockError::Error(e)) => Claim::Alone(format!("{}: {e}", dir.join(LOCK).display())),
    }
}

/// The first start: listening, the file written.
fn serve(dir: &Path, lock: File) -> Result<Primary, String> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|e| format!("127.0.0.1: {e}"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let token = crate::remote::token()?;
    let file = dir.join(FILE);
    let doc = Doc {
        app: "wireskein-gui".into(),
        proto: PROTO.into(),
        port,
        token: token.clone(),
        pid: std::process::id(),
    };
    crate::remote::write_private(&file, &serde_json::to_string_pretty(&doc).unwrap_or_default())?;
    let inbox = Inbox::default();
    let stop = Arc::new(AtomicBool::new(false));
    let (ib, st, tok) = (inbox.clone(), stop.clone(), token.clone());
    std::thread::Builder::new()
        .name("wireskein-instance".into())
        .spawn(move || {
            for conn in listener.incoming() {
                if st.load(Ordering::Relaxed) {
                    break;
                }
                let Ok(conn) = conn else { continue };
                // one at a time: a request is a few lines
                take(conn, &tok, &ib);
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(Primary {
        inbox,
        port,
        token,
        file,
        stop,
        _lock: lock,
    })
}

/// A request read, checked and put in the inbox; `ok` answered (`no` to anything else).
fn take(conn: TcpStream, token: &str, inbox: &Inbox) {
    let _ = conn.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = conn.set_write_timeout(Some(Duration::from_secs(5)));
    let Ok(read) = conn.try_clone() else { return };
    let mut r = BufReader::new(read.take(MAX_ASK));
    let line = |r: &mut BufReader<std::io::Take<TcpStream>>| {
        let mut s = String::new();
        r.read_line(&mut s).ok().map(|_| s.trim_end().to_string())
    };
    let ok = (|| {
        if line(&mut r)? != PROTO {
            return None;
        }
        if !crate::remote::same(&line(&mut r)?, token) {
            return None;
        }
        serde_json::from_str::<Ask>(&line(&mut r)?).ok()
    })();
    // in the inbox before `ok` is answered (the later start ends on it)
    let answer: &[u8] = match ok {
        Some(a) => {
            inbox.push(a);
            b"ok\n"
        }
        None => b"no\n",
    };
    let mut w = conn;
    let _ = w.write_all(answer);
}

/// A later start: `ask` sent to the app open, tried until `wait` is over.
fn hand(dir: &Path, ask: &Ask, wait: Duration) -> Result<(), String> {
    let until = Instant::now() + wait;
    loop {
        let last = match send(&dir.join(FILE), ask) {
            Ok(()) => return Ok(()),
            Err(e) => e,
        };
        if Instant::now() >= until {
            return Err(format!("the app open did not take the files ({last})"));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// One try: the file read, the request sent, `ok` waited for.
pub fn send(file: &Path, ask: &Ask) -> Result<(), String> {
    let text = std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let doc: Doc = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))?;
    if doc.proto != PROTO {
        return Err(format!("{}: {} (want {PROTO})", file.display(), doc.proto));
    }
    let mut c = TcpStream::connect_timeout(&([127, 0, 0, 1], doc.port).into(), Duration::from_secs(1))
        .map_err(|e| format!("127.0.0.1:{}: {e}", doc.port))?;
    let _ = c.set_read_timeout(Some(Duration::from_secs(5)));
    let body = serde_json::to_string(ask).map_err(|e| e.to_string())?;
    c.write_all(format!("{PROTO}\n{}\n{body}\n", doc.token).as_bytes())
        .map_err(|e| e.to_string())?;
    let mut answer = String::new();
    BufReader::new(c).read_line(&mut answer).map_err(|e| e.to_string())?;
    if answer.trim_end() == "ok" {
        Ok(())
    } else {
        Err(format!("refused ({})", answer.trim_end()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("wsk-single-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn a_second_start_hands_its_files_to_the_first() {
        let d = dir("hand");
        let Claim::Primary(first) = claim(&d, &Ask::default(), WAIT) else {
            panic!("the first start is the app")
        };
        let woken = Arc::new(AtomicBool::new(false));
        let w = woken.clone();
        first.inbox.set_wake(Arc::new(move || w.store(true, Ordering::SeqCst)));
        let ask = Ask {
            paths: absolute(
                &[PathBuf::from("a.sr"), PathBuf::from("/x/b.vcd")],
                Path::new("/work/u"),
            ),
            part: 1,
        };
        assert_eq!(ask.paths[0], Path::new("/work/u").join("a.sr").to_string_lossy());
        assert!(matches!(claim(&d, &ask, WAIT), Claim::Handed));
        assert!(woken.load(Ordering::SeqCst));
        assert_eq!(first.inbox.take(), vec![ask.clone()]);
        assert!(first.inbox.take().is_empty());
        // a wrong token: refused
        let f = d.join(FILE);
        let t = std::fs::read_to_string(&f).unwrap();
        std::fs::write(&f, t.replace(&first.token, &"0".repeat(64))).unwrap();
        assert!(send(&f, &ask).unwrap_err().contains("refused"));
        std::fs::write(&f, &t).unwrap();
        // the first gone: its file taken away, its lock let go; the next start is the app
        drop(first);
        assert!(!f.exists());
        let Claim::Primary(again) = claim(&d, &Ask::default(), WAIT) else {
            panic!("the next start is the app")
        };
        drop(again);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn no_answer_runs_on_its_own() {
        // the lock held by someone who never answers (a file of a port nobody serves)
        let d = dir("alone");
        std::fs::create_dir_all(&d).unwrap();
        let held = File::create(d.join(LOCK)).unwrap();
        held.lock().unwrap();
        // (try_lock between handles of one process fails too, as between processes)
        let Claim::Alone(why) = claim(&d, &Ask::default(), Duration::from_millis(300)) else {
            panic!("no app answers: on its own")
        };
        assert!(why.contains("did not take"), "{why}");
        drop(held);
        let _ = std::fs::remove_dir_all(&d);
    }
}
