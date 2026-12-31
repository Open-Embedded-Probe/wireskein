//! Files read ahead of being opened: a long one read on a thread of its own, so that the window is drawn meanwhile,
//! and handed to the session (`Session::read_ahead`), whose `OpenPath` then takes it as if it had read it just then.
//! And the other way: a long recording written on a thread before it is saved (`Writing`, `Session::save_ahead`), whose
//! save then only puts the file in its place. A frontend with a disk only (feature `native`).
use crate::command::Command;
use crate::document::Document;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, sync_channel};
use std::time::Instant;

/// Files of so many bytes in all are read ahead; what is shorter opens within a frame or two.
pub const LONG: u64 = 1 << 20;

/// What is opened in a tab: a file, or the CSV made of a shot's files.
#[derive(Clone, Debug, PartialEq)]
pub enum Opened {
    Path(String),
    /// those captured together, the one the others are aligned to first (`wireskein_io::alignment::sets`)
    Set(Vec<String>),
    Made {
        name: String,
        text: String,
    },
}

/// A recording read, or why it could not be, as `Document::open_path` gave it.
pub struct Ahead {
    pub path: PathBuf,
    pub part: usize,
    pub read: Result<Document, String>,
}

/// What `Reader::pump` gives.
pub enum Got {
    /// one to be opened now, what was read of it, the part asked for, and when it was asked for
    Read {
        what: Opened,
        read: Vec<Ahead>,
        part: usize,
        since: Instant,
    },
    /// the files asked for together are all read
    End,
}

struct Batch {
    files: Vec<String>,
    part: usize,
    since: Instant,
    rx: Option<Receiver<(Opened, Vec<Ahead>)>>,
}

/// The files being read ahead: those asked for together one after another, and one such lot after another (so that
/// two long ones are not in memory and on the processor at once).
pub struct Reader {
    lots: VecDeque<Batch>,
    /// asks the window for a frame
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl Reader {
    pub fn new(wake: Arc<dyn Fn() + Send + Sync>) -> Reader {
        Reader {
            lots: VecDeque::new(),
            wake,
        }
    }

    /// Files to be read after those asked for before.
    pub fn ask(&mut self, files: Vec<String>, part: usize) {
        self.lots.push_back(Batch {
            files,
            part,
            since: Instant::now(),
            rx: None,
        });
        self.start();
    }

    /// The files of the lot being read.
    pub fn reading(&self) -> Option<&[String]> {
        self.lots.front().map(|b| &b.files[..])
    }

    /// Nothing more of them opened (the file being read is read to its end, and let go).
    pub fn stop(&mut self) {
        self.lots.clear();
    }

    fn start(&mut self) {
        let Some(b) = self.lots.front_mut().filter(|b| b.rx.is_none()) else {
            return;
        };
        // (one waits to be taken while the next is read: no more of them in memory)
        let (tx, rx) = sync_channel(1);
        b.rx = Some(rx);
        let (files, part, wake) = (b.files.clone(), b.part, self.wake.clone());
        let spawned = std::thread::Builder::new()
            .name("wireskein-read".into())
            .spawn(move || {
                for what in joined(files) {
                    let read = read(&what, part);
                    if tx.send((what, read)).is_err() {
                        return;
                    }
                    wake();
                }
                drop(tx);
                wake();
            });
        if spawned.is_err() {
            // no thread to be had: opened as they are, read as they are opened
            let (tx, rx) = std::sync::mpsc::sync_channel(b.files.len());
            for f in &b.files {
                let _ = tx.send((Opened::Path(f.clone()), vec![]));
            }
            b.rx = Some(rx);
        }
    }

    /// What was read since: one thing at a time, None while there is nothing yet.
    pub fn pump(&mut self) -> Option<Got> {
        let b = self.lots.front_mut()?;
        match b.rx.as_ref()?.try_recv() {
            Ok((what, read)) => Some(Got::Read {
                what,
                read,
                part: b.part,
                since: b.since,
            }),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                self.lots.pop_front();
                self.start();
                Some(Got::End)
            }
        }
    }
}

/// A file read on a thread of its own for a command that reads one into the recording open (`Session::reads_long`: read
/// again from the disk, one to compare with, one beside it), which is done once it is there.
pub struct Fetch {
    pub cmd: Command,
    pub path: PathBuf,
    rx: Receiver<Ahead>,
}

impl Fetch {
    /// None: no thread to be had.
    pub fn start(cmd: Command, path: PathBuf, part: usize, wake: Arc<dyn Fn() + Send + Sync>) -> Option<Fetch> {
        let (tx, rx) = sync_channel(1);
        let p = path.clone();
        std::thread::Builder::new()
            .name("wireskein-read".into())
            .spawn(move || {
                let _ = tx.send(one(p, part));
                wake();
            })
            .ok()?;
        Some(Fetch { cmd, path, rx })
    }

    /// What was read, to be handed to the session (`Session::read_ahead`) before the command: None while it is read;
    /// nothing where its thread is gone (read as the command is done).
    pub fn pump(&self) -> Option<Vec<Ahead>> {
        match self.rx.try_recv() {
            Ok(a) => Some(vec![a]),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(vec![]),
        }
    }
}

/// How many bytes the files are in all (a folder, or one that is not there: none).
pub fn bytes_of(files: &[String]) -> u64 {
    (files.iter().filter_map(|f| std::fs::metadata(f).ok()))
        .filter(|m| m.is_file())
        .map(|m| m.len())
        .sum()
}

/// Whether a path is a test run's (its folder, or its run.json), not a recording's.
pub fn is_run(path: &Path) -> bool {
    path.is_dir() || path.file_name().is_some_and(|n| n == "run.json")
}

/// Recordings of so many changes and samples are written ahead (a file's: of `LONG` bytes); what is shorter is written
/// within a frame or two.
pub const MANY: usize = 200_000;

/// A recording in no WireSkein file yet, to be written beside the place it is saved to: `run` on a thread of the
/// frontend's, then given back to the session (`Session::written`) and the save asked for again. Let go, what it wrote
/// goes with it.
pub struct Writing {
    pub(crate) to: PathBuf,
    /// the recording it is of (`Document::generation`), and what it carried when it was begun
    pub(crate) generation: u64,
    pub(crate) carried: Vec<(String, Vec<u8>)>,
    tmp: PathBuf,
    from: Origin,
    done: Option<Result<(), String>>,
}

enum Origin {
    Memory(Arc<wireskein_io::Capture>),
    File(PathBuf),
}

impl Writing {
    /// None: short, or saved another way (into the file it is in; one that changed since it was read).
    pub(crate) fn of(d: &Document, to: &Path) -> Option<Writing> {
        use crate::document::Source;
        let from = match &d.source {
            Source::Memory(cap) => {
                let n = |p: &wireskein_io::Part| {
                    p.lines.iter().map(|l| l.edges.len()).sum::<usize>()
                        + p.analog.iter().map(|a| a.values.len()).sum::<usize>()
                };
                if cap.parts.iter().map(n).sum::<usize>() < MANY {
                    return None;
                }
                Origin::Memory(cap.clone())
            }
            Source::Path(p) if d.saved_as_new() && !d.disk_changed() => {
                let same = to.exists() && std::fs::canonicalize(to).ok() == std::fs::canonicalize(p).ok();
                if same || std::fs::metadata(p).map_or(0, |m| m.len()) < LONG {
                    return None;
                }
                Origin::File(p.clone())
            }
            _ => return None,
        };
        // (of the same extension, which says the format)
        let name = to.file_name()?.to_string_lossy();
        let tmp = to.with_file_name(format!(".saving-{}-{}-{name}", std::process::id(), d.generation));
        Some(Writing {
            to: to.into(),
            generation: d.generation,
            carried: d.carried.clone(),
            tmp,
            from,
            done: None,
        })
    }

    /// The recording written, whole, beside its place.
    pub fn run(&mut self) {
        let write = || match &self.from {
            Origin::Memory(cap) => wireskein_io::write::write(&self.tmp, cap, &self.carried),
            Origin::File(p) => wireskein_io::write::write(&self.tmp, &wireskein_io::read(p)?, &self.carried),
        };
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(write))
            .unwrap_or_else(|_| Err("its writing stopped by a fault".into()));
        // (why it could not be: of the place asked for)
        let (tmp, to) = (self.tmp.display().to_string(), self.to.display().to_string());
        self.done = Some(r.map_err(|e| e.replace(&tmp, &to)));
    }

    /// The file put in its place (written now when it was not).
    pub fn put(mut self) -> Result<(), String> {
        if self.done.is_none() {
            self.run();
        }
        self.done.take().unwrap_or(Ok(()))?;
        std::fs::rename(&self.tmp, &self.to).map_err(|e| e.to_string())
    }
}

impl Drop for Writing {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.tmp);
    }
}

fn one(path: PathBuf, part: usize) -> Ahead {
    // (a fault in reading one is said as that one's, and the others are read)
    let read = std::panic::catch_unwind(|| Document::open_path(&path, part))
        .unwrap_or_else(|_| Err("its reading stopped by a fault".into()));
    Ahead { path, part, read }
}

fn read(what: &Opened, part: usize) -> Vec<Ahead> {
    match what {
        Opened::Path(p) if is_run(Path::new(p)) => vec![],
        Opened::Path(p) => vec![one(p.into(), part)],
        Opened::Set(all) => (all.iter().enumerate())
            .map(|(i, p)| one(p.into(), if i == 0 { part } else { 0 }))
            .collect(),
        Opened::Made { .. } => vec![],
    }
}

/// The files to open, those of one shot that are a channel each (an oscilloscope's CSVs) made one: a bus on two of
/// them cannot be read apart.
pub fn joined(files: Vec<String>) -> Vec<Opened> {
    let is_csv = |f: &String| {
        let f = f.to_lowercase();
        [".csv", ".isf", ".trc", ".bin"].iter().any(|x| f.ends_with(x))
    };
    if files.iter().filter(|f| is_csv(f)).count() < 2 {
        return captured_together(files);
    }
    // (one that cannot be read is said so as it is opened)
    let bytes: Vec<Vec<u8>> = (files.iter())
        .map(|f| {
            if is_csv(f) {
                std::fs::read(f).unwrap_or_default()
            } else {
                vec![]
            }
        })
        .collect();
    let all: Vec<(&str, &[u8])> = files
        .iter()
        .zip(&bytes)
        .map(|(f, b)| (f.as_str(), b.as_slice()))
        .collect();
    let (mut out, mut rest) = (vec![], vec![]);
    for (of, made) in wireskein_io::joined::together(&all) {
        match made {
            Some((name, text)) => out.push(Opened::Made { name, text }),
            None => rest.extend(of.into_iter().map(|i| files[i].clone())),
        }
    }
    out.extend(captured_together(rest));
    out
}

/// The same, those captured at the same time (each holds its alignment to the first of them) made one.
fn captured_together(files: Vec<String>) -> Vec<Opened> {
    if files.len() < 2 {
        return files.into_iter().map(Opened::Path).collect();
    }
    let laid: Vec<_> = (files.iter())
        .map(|f| wireskein_io::alignment::laid(std::path::Path::new(f)))
        .collect();
    let sets = wireskein_io::alignment::sets(&laid).into_iter();
    sets.map(|of| match of[..] {
        [one] => Opened::Path(files[one].clone()),
        _ => Opened::Set(of.iter().map(|&i| files[i].clone()).collect()),
    })
    .collect()
}
