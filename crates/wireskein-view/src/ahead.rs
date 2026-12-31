//! Files read ahead of being opened: a long one read on a thread of its own, so that the window is drawn meanwhile,
//! and handed to the session (`Session::read_ahead`), whose `OpenPath` then takes it as if it had read it just then.
//! A frontend with a disk only (feature `native`).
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

fn read(what: &Opened, part: usize) -> Vec<Ahead> {
    let one = |p: &String, part: usize| {
        let path = PathBuf::from(p);
        // (a fault in reading one is said as that one's, and the others are read)
        let read = std::panic::catch_unwind(|| Document::open_path(&path, part))
            .unwrap_or_else(|_| Err("its reading stopped by a fault".into()));
        Ahead { path, part, read }
    };
    match what {
        Opened::Path(p) if is_run(Path::new(p)) => vec![],
        Opened::Path(p) => vec![one(p, part)],
        Opened::Set(all) => (all.iter().enumerate())
            .map(|(i, p)| one(p, if i == 0 { part } else { 0 }))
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
