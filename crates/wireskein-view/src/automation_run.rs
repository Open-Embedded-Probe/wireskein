//! The programs a rule of automated actions runs (`automation::Action::Run`, the desktop app only): started with
//! their arguments as given (no shell between: nothing in an argument is read as a command), standard input empty,
//! standard output let go, standard error's last lines kept for the rule's log; stopped (killed) past their time.
//! Each runs on a thread of its own that waits for it; what it came to is taken by `Programs::finished` in the
//! rules' pass.

use std::io::Read;
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// The most programs running at once (of every rule).
pub const RUNNING_MAX: usize = 8;
/// The longest time a program is given (seconds).
pub const TIMEOUT_MAX: f64 = 3600.0;
/// Its time when the rule does not say (seconds).
pub const TIMEOUT_DEFAULT: f64 = 60.0;
/// What of its standard error is kept (the last bytes).
const ERR_KEEP: usize = 4096;

/// What a program came to: whether it ended with 0, and as text (its exit, its time out, its last line of
/// standard error).
#[derive(Clone, Debug, PartialEq)]
pub struct Ended {
    pub rule: usize,
    pub ok: bool,
    pub text: String,
}

struct Running {
    rule: usize,
    rx: mpsc::Receiver<(bool, String)>,
}

/// The programs running.
#[derive(Default)]
pub struct Programs {
    running: Vec<Running>,
}

impl std::fmt::Debug for Programs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Programs({} running)", self.running.len())
    }
}

impl Clone for Programs {
    /// A copy runs nothing (what runs is waited for where it was started).
    fn clone(&self) -> Self {
        Programs::default()
    }
}

impl Programs {
    /// Whether rule `rule`'s program still runs.
    pub fn runs(&self, rule: usize) -> bool {
        self.running.iter().any(|r| r.rule == rule)
    }

    /// How many run.
    pub fn len(&self) -> usize {
        self.running.len()
    }

    pub fn is_empty(&self) -> bool {
        self.running.is_empty()
    }

    /// `program` started with `args` for rule `rule`, stopped after `timeout` seconds. Err: it could not start.
    pub fn start(&mut self, rule: usize, program: &str, args: &[String], timeout: f64) -> Result<(), String> {
        let mut child = std::process::Command::new(program)
            .args(args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .map_err(|e| format!("{program}: {e}"))?;
        let (tx, rx) = mpsc::channel();
        let err = child.stderr.take();
        let name = program.to_string();
        let limit = Duration::from_secs_f64(timeout.clamp(0.0, TIMEOUT_MAX));
        std::thread::spawn(move || {
            // its standard error read apart (a program writing much would otherwise wait on a full pipe)
            let (etx, erx) = mpsc::channel();
            if let Some(mut e) = err {
                std::thread::spawn(move || {
                    let mut kept: Vec<u8> = vec![];
                    let mut buf = [0u8; 4096];
                    while let Ok(n) = e.read(&mut buf) {
                        if n == 0 {
                            break;
                        }
                        kept.extend_from_slice(&buf[..n]);
                        if kept.len() > ERR_KEEP {
                            kept.drain(..kept.len() - ERR_KEEP);
                        }
                    }
                    let _ = etx.send(kept);
                });
            }
            let start = Instant::now();
            let status = loop {
                match child.try_wait() {
                    Ok(Some(st)) => break Ok(st),
                    Ok(None) if start.elapsed() >= limit => {
                        let _ = child.kill();
                        let _ = child.wait();
                        break Err(format!("{name}: stopped after {} s", limit.as_secs_f64()));
                    }
                    Ok(None) => std::thread::sleep(Duration::from_millis(20)),
                    Err(e) => break Err(format!("{name}: {e}")),
                }
            };
            // what it said last (not waited for long: a program it started may still hold the pipe)
            let said = erx
                .recv_timeout(Duration::from_millis(500))
                .map(|b| {
                    String::from_utf8_lossy(&b)
                        .lines()
                        .rev()
                        .find(|l| !l.trim().is_empty())
                        .unwrap_or("")
                        .trim()
                        .to_string()
                })
                .unwrap_or_default();
            let tail = |t: String| if said.is_empty() { t } else { format!("{t}: {said}") };
            let _ = tx.send(match status {
                Ok(st) if st.success() => (true, tail(format!("{name}: ended, 0"))),
                Ok(st) => (
                    false,
                    tail(match st.code() {
                        Some(c) => format!("{name}: ended, {c}"),
                        None => format!("{name}: ended by a signal"),
                    }),
                ),
                Err(e) => (false, tail(e)),
            });
        });
        self.running.push(Running { rule, rx });
        Ok(())
    }

    /// The programs that ended since (their rules' order kept as they were started).
    pub fn finished(&mut self) -> Vec<Ended> {
        let mut out = vec![];
        self.running.retain(|r| match r.rx.try_recv() {
            Ok((ok, text)) => {
                out.push(Ended { rule: r.rule, ok, text });
                false
            }
            Err(mpsc::TryRecvError::Empty) => true,
            Err(mpsc::TryRecvError::Disconnected) => {
                out.push(Ended {
                    rule: r.rule,
                    ok: false,
                    text: "its waiting ended".into(),
                });
                false
            }
        });
        out
    }

    /// A rule put in at `i` (one taken away put back): the numbers of those from it on one up.
    pub fn inserted(&mut self, i: usize) {
        for r in &mut self.running {
            if r.rule >= i {
                r.rule += 1;
            }
        }
    }

    /// Rule `i` removed: its programs no longer told (they still end in their time), the later rules' numbers.
    pub fn removed(&mut self, i: usize) {
        self.running.retain(|r| r.rule != i);
        for r in &mut self.running {
            if r.rule > i {
                r.rule -= 1;
            }
        }
    }
}
