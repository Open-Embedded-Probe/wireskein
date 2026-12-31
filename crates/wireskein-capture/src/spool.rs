//! A capture put together as it comes (oep-client-python's `acquire._Spool`, `_from_blocks`, `from_interleaved`; every
//! device's since §45): the bytes of a stream in order of their positions, cut into parts where a position was skipped
//! (the device dropped data: a loss), each part's lines as bits (on disk for a stream, in memory otherwise) or a reduced
//! line's values; a block layout's segment whose samples are not a multiple of every D starts a new part without a
//! loss (the next segment's grid restarts, OEP capture §1.3).

use crate::clock::Instant;
use crate::error::{Error, Result};
use crate::flow::Flow;
use crate::packed::{self, BitBuf};
use crate::parts::{self as pt, Chan, Data, Loss, Part};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// A segment's record as the device says it: where it begins in the stream, its samples, when it started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SegmentInfo {
    pub position: u64,
    pub samples: u64,
    pub start_ns: u64,
    pub start_uncertainty_ns: u64,
}

/// A reduced line over a segment: its reduction and D, the values packed as sent, how many, and change_latch's
/// level before the first.
#[derive(Debug, Clone, PartialEq)]
pub struct ReducedColumn {
    pub kind: u8,
    pub d: usize,
    pub data: Vec<u8>,
    pub n: usize,
    pub start_level: u8,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Column {
    Raw(Vec<u8>),
    Reduced(ReducedColumn),
}

/// Samples laid out in blocks a device defines (OEP capture format 1: raw lines and lines reduced over intervals):
/// the device's own reading of a segment, in the order of its lines.
pub trait BlockLayout: std::fmt::Debug + Send + Sync {
    /// samples a block (segments of whole blocks are read in one go)
    fn block(&self) -> usize;
    /// a raw sample's bits (a segment's start reckoned from its position when no record says it)
    fn width(&self) -> usize;
    /// each reduced line's D (a part ends where a segment leaves any grid unfinished)
    fn intervals(&self) -> Vec<usize>;
    /// a segment's bytes as each line's column, in line order
    fn columns(&self, data: &[u8], samples: usize) -> Result<Vec<Column>>;
}

/// How the bytes hold the samples.
#[derive(Debug, Clone)]
pub enum Format {
    /// samples of `width` bits, line k at bit positions[k] (OEP's capture format 0; `packed`)
    Packed { width: usize, positions: Vec<usize> },
    /// blocks of the device's own (OEP's capture format 1)
    Blocks(Arc<dyn BlockLayout>),
}

/// Python's round of n / d (d > 0): to the nearest integer, ties to even.
pub fn round_div(n: i128, d: i128) -> i128 {
    let (q, r) = (n.div_euclid(d), n.rem_euclid(d));
    match (2 * r).cmp(&d) {
        std::cmp::Ordering::Less => q,
        std::cmp::Ordering::Greater => q + 1,
        std::cmp::Ordering::Equal => q + (q & 1),
    }
}

/// A spool's file: each write timed (how long the disk held the spool back, `Flow::write_max_us`).
struct Timed {
    f: Arc<std::fs::File>,
    flow: Option<Arc<Flow>>,
    /// the writes handed to a thread of their own (`Shape::writer`)
    writer: Option<Arc<Writer>>,
}

/// The thread a spool's files are written on (`Shape::writer`): the spool hands each buffer over and goes on putting
/// together; the bytes it holds count in the stream's backlog (`Flow::writing`).
struct Writer {
    tx: std::sync::Mutex<std::sync::mpsc::Sender<(Arc<std::fs::File>, Vec<u8>)>>,
    failed: Arc<std::sync::Mutex<Option<String>>>,
}

impl Writer {
    fn start(flow: Arc<Flow>) -> Writer {
        use std::sync::atomic::Ordering;
        let (tx, rx) = std::sync::mpsc::channel::<(Arc<std::fs::File>, Vec<u8>)>();
        let failed = Arc::new(std::sync::Mutex::new(None));
        let f2 = failed.clone();
        std::thread::Builder::new()
            .name("capture-spool-write".into())
            .spawn(move || {
                for (f, d) in rx {
                    let t = Instant::now();
                    if let Err(e) = (&*f).write_all(&d) {
                        f2.lock().expect("failed").get_or_insert(e.to_string());
                    }
                    flow.pace_disk(d.len());
                    Flow::longest(&flow.write_max_us, t);
                    flow.writing.fetch_sub(d.len() as u64, Ordering::Relaxed);
                }
            })
            .expect("a thread");
        Writer {
            tx: std::sync::Mutex::new(tx),
            failed,
        }
    }

    fn failed(&self) -> std::io::Result<()> {
        match self.failed.lock().expect("failed").as_ref() {
            Some(e) => Err(std::io::Error::other(e.clone())),
            None => Ok(()),
        }
    }
}

impl Write for Timed {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if let (Some(w), Some(fl)) = (&self.writer, &self.flow) {
            w.failed()?;
            fl.writing
                .fetch_add(buf.len() as u64, std::sync::atomic::Ordering::Relaxed);
            fl.note_backlog();
            let sent = w.tx.lock().expect("tx").send((self.f.clone(), buf.to_vec()));
            if sent.is_err() {
                return Err(std::io::Error::other("the spool's writer stopped"));
            }
            return Ok(buf.len());
        }
        let t = Instant::now();
        let r = (&*self.f).write(buf);
        if let Some(fl) = &self.flow {
            if let Ok(n) = &r {
                fl.pace_disk(*n);
            }
            Flow::longest(&fl.write_max_us, t);
        }
        r
    }
    /// Everything handed over written (a writer's queue drained).
    fn flush(&mut self) -> std::io::Result<()> {
        if let (Some(w), Some(fl)) = (&self.writer, &self.flow) {
            while fl.writing.load(std::sync::atomic::Ordering::Relaxed) > 0 {
                w.failed()?;
                crate::clock::sleep(std::time::Duration::from_millis(1));
            }
            w.failed()?;
        }
        Ok(())
    }
}

enum Sink {
    Mem(BitBuf),
    File(BitBuf, std::io::BufWriter<Timed>, PathBuf),
}

impl Sink {
    fn append(&mut self, src: &[u8], n: usize) -> Result<()> {
        match self {
            Sink::Mem(b) => b.append(src, n),
            Sink::File(b, f, _) if b.nbits == 0 && n.is_multiple_of(8) => f.write_all(&src[..n / 8])?,
            Sink::File(b, f, _) => {
                b.append(src, n);
                if b.bytes.len() >= 1 << 16 {
                    f.write_all(&b.take_whole())?;
                }
            }
        }
        Ok(())
    }
    fn nbits(&self) -> usize {
        match self {
            Sink::Mem(b) | Sink::File(b, _, _) => b.nbits,
        }
    }
    /// Its file's path (None: in memory).
    fn path(&self) -> Option<PathBuf> {
        match self {
            Sink::Mem(_) => None,
            Sink::File(_, _, p) => Some(p.clone()),
        }
    }

    /// Its data: a file's written out (the last partial byte too).
    fn close(self) -> Result<Data> {
        match self {
            Sink::Mem(b) => Ok(Data::Mem(b.bytes)),
            Sink::File(b, mut f, p) => {
                f.write_all(&b.bytes)?;
                f.flush()?;
                Ok(Data::File(p))
            }
        }
    }
}

/// A reduced channel of a part: its start level, its intervals, (carriage, D).
type Red = (Option<u8>, u64, Option<(u8, usize)>);

struct Cur {
    tick0: i64,
    meta: Map<String, Value>,
    samples: u64,
    sinks: Vec<Sink>,
    /// a stream written as it came (`Spool::raw_first`): its samples' bytes, made into the lines' bits at the end,
    /// the file of its last piece (`Shape::raw_piece`)
    raw: Option<Sink>,
    /// the files of its pieces in order, the one being written last
    raw_files: Vec<PathBuf>,
    /// the bytes written to `raw` (a partial sample at its end is not a sample)
    raw_bytes: u64,
    /// per channel: (start level, intervals, (carriage, D)) of a reduced one
    red: Vec<Red>,
}

/// The parts of a capture put together from its bytes in order of position.
pub struct Spool {
    names: Vec<String>,
    ids: Vec<u16>,
    rate: (u64, u64),
    format: Format,
    stop_on_loss: bool,
    dir: Option<PathBuf>,
    pub parts: Vec<Part>,
    lost: Vec<Loss>,
    pending: Vec<u8>,
    at: Option<u64>,
    segs: BTreeMap<u64, SegmentInfo>,
    first_ns: Option<u64>,
    cur: Option<Cur>,
    stopped: bool,
    follows: bool,
    last_samples: u64,
    last_end: Option<u64>,
    /// bytes put together
    pub bytes: u64,
    /// the stream's counts (a spool on a worker's thread)
    pub flow: Option<Arc<Flow>>,
    writer: Option<Arc<Writer>>,
    /// what was put together since the last poll, for a watcher (`watch`)
    live: Option<crate::live::LiveAcc>,
    /// a software trigger (`gate_with`): the stream's bits go to it, and only its windows become parts
    gate: Option<crate::soft::Gate>,
    /// the window being written (a software trigger's)
    win: Option<Cur>,
    /// the stream's last stretch put together (tick0, samples), when a gate keeps the parts
    tl_last: Option<(i64, u64)>,
    /// a ring's gate (`Condition::End`: its one window comes at the stream's end): a watcher is told the stream as it
    /// comes, as without a gate, not the window
    live_stream: bool,
    /// parts written as they came, to make into their lines' bits at the end: (the raw files of its pieces, samples,
    /// each line's files, one for each piece)
    to_split: Vec<(Vec<PathBuf>, u64, Vec<Vec<PathBuf>>)>,
    /// the stretches [from, to) of the stream the reader dropped on the host (its spool behind, `Flow::spool_full`),
    /// joined where they follow on: a skipped position in one of them is the host's loss, not the probe's
    host_dropped: Vec<(u64, u64)>,
    /// why a position is skipped that is not in them
    gap: String,
}

/// The pending run a spool's worker puts together as soon as it has this much, without waiting for the reader's
/// poll (`Job::Work`): at 400 MB/s a poll's 200 ms were 80 MB in one piece of work (§84).
const WORK_PIECE: usize = 8 << 20;

/// Samples a raw part is made into its lines' bits by at a time (a multiple of 8: each line's bytes follow on).
const SPLIT_SAMPLES: usize = 4 << 20;

/// A raw part's piece to make into its lines' bits: its file, each line's file for it, its samples.
struct RawPiece {
    raw: PathBuf,
    outs: Vec<PathBuf>,
    samples: usize,
}

/// The pieces begun at most at once while a stream is split (`split_pieces`): the room it takes past the stream.
const SPLIT_WINDOW: usize = 1;

/// `pieces` made into their lines' bits on `threads` threads: each piece cut into stretches of SPLIT_SAMPLES / threads
/// (the memory the threads take together that of one thread's SPLIT_SAMPLES) taken in order, each line's bits of a
/// stretch written in one go at their place in the line's file for the piece; no stretch of a piece begun while the
/// piece SPLIT_WINDOW before it is unfinished, each piece's raw file removed once all its stretches are made. Every
/// stretch is on its own: the pieces' lines' files are the ones one thread makes in turn (§86).
fn split_pieces(pieces: &[RawPiece], width: usize, pos: &[usize], threads: usize) -> Result<()> {
    use std::sync::{Condvar, Mutex};
    let threads = threads.max(1);
    let stretch = (SPLIT_SAMPLES / threads / 8 * 8).max(8);
    let jobs: Vec<(usize, usize)> = pieces
        .iter()
        .enumerate()
        .flat_map(|(i, p)| (0..p.samples).step_by(stretch).map(move |off| (i, off)))
        .collect();
    struct State {
        next: usize,
        /// each piece's stretches not yet made
        left: Vec<usize>,
        /// the first piece not yet made
        low: usize,
        failed: Option<Error>,
    }
    let st = Mutex::new(State {
        next: 0,
        left: pieces.iter().map(|p| p.samples.div_ceil(stretch)).collect(),
        low: 0,
        failed: None,
    });
    let cv = Condvar::new();
    let work = || {
        let mut buf = vec![];
        loop {
            let (i, off) = {
                let mut s = st.lock().expect("split");
                loop {
                    if s.failed.is_some() || s.next >= jobs.len() {
                        return;
                    }
                    let j = jobs[s.next];
                    if j.0 < s.low + SPLIT_WINDOW {
                        s.next += 1;
                        break j;
                    }
                    s = cv.wait(s).expect("split");
                }
            };
            let p = &pieces[i];
            let got = split_stretch(p, off, (p.samples - off).min(stretch), width, pos, &mut buf);
            let mut s = st.lock().expect("split");
            if let Err(e) = got {
                s.failed.get_or_insert(e);
                cv.notify_all();
                return;
            }
            s.left[i] -= 1;
            if s.left[i] == 0 {
                while s.low < pieces.len() && s.left[s.low] == 0 {
                    s.low += 1;
                }
                drop(s);
                // every stretch's file closed: removed (Windows does not remove an open file)
                let _ = std::fs::remove_file(&p.raw);
                cv.notify_all();
            }
        }
    };
    let n = threads.clamp(1, jobs.len().max(1));
    if n == 1 {
        work();
    } else {
        std::thread::scope(|sc| {
            for _ in 0..n {
                sc.spawn(work);
            }
        });
    }
    match st.into_inner().expect("split").failed {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

/// `k` samples of a raw piece from sample `off` (a multiple of 8) made into each line's bits at their place in the
/// line's file for the piece.
fn split_stretch(p: &RawPiece, off: usize, k: usize, width: usize, pos: &[usize], buf: &mut Vec<u8>) -> Result<()> {
    use std::io::{Read, Seek, SeekFrom};
    let io = |q: &Path, e: std::io::Error| Error::Io(format!("{}: {e}", q.display()));
    let b = width / 8;
    buf.resize(k * b, 0);
    {
        let mut src = std::fs::File::open(&p.raw).map_err(|e| io(&p.raw, e))?;
        src.seek(SeekFrom::Start((off * b) as u64)).map_err(|e| io(&p.raw, e))?;
        src.read_exact(&mut buf[..k * b]).map_err(|e| io(&p.raw, e))?;
    }
    for (q, col) in p.outs.iter().zip(packed::columns(&buf[..k * b], width, pos, k)) {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(q)
            .map_err(|e| io(q, e))?;
        f.seek(SeekFrom::Start((off / 8) as u64)).map_err(|e| io(q, e))?;
        f.write_all(&col).map_err(|e| io(q, e))?;
    }
    Ok(())
}

impl Spool {
    /// `dir`: where the channels' bits go while it runs (None: memory).
    pub fn new(
        names: Vec<String>,
        ids: Vec<u16>,
        rate: (u64, u64),
        format: Format,
        stop_on_loss: bool,
        dir: Option<&Path>,
    ) -> Spool {
        Spool {
            names,
            ids,
            rate,
            format,
            stop_on_loss,
            dir: dir.map(Path::to_path_buf),
            parts: vec![],
            lost: vec![],
            pending: vec![],
            at: None,
            segs: BTreeMap::new(),
            first_ns: None,
            cur: None,
            stopped: false,
            follows: false,
            last_samples: 0,
            last_end: None,
            bytes: 0,
            flow: None,
            writer: None,
            live: None,
            gate: None,
            win: None,
            tl_last: None,
            live_stream: false,
            to_split: vec![],
            host_dropped: vec![],
            gap: crate::tally::PROBE_DROPPED.into(),
        }
    }

    /// Its gaps are `device`'s ("the PPK2"), one that sends as it takes and keeps nothing for a computer that is late,
    /// not a probe's that had no room to send.
    pub fn of_device(mut self, device: &str) -> Spool {
        self.gap = crate::tally::lost_on_the_way(device);
        self
    }

    /// Whether a part opened now is written as it comes and made into its lines' bits at the end (oep-client-python's
    /// acquire._Spool since d58d117; `Shape::split_after`, the default, `WIRESKEIN_CAPTURE_FLOW=split=stream` the
    /// other way): a stream on disk of whole-byte samples, with no watcher and no software trigger (both take each
    /// line's bits as the stream comes). Its work while the stream runs is a write only; the split after it ends
    /// costs time (`flow.split_ms`, 6-10 s for 6 s of 16 lines at 133-160 MS/s; 1.6 s a GB since §84) and, while a
    /// part is split, room for one piece more than the stream (`raw_write`, §85: it was the stream twice). The default since a WeAct LA V2 (16 lines, 6 s, load 4-8) kept as
    /// much or more with it in every case: on tmpfs 160 MS/s 100 % against 92-99.9 %, 200 MS/s 93 % against
    /// 62-83 %; on disk 133 MS/s 98.3 % against 86.6 %. The demo device on a host loaded 9-27 had not shown it
    /// (its samples made on the same host, its disk's writeback the bound either way).
    fn raw_first(&self) -> bool {
        self.flow.as_ref().is_some_and(|f| f.shape.split_after)
            && self.dir.is_some()
            && self.gate.is_none()
            && self.live.is_none()
            && matches!(self.format, Format::Packed { width, .. } if width == 8 || width == 16 || width == 32)
    }

    /// A software trigger over the stream (`soft`): from now on only the windows around its triggers are kept, each
    /// a part; `stop` is the capture's own, set once its count is reached. Before the first bytes; once.
    pub fn gate_with(
        &mut self,
        run: Arc<crate::soft::SoftRun>,
        stop: Arc<std::sync::atomic::AtomicBool>,
    ) -> Result<()> {
        let rate = self.rate.0 as f64 / self.rate.1.max(1) as f64;
        self.live_stream = run.trigger.condition == crate::soft::Condition::End;
        self.gate = Some(crate::soft::Gate::new(run, &self.names, rate, stop)?);
        Ok(())
    }

    /// `n` samples from tick `t` (each line's bits) to the gate, and what it asks done.
    fn gated(&mut self, t: i64, n: u64, cols: Vec<Vec<u8>>) -> Result<()> {
        // a ring: the stream itself to a watcher (one part from the stream's tick 0, a loss a stretch not told)
        if self.live_stream
            && let Some(l) = self.live.as_mut()
        {
            let bits: Vec<Option<&[u8]>> = cols.iter().map(|c| Some(&c[..])).collect();
            l.put(0, 0, t.max(0) as u64, n, &bits);
        }
        let mut out = vec![];
        if let Some(g) = self.gate.as_mut() {
            g.put(t, n, cols, &mut out);
        }
        self.apply(out)
    }

    /// The gate's work: a window opened (a part of its own), bits written to it (and told to a watcher), closed.
    fn apply(&mut self, out: Vec<crate::soft::Out>) -> Result<()> {
        use crate::soft::Out;
        for o in out {
            match o {
                Out::Open { tick0, trigger } => {
                    let sinks = self.sinks(self.parts.len())?;
                    let mut meta = Map::new();
                    meta.insert("trigger_tick".into(), json!(trigger - tick0));
                    self.win = Some(Cur {
                        tick0,
                        meta,
                        samples: 0,
                        sinks,
                        raw: None,
                        raw_files: vec![],
                        raw_bytes: 0,
                        red: vec![(None, 0, None); self.names.len()],
                    });
                }
                Out::Write { n, cols } => {
                    let Some(w) = self.win.as_mut() else { continue };
                    if let Some(l) = self.live.as_mut().filter(|_| !self.live_stream) {
                        let bits: Vec<Option<&[u8]>> = cols.iter().map(|c| Some(&c[..])).collect();
                        l.put(self.parts.len(), w.tick0, w.samples, n, &bits);
                    }
                    for (s, col) in w.sinks.iter_mut().zip(&cols) {
                        s.append(col, n as usize)?;
                    }
                    w.samples += n;
                }
                Out::Close { short } => {
                    let Some(mut w) = self.win.take() else { continue };
                    if short {
                        w.meta.insert("cut_short".into(), json!(true));
                    }
                    if let Some(p) = self.part_of(w)? {
                        self.parts.push(p);
                    }
                }
            }
        }
        Ok(())
    }

    /// Each line's changes in what it puts together counted for a watcher: handed to `queue` as a `Live` of take
    /// `run` at each poll (`live_flush`).
    pub fn watch(&mut self, run: u64, queue: Arc<crate::live::LiveQueue>) {
        self.live = Some(crate::live::LiveAcc::new(self.names.clone(), run, queue));
    }

    /// What was put together since the last time, to the watcher (`last`: the take's end).
    pub fn live_flush(&mut self, last: bool) {
        if let Some(l) = self.live.as_mut() {
            l.flush(last);
        }
    }

    /// Whether anything was lost so far.
    pub fn lost_any(&self) -> bool {
        !self.lost.is_empty()
    }

    /// A segment's record as the frames say it (the latest kept: samples grow while it is taken).
    pub fn segment(&mut self, info: SegmentInfo) {
        self.segs.insert(info.position, info);
    }

    /// `n` bytes from stream position `p0` the reader dropped on the host (its spool behind, `Flow::spool_full`): the
    /// position the next run skips to says the loss, this its cause.
    pub fn host_dropped(&mut self, p0: u64, n: u64) {
        match self.host_dropped.last_mut() {
            Some(last) if last.1 == p0 => last.1 = p0 + n,
            _ => self.host_dropped.push((p0, p0 + n)),
        }
    }

    /// The bytes of [from, to) the host dropped, its dropped stretches before `to` forgotten.
    fn host_dropped_in(&mut self, from: u64, to: u64) -> u64 {
        let n = self
            .host_dropped
            .iter()
            .map(|&(a, b)| b.min(to).saturating_sub(a.max(from)))
            .sum();
        self.host_dropped.retain(|&(_, b)| b > to);
        n
    }

    /// Why a stretch of `skipped` bytes went missing, `host` of them dropped on the host.
    fn skip_reason(&self, skipped: u64, host: u64) -> String {
        if host == 0 {
            self.gap.clone()
        } else if host >= skipped {
            format!(
                "the host dropped {host} bytes: its spool stayed behind the stream (the disk wrote slower than the \
                 stream came) and the reader went on without it"
            )
        } else if self.gap != crate::tally::PROBE_DROPPED {
            format!(
                "the host dropped {host} of {skipped} bytes (its spool behind the stream: the disk wrote slower than \
                 it came); of the rest, {}",
                self.gap
            )
        } else {
            format!(
                "the host dropped {host} of {skipped} bytes (its spool behind the stream: the disk wrote slower than \
                 it came), the probe the rest (no room to send)"
            )
        }
    }

    /// Bytes from stream position `p0` (a stretch with no gap inside).
    pub fn run(&mut self, p0: u64, data: &[u8]) -> Result<()> {
        if self.stopped || data.is_empty() {
            return Ok(());
        }
        self.bytes += data.len() as u64;
        match self.at {
            None if self.parts.is_empty() && self.cur.is_none() => {
                if p0 != 0 {
                    if self.stop_on_loss {
                        let why = if self.gap == crate::tally::PROBE_DROPPED {
                            format!("the probe dropped the stream's first {p0} bytes before any arrived")
                        } else {
                            crate::tally::first_gone(&self.gap, p0)
                        };
                        return Err(Error::Runtime(format!(
                            "{why}: nothing to keep (a lower --rate or fewer channels, or --on-loss continue)"
                        )));
                    }
                    let host = self.host_dropped_in(0, p0);
                    let why = if host > 0 {
                        self.skip_reason(p0, host)
                    } else {
                        crate::tally::first_gone(&self.gap, p0)
                    };
                    self.lost.push(Loss::new(-1, why, false));
                }
                self.at = Some(p0);
            }
            Some(at) if p0 != at + self.pending.len() as u64 => {
                // a skipped position: the probe dropped a segment (or the host did, `host_dropped`)
                let from = at + self.pending.len() as u64;
                let host = self.host_dropped_in(from, p0);
                self.work(true, None)?;
                self.close(false)?;
                let mut out = vec![];
                if let Some(g) = self.gate.as_mut() {
                    g.cut(&mut out);
                }
                self.apply(out)?;
                let mut l = Loss::new(
                    self.parts.len() as i64 - 1,
                    self.skip_reason(p0.saturating_sub(from), host),
                    self.stop_on_loss,
                );
                if self.gate.is_none() {
                    l.next = Some(p0);
                }
                self.lost.push(l);
                if self.stop_on_loss {
                    self.stopped = true;
                    return Ok(());
                }
                self.at = Some(p0);
                self.pending.clear();
            }
            None => self.at = Some(p0),
            Some(_) => {}
        }
        if self.cur.as_ref().map_or_else(|| self.raw_first(), |c| c.raw.is_some()) {
            return self.raw_run(data);
        }
        self.pending.extend_from_slice(data);
        Ok(())
    }

    /// Bytes that follow on, of a part written as it comes (`raw_first`): its whole samples to its file at once
    /// (through the file's buffer), no pending run to put together later - a piece of work the size of a push, not
    /// of a poll's worth of the stream (§84). A sample cut in two by the pushes waits in the pending run for the
    /// rest of it, as a stream split as it comes keeps it (where a part ends, and so the next one's tick, alike).
    fn raw_run(&mut self, data: &[u8]) -> Result<()> {
        let Format::Packed { width, .. } = self.format else {
            unreachable!("a raw part is of whole-byte samples")
        };
        let b = width / 8;
        let head = self.pending.len();
        let whole = (head + data.len()) / b * b;
        if whole == 0 {
            self.pending.extend_from_slice(data);
            return Ok(());
        }
        let at = self.at.expect("at");
        self.open(at, None)?;
        let k = whole - head;
        let mut pending = std::mem::take(&mut self.pending);
        self.raw_write(&pending)?;
        self.raw_write(&data[..k])?;
        pending.clear();
        pending.extend_from_slice(&data[k..]);
        self.pending = pending;
        let cur = self.cur.as_mut().expect("open");
        cur.samples = cur.raw_bytes / b as u64;
        let at = at + whole as u64;
        self.at = Some(at);
        while let Some((&q, _)) = self.segs.first_key_value() {
            if q >= at {
                break;
            }
            self.segs.remove(&q);
        }
        Ok(())
    }

    /// Bytes of whole samples to the open raw part's files: a piece's file holds `Shape::raw_piece` bytes (a whole
    /// number of bytes of each line's bits), then the next one is opened. After the stream ends each piece is made
    /// into the lines' bits and removed in turn (`split_raw`), so the split needs room for the stream and one piece,
    /// not for the stream twice (§85).
    fn raw_write(&mut self, mut data: &[u8]) -> Result<()> {
        let piece = self.raw_piece() as u64;
        while !data.is_empty() {
            let cur = self.cur.as_mut().expect("open");
            let mut room = piece - cur.raw_bytes % piece;
            if room == piece && cur.raw_bytes > 0 && cur.raw_bytes / piece >= cur.raw_files.len() as u64 {
                // the last piece is full: its file closed (its buffer written, not waited on), the next opened
                if let Some(Sink::File(_, f, _)) = cur.raw.take() {
                    f.into_inner().map_err(|e| Error::Io(e.to_string()))?;
                }
                let p = self.raw_path(self.cur.as_ref().expect("open").raw_files.len());
                let sink = self.file_sink(p.clone())?;
                let cur = self.cur.as_mut().expect("open");
                cur.raw = Some(sink);
                cur.raw_files.push(p);
                room = piece;
            }
            let cur = self.cur.as_mut().expect("open");
            let k = (data.len() as u64).min(room) as usize;
            if let Some(Sink::File(_, f, _)) = cur.raw.as_mut() {
                f.write_all(&data[..k])?;
            }
            cur.raw_bytes += k as u64;
            data = &data[k..];
        }
        Ok(())
    }

    /// The bytes a raw part's piece holds (`Shape::raw_piece`): a whole number of 8 samples.
    fn raw_piece(&self) -> usize {
        let whole = match self.format {
            Format::Packed { width, .. } => width.max(8),
            Format::Blocks(_) => 8,
        };
        let piece = self
            .flow
            .as_ref()
            .map(|f| f.shape.raw_piece)
            .unwrap_or(crate::flow::RAW_PIECE);
        (piece / whole * whole).max(whole)
    }

    /// The file of piece `i` of the raw part being written.
    fn raw_path(&self, i: usize) -> PathBuf {
        self.dir
            .as_ref()
            .expect("dir")
            .join(format!("p{}.{i}.raw", self.parts.len()))
    }

    /// A part written as it comes cut at an error stop's write position: nothing at or past it is data.
    fn raw_cut(&mut self, write_pos: u64) {
        let Format::Packed { width, .. } = self.format else {
            return;
        };
        let b = (width / 8) as u64;
        let at = self.at.unwrap_or(0);
        if let Some(cur) = self.cur.as_mut().filter(|c| c.raw.is_some()) {
            let start = at - cur.raw_bytes;
            let keep = write_pos.saturating_sub(start).min(cur.raw_bytes);
            cur.samples = keep / b;
        }
    }

    /// Put together what can be: `fin` everything (the end), `write_pos` the end of the data after an error stop.
    pub fn work(&mut self, fin: bool, write_pos: Option<u64>) -> Result<()> {
        if self.at.is_none() || self.pending.is_empty() {
            return Ok(());
        }
        match &self.format {
            Format::Packed { width, .. } if width.is_multiple_of(8) => self.samples(fin, write_pos),
            _ => self.segments(fin, write_pos),
        }
    }

    /// Format 0, whole bytes a sample: the bytes as they come, a whole number of bytes of bits at a time.
    fn samples(&mut self, fin: bool, write_pos: Option<u64>) -> Result<()> {
        let Format::Packed { width, positions } = self.format.clone() else {
            unreachable!()
        };
        let b = width / 8;
        let at = self.at.expect("at");
        let mut n = self.pending.len() / b;
        if let Some(w) = write_pos {
            n = n.min((w.saturating_sub(at) / b as u64) as usize);
        }
        if !fin {
            n = n / 8 * 8;
        }
        if n == 0 {
            if fin {
                self.pending.clear();
            }
            return Ok(());
        }
        self.open(at, None)?;
        let gated = self.gate.is_some();
        let cur = self.cur.as_mut().expect("open");
        if cur.raw.is_some() {
            // written as it came: the lines' bits made at the end (`raw_run` writes a raw part's bytes as they come,
            // so its pending run is empty: this only if one was left)
            let mut pending = std::mem::take(&mut self.pending);
            self.raw_write(&pending[..n * b])?;
            pending.drain(..n * b);
            self.pending = pending;
            self.cur.as_mut().expect("open").samples += n as u64;
            let at = at + (n * b) as u64;
            self.at = Some(at);
            let first = self.segs.range(..at).map(|(&k, _)| k).collect::<Vec<_>>();
            for q in first {
                self.segs.remove(&q);
            }
            if fin {
                self.pending.clear();
            }
            return Ok(());
        }
        let pos: Vec<usize> = (0..self.names.len())
            .map(|k| positions.get(k).copied().unwrap_or(k))
            .collect();
        let cols = packed::columns(&self.pending[..n * b], width, &pos, n);
        if gated {
            let t = cur.tick0 + cur.samples as i64;
            cur.samples += n as u64;
            self.pending.drain(..n * b);
            self.gated(t, n as u64, cols)?;
        } else {
            if let Some(l) = self.live.as_mut() {
                let bits: Vec<Option<&[u8]>> = cols.iter().map(|c| Some(&c[..])).collect();
                l.put(self.parts.len(), cur.tick0, cur.samples, n as u64, &bits);
            }
            for (s, col) in cur.sinks.iter_mut().zip(cols) {
                s.append(&col, n)?;
            }
            cur.samples += n as u64;
            self.pending.drain(..n * b);
        }
        let at = at + (n * b) as u64;
        self.at = Some(at);
        let first = self.segs.range(..at).map(|(&k, _)| k).collect::<Vec<_>>();
        for q in first {
            self.segs.remove(&q);
        }
        if fin {
            self.pending.clear();
        }
        Ok(())
    }

    /// Format 1 (and format 0 of samples across bytes): segment by segment, as their records say where each begins;
    /// segments of whole blocks read in one go.
    fn segments(&mut self, fin: bool, write_pos: Option<u64>) -> Result<()> {
        let at = self.at.expect("at");
        let end = at + self.pending.len() as u64;
        let starts: Vec<u64> = self.segs.range(at..end).map(|(&k, _)| k).collect();
        let mut ready = vec![];
        for (k, &p) in starts.iter().enumerate() {
            let nxt = starts.get(k + 1).copied().or(if fin { Some(end) } else { None });
            let Some(nxt) = nxt else { break };
            if write_pos.is_some_and(|w| p >= w) {
                break;
            }
            ready.push((p, nxt));
        }
        let (block, ds) = match &self.format {
            Format::Blocks(b) => (
                b.block() as u64,
                b.intervals().into_iter().map(|d| d as u64).collect::<Vec<_>>(),
            ),
            Format::Packed { .. } => (0, vec![]),
        };
        let mut k = 0;
        while k < ready.len() {
            let mut j = k;
            while block > 0 && j + 1 < ready.len() && self.segs[&ready[j].0].samples.is_multiple_of(block) {
                j += 1;
            }
            let (p, nxt) = (ready[k].0, ready[j].1);
            let x = self.segs[&p];
            let mut samples: u64 = ready[k..=j]
                .iter()
                .map(|(q, _)| self.segs.remove(q).map(|s| s.samples).unwrap_or(0))
                .sum();
            if let Some(c) = &self.cur
                && ds.iter().any(|d| c.samples % d != 0)
            {
                self.close(true)?; // a grid restart (format 1) is not a loss: the next part follows on
            }
            self.open(p, Some(x))?;
            let data =
                self.pending[(p - self.at.expect("at")) as usize..(nxt - self.at.expect("at")) as usize].to_vec();
            let cols: Vec<Column> = match &self.format {
                Format::Blocks(b) => b.columns(&data, samples as usize)?,
                Format::Packed { width, positions } => {
                    samples = samples.min(data.len() as u64 * 8 / *width as u64);
                    (0..self.names.len())
                        .map(|k| {
                            Column::Raw(packed::column(
                                &data,
                                *width,
                                positions.get(k).copied().unwrap_or(k),
                                samples as usize,
                            ))
                        })
                        .collect()
                }
            };
            if self.gate.is_some() {
                let raw = cols
                    .into_iter()
                    .map(|c| match c {
                        Column::Raw(b) => Ok(b),
                        Column::Reduced(_) => Err(Error::Value(
                            "a software trigger reads raw lines only (no line reduced over intervals)".into(),
                        )),
                    })
                    .collect::<Result<Vec<_>>>()?;
                let cur = self.cur.as_mut().expect("open");
                let t = cur.tick0 + cur.samples as i64;
                cur.samples += samples;
                let cut = (nxt - self.at.expect("at")) as usize;
                self.pending.drain(..cut);
                self.at = Some(nxt);
                k = j + 1;
                self.gated(t, samples, raw)?;
                continue;
            }
            let cur = self.cur.as_mut().expect("open");
            if let Some(l) = self.live.as_mut() {
                let bits: Vec<Option<&[u8]>> = cols
                    .iter()
                    .map(|c| match c {
                        Column::Raw(b) => Some(&b[..]),
                        Column::Reduced(_) => None,
                    })
                    .collect();
                l.put(self.parts.len(), cur.tick0, cur.samples, samples, &bits);
            }
            for (c, col) in cols.into_iter().enumerate() {
                match col {
                    Column::Raw(bits) => cur.sinks[c].append(&bits, samples as usize)?,
                    Column::Reduced(rc) => {
                        let nb = pt::value_bits(rc.kind);
                        cur.sinks[c].append(&rc.data, rc.n * nb)?;
                        let red = &mut cur.red[c];
                        if red.0.is_none() {
                            red.0 = Some(rc.start_level);
                        }
                        red.1 += rc.n as u64;
                        red.2 = Some((rc.kind, rc.d));
                    }
                }
            }
            cur.samples += samples;
            let cut = (nxt - self.at.expect("at")) as usize;
            self.pending.drain(..cut);
            self.at = Some(nxt);
            k = j + 1;
        }
        if fin {
            self.pending.clear();
        }
        Ok(())
    }

    fn open(&mut self, position: u64, seg: Option<SegmentInfo>) -> Result<()> {
        if self.cur.is_some() {
            return Ok(());
        }
        let seg = seg.or_else(|| self.segs.get(&position).copied());
        if self.first_ns.is_none()
            && let Some(s) = seg
        {
            self.first_ns = Some(s.start_ns);
        }
        let tick0 = if self.follows && self.prev_tick0().is_some() {
            self.prev_tick0().unwrap_or(0) + self.last_samples as i64
        } else if let (Some(s), Some(f)) = (seg, self.first_ns) {
            let dns = s.start_ns as i128 - f as i128;
            round_div(dns * self.rate.0 as i128, 1_000_000_000 * self.rate.1 as i128) as i64
        } else {
            let width = match &self.format {
                Format::Packed { width, .. } => *width as u64,
                Format::Blocks(b) => b.width().max(1) as u64,
            };
            let base = self.prev_tick0().map(|t| t + self.last_samples as i64).unwrap_or(0);
            base + ((position - self.last_end.unwrap_or(0)) * 8 / width) as i64
        };
        // a gate's stream keeps no files of its own: its windows do; a raw one its samples' bytes
        let (sinks, raw) = if self.gate.is_some() {
            (vec![], None)
        } else if self.raw_first() {
            (vec![], Some(self.file_sink(self.raw_path(0))?))
        } else {
            (self.sinks(self.parts.len())?, None)
        };
        let mut meta = Map::new();
        if let Some(s) = seg {
            meta.insert("start_ns".into(), json!(s.start_ns));
            meta.insert("start_uncertainty_ns".into(), json!(s.start_uncertainty_ns));
        }
        self.cur = Some(Cur {
            tick0,
            meta,
            samples: 0,
            sinks,
            raw_files: raw.iter().filter_map(Sink::path).collect(),
            raw,
            raw_bytes: 0,
            red: vec![(None, 0, None); self.names.len()],
        });
        self.follows = false;
        Ok(())
    }

    /// Where the part before began (a gate's: the stream's last stretch).
    fn prev_tick0(&self) -> Option<i64> {
        if self.gate.is_some() {
            return self.tl_last.map(|x| x.0);
        }
        self.parts.last().map(|p| p.tick0.unwrap_or(0))
    }

    /// The lines' sinks of part `k`: in memory, or each a file in the spool's directory.
    fn sinks(&mut self, k: usize) -> Result<Vec<Sink>> {
        let mut sinks = vec![];
        for j in 0..self.names.len() {
            sinks.push(match &self.dir {
                None => Sink::Mem(BitBuf::default()),
                Some(d) => {
                    let p = d.join(format!("p{k}-{j}.bits"));
                    self.file_sink(p)?
                }
            });
        }
        Ok(sinks)
    }

    /// A file of the spool's directory to write to, each write timed (and on the writer's thread with
    /// `Shape::writer`).
    fn file_sink(&mut self, p: PathBuf) -> Result<Sink> {
        let f = std::fs::File::create(&p).map_err(|e| Error::Io(format!("{}: {e}", p.display())))?;
        let cap = self
            .flow
            .as_ref()
            .map(|f| f.shape.file_buffer)
            .unwrap_or(crate::flow::FILE_BUFFER);
        let writer = match &self.flow {
            Some(fl) if fl.shape.writer => Some(
                self.writer
                    .get_or_insert_with(|| Arc::new(Writer::start(fl.clone())))
                    .clone(),
            ),
            _ => None,
        };
        let f = Timed {
            f: Arc::new(f),
            flow: self.flow.clone(),
            writer,
        };
        Ok(Sink::File(
            BitBuf::default(),
            std::io::BufWriter::with_capacity(cap, f),
            p,
        ))
    }

    /// The bytes of a raw part's sample (`raw_first`: whole bytes).
    fn raw_width(&self) -> usize {
        match self.format {
            Format::Packed { width, .. } => (width / 8).max(1),
            Format::Blocks(_) => 1,
        }
    }

    /// The parts written as they came made into their lines' bits, a file for each line of each raw piece
    /// (`split_pieces`: stretches of SPLIT_SAMPLES / threads on `Shape::split_threads` threads, one piece at a time,
    /// each piece's raw file removed once it is made into bits; the room: the stream and one piece, §85, §86).
    fn split_raw(&mut self) -> Result<()> {
        let Format::Packed { width, positions } = self.format.clone() else {
            return Ok(());
        };
        // a raw part is of whole-byte samples (`raw_first`): a narrower sample's stream has none
        if self.to_split.is_empty() {
            return Ok(());
        }
        let t = Instant::now();
        let pos: Vec<usize> = (0..self.names.len())
            .map(|k| positions.get(k).copied().unwrap_or(k))
            .collect();
        let piece = self.raw_piece() / self.raw_width();
        // every piece but a part's last holds `piece` samples, a multiple of 8: each line's bits follow on in its
        // next file; past an error stop's cut (`raw_cut`) a piece is removed unread
        let mut pieces = vec![];
        for (raws, n, outs) in std::mem::take(&mut self.to_split) {
            for (i, raw) in raws.into_iter().enumerate() {
                let here = (n as usize).saturating_sub(i * piece).min(piece);
                if here == 0 {
                    let _ = std::fs::remove_file(&raw);
                    continue;
                }
                pieces.push(RawPiece {
                    raw,
                    outs: outs.iter().map(|o| o[i].clone()).collect(),
                    samples: here,
                });
            }
        }
        let threads = self
            .flow
            .as_ref()
            .map(|f| f.shape.split_threads())
            .unwrap_or_else(|| crate::flow::Shape::default().split_threads());
        split_pieces(&pieces, width, &pos, threads)?;
        if let Some(f) = &self.flow {
            f.split_us
                .fetch_add(t.elapsed().as_micros() as u64, std::sync::atomic::Ordering::Relaxed);
        }
        Ok(())
    }

    /// The part being put together ends (`follows`: the next one follows on, a grid restart).
    pub fn close(&mut self, follows: bool) -> Result<()> {
        let Some(cur) = self.cur.take() else { return Ok(()) };
        let n = cur.samples;
        if self.gate.is_some() {
            // the stream's stretch: its windows are the parts
            if n > 0 {
                self.tl_last = Some((cur.tick0, n));
            }
            self.last_samples = n;
            self.last_end = self.at;
            self.follows = follows;
            return Ok(());
        }
        if let Some(p) = self.part_of(cur)? {
            self.parts.push(p);
        }
        self.close_after(n, follows);
        Ok(())
    }

    /// A part's lines put together (None: no samples).
    fn part_of(&mut self, cur: Cur) -> Result<Option<Part>> {
        let n = cur.samples;
        if let Some(raw) = cur.raw {
            // its lines' files are made at the end (`split_raw`)
            raw.close()?;
            let rp = cur.raw_files;
            if n == 0 {
                for p in &rp {
                    let _ = std::fs::remove_file(p);
                }
                return Ok(None);
            }
            let k = self.parts.len();
            let dir = self.dir.clone().expect("dir");
            // each line's bits in a file for each raw piece (the pieces past an error stop's cut have none): the
            // record is made of them in turn and each removed as it is (§86)
            let pieces = (n as usize).div_ceil(self.raw_piece() / self.raw_width());
            let outs: Vec<Vec<PathBuf>> = (0..self.names.len())
                .map(|j| (0..pieces).map(|i| dir.join(format!("p{k}-{j}.{i}.bits"))).collect())
                .collect();
            let chans = outs
                .iter()
                .enumerate()
                .map(|(role, p)| Chan::Bits {
                    name: self.names[role].clone(),
                    data: Data::Pieces(p.clone()),
                    n,
                    step: 1,
                    pin: self.ids.get(role).copied().unwrap_or(0),
                })
                .collect();
            self.to_split.push((rp, n, outs));
            return Ok(Some(Part {
                channels: chans,
                meta: cur.meta,
                tick0: Some(cur.tick0),
                samples: Some(n),
            }));
        }
        let mut chans = vec![];
        for (role, (sink, red)) in cur.sinks.into_iter().zip(cur.red).enumerate() {
            let (name, pin) = (self.names[role].clone(), self.ids.get(role).copied().unwrap_or(0));
            let _ = sink.nbits();
            let data = sink.close()?;
            match red.2 {
                Some((kind, d)) if kind == pt::SAMPLE => chans.push(Chan::Bits {
                    name,
                    data,
                    n: red.1,
                    step: d as u64,
                    pin,
                }),
                Some((kind, d)) => {
                    let bytes = data.bytes()?;
                    if let Data::File(p) = &data {
                        let _ = std::fs::remove_file(p);
                    }
                    chans.push(Chan::Reduced {
                        name,
                        kind,
                        data: bytes,
                        n: red.1,
                        step: d as u64,
                        start_level: red.0.unwrap_or(0),
                        pin,
                    })
                }
                None => chans.push(Chan::Bits {
                    name,
                    data,
                    n,
                    step: 1,
                    pin,
                }),
            }
        }
        Ok((n > 0).then_some(Part {
            channels: chans,
            meta: cur.meta,
            tick0: Some(cur.tick0),
            samples: Some(n),
        }))
    }

    /// What follows a part's end: where it ended, a loss's gap now that the part after it is known.
    fn close_after(&mut self, n: u64, follows: bool) {
        self.last_samples = n;
        self.last_end = self.at;
        self.follows = follows;
        let np = self.parts.len();
        for x in self.lost.iter_mut() {
            if x.next.is_some() && np >= 2 && x.after_part == np as i64 - 2 {
                let (a, b) = (&self.parts[np - 2], &self.parts[np - 1]);
                let gap = b.tick0.unwrap_or(0)
                    - a.tick0.unwrap_or(0)
                    - a.channels.first().map(|c| c.end() as i64).unwrap_or(0);
                if gap > 0 {
                    x.ticks = Some(gap);
                }
                x.next = None;
            }
        }
    }

    /// The end: everything put together (`write_pos`: an error stop's, nothing at or past it is data).
    pub fn finish(&mut self, write_pos: Option<u64>) -> Result<()> {
        // the stream's tail dropped on the host: no later position shows it
        let end = self.at.map(|a| a + self.pending.len() as u64);
        let tail = self
            .host_dropped_in(end.unwrap_or(0), u64::MAX)
            .min(write_pos.map_or(u64::MAX, |w| w.saturating_sub(end.unwrap_or(0))));
        if tail > 0 && !self.stopped {
            let after = self.parts.len() as i64 - if self.cur.is_some() { 0 } else { 1 };
            let mut l = Loss::new(
                after,
                format!(
                    "the host dropped the stream's last {tail} bytes: its spool stayed behind the stream (the disk \
                     wrote slower than the stream came)"
                ),
                self.stop_on_loss,
            );
            if let Format::Packed { width, .. } = self.format {
                l.ticks = Some((tail * 8 / width.max(1) as u64) as i64);
            }
            self.lost.push(l);
        }
        if let Some(w) = write_pos {
            self.raw_cut(w);
        }
        self.work(true, write_pos)?;
        self.close(false)?;
        self.split_raw()?;
        let mut out = vec![];
        if let Some(g) = self.gate.as_mut() {
            g.finish(&mut out);
        }
        self.apply(out)?;
        self.live_flush(true);
        Ok(())
    }

    /// (parts, losses)
    pub fn take(self) -> (Vec<Part>, Vec<Loss>) {
        (self.parts, self.lost)
    }
}

/// What takes a stream's pushes: a spool here, or one on a thread of its own.
pub trait Feed {
    fn segment(&mut self, info: SegmentInfo);
    fn run(&mut self, p0: u64, data: Vec<u8>) -> Result<()>;
    /// Bytes from `p0` that are `buf[range]` (a push's frame, its header and tail kept around them): a feed that
    /// keeps the buffer takes it as it is, without copying the bytes out (§84).
    fn run_in(&mut self, p0: u64, buf: Vec<u8>, range: std::ops::Range<usize>) -> Result<()> {
        self.run(p0, buf[range].to_vec())
    }
    /// put together what can be (a poll's worth)
    fn work(&mut self) -> Result<()>;
    fn lost_any(&self) -> bool;
}

impl Feed for Spool {
    fn segment(&mut self, info: SegmentInfo) {
        Spool::segment(self, info)
    }
    fn run(&mut self, p0: u64, data: Vec<u8>) -> Result<()> {
        Spool::run(self, p0, &data)
    }
    fn run_in(&mut self, p0: u64, buf: Vec<u8>, range: std::ops::Range<usize>) -> Result<()> {
        Spool::run(self, p0, &buf[range])
    }
    fn work(&mut self) -> Result<()> {
        Spool::work(self, false, None)?;
        self.live_flush(false);
        Ok(())
    }
    fn lost_any(&self) -> bool {
        Spool::lost_any(self)
    }
}

enum Job {
    Segment(SegmentInfo),
    /// bytes from a position: `buf[range]`
    Run(u64, Vec<u8>, std::ops::Range<usize>),
    /// bytes from a position the reader dropped on the host (`Flow::spool_full`)
    Dropped(u64, u64),
    Work,
    Watch(u64, Arc<crate::live::LiveQueue>),
    Gate(Arc<crate::soft::SoftRun>, Arc<std::sync::atomic::AtomicBool>),
}

impl Spool {
    /// A worker's piece of work, counted in `fl`; `lost` set once the spool found a loss.
    fn job(&mut self, job: Job, fl: &Flow, lost: &std::sync::atomic::AtomicBool) -> Result<()> {
        use std::sync::atomic::Ordering;
        let t = Instant::now();
        // a test's stall, on the first job whatever it is (a run, as soon as the first bytes came: where
        // the stream is when the stall starts does not hang on when the reader first asks for work)
        let stall = fl.stall.lock().expect("stall").take();
        if let Some(s) = stall {
            s.hold(fl);
        }
        match job {
            Job::Segment(i) => self.segment(i),
            Job::Run(p, d, range) => {
                // counted as pending before it leaves `behind`: the backlog is never seen smaller
                // than it is
                let n = range.len() as u64;
                let r = self.run(p, &d[range]);
                fl.pending.store(self.pending.len() as u64, Ordering::Relaxed);
                fl.taken(n);
                r?;
                // a pending run past WORK_PIECE put together now, not at the next poll: a piece of
                // work stays short whatever the stream's rate (§84)
                if self.pending.len() >= WORK_PIECE {
                    self.work(false, None)?;
                }
            }
            Job::Dropped(p, n) => self.host_dropped(p, n),
            Job::Work => {
                self.work(false, None)?;
                self.live_flush(false);
            }
            Job::Watch(run, q) => self.watch(run, q),
            Job::Gate(run, stop) => self.gate_with(run, stop)?,
        }
        fl.pending.store(self.pending.len() as u64, Ordering::Relaxed);
        fl.worked(t);
        if self.lost_any() {
            lost.store(true, Ordering::SeqCst);
        }
        Ok(())
    }
}

/// A spool on a thread of its own (acquire._Spool's worker): the reader hands the pushes over and goes on reading.
/// It never waits for the worker (but in the first shape, `Shape::counts`): what the worker has not yet taken counts
/// in the stream's backlog (`Flow`), which the transport's IN side keeps within its budget.
pub struct SpoolWorker {
    tx: Option<std::sync::mpsc::Sender<Job>>,
    thread: Option<std::thread::JoinHandle<Result<Spool>>>,
    /// the spool itself where there are no threads (`clock::THREADS`): its work done as it is handed over
    here: Option<Box<Spool>>,
    lost: Arc<std::sync::atomic::AtomicBool>,
    flow: Arc<Flow>,
    /// a watcher's queue and the thread that calls it (`watch`)
    watcher: Option<Watcher>,
    /// ... and with no threads, the queue and what is called, after each piece of work
    watcher_here: Option<(Arc<crate::live::LiveQueue>, crate::driver::Watch)>,
    /// a software trigger handed over (`watch`)
    gated: bool,
    /// a device read at the host's pace (a memory read out): the reader hands everything over and the IN side waits
    /// at the budget, nothing dropped on the host (`waits`)
    waits: bool,
}

/// A watcher's queue, the thread that calls it, and word of its end.
type Watcher = (
    Arc<crate::live::LiveQueue>,
    std::thread::JoinHandle<()>,
    std::sync::mpsc::Receiver<()>,
);

/// How long the end of a capture waits for its watcher to take what is queued (then it goes on without it).
const WATCH_END: std::time::Duration = std::time::Duration::from_secs(1);

impl SpoolWorker {
    /// A worker with counts of its own (a test's, or a spool apart from a transport).
    pub fn start(spool: Spool) -> SpoolWorker {
        SpoolWorker::start_with(spool, Arc::new(Flow::new(crate::flow::Shape::default())))
    }

    /// A worker counting in `flow` (the transport's: its IN side sees the whole backlog).
    pub fn start_with(spool: Spool, flow: Arc<Flow>) -> SpoolWorker {
        SpoolWorker::start_on(spool, flow, crate::clock::THREADS)
    }

    /// `start_with`, on a thread of its own or (`threads` false: the web has none) in place: each piece of work done
    /// as it is handed over.
    pub(crate) fn start_on(mut spool: Spool, flow: Arc<Flow>, threads: bool) -> SpoolWorker {
        let lost = Arc::new(std::sync::atomic::AtomicBool::new(false));
        spool.flow = Some(flow.clone());
        let mut w = SpoolWorker {
            tx: None,
            thread: None,
            here: None,
            lost,
            flow,
            watcher: None,
            watcher_here: None,
            gated: false,
            waits: false,
        };
        if !threads {
            w.here = Some(Box::new(spool));
            return w;
        }
        let (tx, rx) = std::sync::mpsc::channel::<Job>();
        let (fl, flag) = (w.flow.clone(), w.lost.clone());
        let thread = std::thread::Builder::new()
            .name("capture-spool".into())
            .spawn(move || {
                crate::flow::nicer(fl.shape.spool_nice);
                for job in rx {
                    spool.job(job, &fl, &flag)?;
                }
                Ok(spool)
            })
            .expect("a thread");
        (w.tx, w.thread) = (Some(tx), Some(thread));
        w
    }

    /// For a device read at the host's pace (a memory read out, whose IN side waits for room): what the spool has
    /// not taken never makes the reader drop a run (`Flow::spool_full` is a streaming device's).
    pub fn waits(self) -> SpoolWorker {
        self.waits_if(true)
    }

    /// `waits` when `yes`.
    pub fn waits_if(mut self, yes: bool) -> SpoolWorker {
        self.waits = yes;
        self
    }

    /// `ctl`'s watcher (if any) told what the spool puts together from now on, at each poll (`Feed::work`) and at
    /// the end, on a thread of its own behind a bounded queue: the spool never waits for it (`live`). Before the
    /// first bytes; once. `ctl`'s software trigger (if any, `soft`) put on the spool too: only the windows around
    /// its triggers are kept.
    pub fn watch(&mut self, ctl: &crate::driver::Ctl) {
        if let Some(run) = ctl.soft_trigger()
            && !self.gated
        {
            self.gated = true;
            let _ = self.send(Job::Gate(run, ctl.stop_flag()));
        }
        let Some(f) = ctl.watcher() else { return };
        if self.watcher.is_some() || self.watcher_here.is_some() {
            return;
        }
        let q: Arc<crate::live::LiveQueue> = Arc::new(crate::live::LiveQueue::new(crate::live::QUEUE));
        if self.here.is_some() {
            self.watcher_here = Some((q.clone(), f));
            let _ = self.send(Job::Watch(ctl.next_run(), q));
            return;
        }
        let q2 = q.clone();
        let (done, ended) = std::sync::mpsc::channel::<()>();
        let th = std::thread::Builder::new()
            .name("capture-live".into())
            .spawn(move || {
                let _done = done;
                while let Some((mut l, missed)) = q2.pop_wait() {
                    l.missed = missed;
                    f(&l);
                }
            })
            .expect("a thread");
        self.watcher = Some((q.clone(), th, ended));
        let _ = self.send(Job::Watch(ctl.next_run(), q));
    }

    /// With no threads: the watcher told what the spool has queued for it.
    fn tell_here(&self) {
        if let Some((q, f)) = &self.watcher_here {
            while let Some((mut l, missed)) = q.try_pop() {
                l.missed = missed;
                f(&l);
            }
        }
    }

    /// The watcher told the rest and let go: its thread ends once it took what is queued, waited for a while
    /// (`WATCH_END`: a watcher that keeps up has the last `Live` before the capture's result), never longer.
    fn end_watch(&mut self) {
        self.tell_here();
        self.watcher_here = None;
        if let Some((q, th, ended)) = self.watcher.take() {
            q.close();
            if let Err(std::sync::mpsc::RecvTimeoutError::Disconnected) = ended.recv_timeout(WATCH_END) {
                let _ = th.join();
            }
        }
    }

    fn send(&mut self, job: Job) -> Result<()> {
        // a spool that stayed behind (a disk slower than the stream): the run dropped here, counted and said where it
        // was, and the reader goes on - it never waits for the disk (§91)
        let full = match &job {
            Job::Run(p, _, d) if !self.waits => self.flow.spool_full(d.len() as u64).then_some((*p, d.len() as u64)),
            _ => None,
        };
        if let Some((p, n)) = full {
            self.flow.dropped(n);
            return self.send(Job::Dropped(p, n));
        }
        if let Job::Run(_, _, d) = &job {
            if !self.flow.spool_room() {
                let t = Instant::now();
                while !self.flow.spool_room() && self.thread.as_ref().is_some_and(|t| !t.is_finished()) {
                    crate::clock::sleep(std::time::Duration::from_millis(1));
                }
                Flow::longest(&self.flow.hand_max_us, t);
            }
            self.flow.hand(d.len() as u64);
        }
        if let Some(spool) = self.here.as_mut() {
            let r = spool.job(job, &self.flow, &self.lost);
            if r.is_err() {
                // stopped in error, as its thread would: nothing more is taken
                self.here = None;
            }
            self.tell_here();
            return r;
        }
        match &self.tx {
            Some(tx) => match tx.send(job) {
                Ok(()) => Ok(()),
                Err(e) => {
                    if let Job::Run(_, _, d) = &e.0 {
                        self.flow.taken(d.len() as u64);
                    }
                    Err(self.stop_err())
                }
            },
            None => Err(self.stop_err()),
        }
    }

    fn stop_err(&mut self) -> Error {
        self.tx = None;
        match self.thread.take().map(|t| t.join()) {
            Some(Ok(Err(e))) => e,
            _ => Error::Runtime("the stream's spool stopped".into()),
        }
    }

    /// The end: everything handed over put together (`write_pos`: an error stop's). -> (parts, losses)
    pub fn finish(mut self, write_pos: Option<u64>) -> Result<(Vec<Part>, Vec<Loss>)> {
        self.tx = None;
        let joined = match self.here.take() {
            Some(s) => Some(Ok(Ok(*s))),
            None => self.thread.take().map(|t| t.join()),
        };
        let mut spool = match joined {
            Some(Ok(Ok(s))) => s,
            Some(Ok(Err(e))) => {
                self.end_watch();
                return Err(e);
            }
            _ => {
                self.end_watch();
                return Err(Error::Runtime("the stream's spool stopped".into()));
            }
        };
        let done = spool.finish(write_pos);
        self.end_watch();
        done?;
        Ok(spool.take())
    }
}

impl Drop for SpoolWorker {
    /// Whatever it had not put together leaves the stream's backlog (a worker that stopped in error kept some).
    fn drop(&mut self) {
        use std::sync::atomic::Ordering;
        self.tx = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        self.end_watch();
        self.flow.behind.store(0, Ordering::Relaxed);
        self.flow.behind_n.store(0, Ordering::Relaxed);
        self.flow.pending.store(0, Ordering::Relaxed);
    }
}

impl Feed for SpoolWorker {
    fn segment(&mut self, info: SegmentInfo) {
        let _ = self.send(Job::Segment(info));
    }
    fn run(&mut self, p0: u64, data: Vec<u8>) -> Result<()> {
        let n = data.len();
        self.send(Job::Run(p0, data, 0..n))
    }
    fn run_in(&mut self, p0: u64, buf: Vec<u8>, range: std::ops::Range<usize>) -> Result<()> {
        self.send(Job::Run(p0, buf, range))
    }
    fn work(&mut self) -> Result<()> {
        self.send(Job::Work)
    }
    /// A loss the spool found, or a run the reader dropped (the spool behind it: a loss whose place the spool
    /// says once it catches up, and a stream stopping at its first loss stops now).
    fn lost_any(&self) -> bool {
        self.lost.load(std::sync::atomic::Ordering::SeqCst)
            || self.flow.dropped_bytes.load(std::sync::atomic::Ordering::Relaxed) > 0
    }
}

/// One segment's bytes (a one-shot's or a repeat's) as its channels, in the order asked.
pub fn segment_channels(
    format: &Format,
    data: &[u8],
    samples: u64,
    names: &[String],
    ids: &[u16],
) -> Result<Vec<Chan>> {
    let pin = |k: usize| ids.get(k).copied().unwrap_or(0);
    match format {
        Format::Packed { width, positions } => {
            let total = (data.len() * 8 / (*width).max(1)) as u64;
            if samples > total {
                return Err(Error::Value(format!(
                    "{samples} samples of {width} bits need {} bytes, got {}",
                    (samples * *width as u64).div_ceil(8),
                    data.len()
                )));
            }
            Ok(names
                .iter()
                .enumerate()
                .map(|(k, name)| Chan::Bits {
                    name: name.clone(),
                    data: Data::Mem(packed::column(
                        data,
                        *width,
                        positions.get(k).copied().unwrap_or(k),
                        samples as usize,
                    )),
                    n: samples,
                    step: 1,
                    pin: pin(k),
                })
                .collect())
        }
        Format::Blocks(b) => {
            let cols = b.columns(data, samples as usize)?;
            Ok(names
                .iter()
                .zip(cols)
                .enumerate()
                .map(|(k, (name, col))| match col {
                    Column::Raw(mut bits) => {
                        bits.truncate(samples.div_ceil(8) as usize);
                        Chan::Bits {
                            name: name.clone(),
                            data: Data::Mem(bits),
                            n: samples,
                            step: 1,
                            pin: pin(k),
                        }
                    }
                    Column::Reduced(rc) if rc.kind == pt::SAMPLE => Chan::Bits {
                        name: name.clone(),
                        data: Data::Mem(rc.data),
                        n: rc.n as u64,
                        step: rc.d as u64,
                        pin: pin(k),
                    },
                    Column::Reduced(rc) => Chan::Reduced {
                        name: name.clone(),
                        kind: rc.kind,
                        data: rc.data,
                        n: rc.n as u64,
                        step: rc.d as u64,
                        start_level: rc.start_level,
                        pin: pin(k),
                    },
                })
                .collect())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(position: u64, samples: u64, start_ns: u64) -> SegmentInfo {
        SegmentInfo {
            position,
            samples,
            start_ns,
            start_uncertainty_ns: 5,
        }
    }

    fn spool(stop: bool) -> Spool {
        Spool::new(
            vec!["A".into(), "B".into()],
            vec![10, 11],
            (1_000_000, 1),
            Format::Packed {
                width: 8,
                positions: vec![0, 1],
            },
            stop,
            None,
        )
    }

    /// A stream of 16-bit samples with a gap (two parts), put together on disk as it came (raw, made into the lines'
    /// bits at the end) and in memory as it comes: the same parts, the same bits; the raw files gone, and a watcher
    /// keeps the lines' bits made as the stream comes.
    #[test]
    fn a_stream_written_as_it_came_is_split_at_its_end_as_one_split_as_it_comes() {
        let dir = std::env::temp_dir().join(format!("wsk-raw-first-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let names: Vec<String> = (0..5).map(|k| format!("L{k}")).collect();
        let positions = vec![0, 3, 8, 9, 15];
        let sample = |i: u64| (i.wrapping_mul(2654435761) >> 7) as u16;
        let bytes = |a: u64, n: u64| (a..a + n).flat_map(|i| sample(i).to_le_bytes()).collect::<Vec<u8>>();
        let feed = |s: &mut Spool| {
            // 3 runs, then a skipped stretch (a loss), then 2 more; odd lengths, not whole bytes of bits
            let mut pos = 0u64;
            for (n, skip) in [(1001u64, 0u64), (77, 0), (4097, 0), (333, 500), (9, 0)] {
                pos += skip * 2;
                s.run(pos, &bytes(pos / 2, n)).unwrap();
                s.work(false, None).unwrap();
                pos += n * 2;
            }
            s.finish(None).unwrap();
        };
        let mk = |d: Option<&Path>| {
            Spool::new(
                names.clone(),
                vec![0; 5],
                (1_000_000, 1),
                Format::Packed {
                    width: 16,
                    positions: positions.clone(),
                },
                false,
                d,
            )
        };
        let mut disk = mk(Some(&dir));
        assert!(!disk.raw_first());
        // the default; `split=stream` makes the lines' bits as the stream comes
        disk.flow = Some(Arc::new(Flow::new(crate::flow::Shape::parse("split=stream"))));
        assert!(!disk.raw_first());
        let after = Arc::new(Flow::new(crate::flow::Shape::parse("")));
        disk.flow = Some(after.clone());
        assert!(disk.raw_first());
        feed(&mut disk);
        let mut mem = mk(None);
        assert!(!mem.raw_first());
        feed(&mut mem);
        let ((dp, dl), (mp, ml)) = (disk.take(), mem.take());
        assert_eq!((dl.len(), ml.len()), (1, 1));
        assert_eq!(dp.len(), 2);
        assert_eq!(
            dp.iter().map(|p| (p.tick0, p.samples)).collect::<Vec<_>>(),
            mp.iter().map(|p| (p.tick0, p.samples)).collect::<Vec<_>>()
        );
        for (a, b) in dp.iter().zip(&mp) {
            for (ca, cb) in a.channels.iter().zip(&b.channels) {
                let (Chan::Bits { data: da, n: na, .. }, Chan::Bits { data: db, n: nb, .. }) = (ca, cb) else {
                    panic!("bits")
                };
                assert_eq!(na, nb);
                let (x, y) = (da.bytes().unwrap(), db.bytes().unwrap());
                assert!(matches!(da, Data::Pieces(_)));
                assert_eq!(x[..(*na as usize).div_ceil(8)], y[..(*nb as usize).div_ceil(8)]);
            }
        }
        // the bits are the samples': part 0 from sample 0, line L3 is bit 9
        let Chan::Bits { data, .. } = &dp[0].channels[3] else {
            panic!()
        };
        let x = data.bytes().unwrap();
        assert!((0..5175).all(|i| packed::bit(&x, i) as u16 == sample(i as u64) >> 9 & 1));
        assert!(
            std::fs::read_dir(&dir)
                .unwrap()
                .all(|e| !e.unwrap().path().to_string_lossy().ends_with(".raw"))
        );
        // a watcher: the lines' bits as the stream comes
        let mut watched = mk(Some(&dir));
        watched.flow = Some(after);
        watched.watch(0, Arc::new(crate::live::LiveQueue::new(4)));
        assert!(!watched.raw_first());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A stream through a spool's worker as a probe's pushes bring it (`Feed::run_in`: each push's bytes inside its
    /// frame), in pushes that cut samples in two, with segment records, a skipped stretch (a loss), past WORK_PIECE
    /// between two polls, and an error stop's write position inside the last pushes: written as it comes and split
    /// at the end (split=after, `raw_run`, §84; in its usual pieces, and in pieces of 16 and 24 KiB that the pushes
    /// and their cut samples cross, the last pieces past the write position, also with a writer's thread, §85; split
    /// on one thread and on three, §86), split as it comes (split=stream) and in memory, the same record - parts,
    /// ticks, meta, losses and every line's bits, which are the samples' - for 16 lines of two bytes (a WeAct LA V2's)
    /// and 7 of one (a P4's); written out a piece at a time (`save::write_spending`), the same file, byte for byte, as
    /// the record's changes in memory make, with no file of the lines left (§86).
    #[test]
    fn every_shape_of_a_stream_makes_the_same_record() {
        for (width, lines) in [(16usize, 16usize), (8, 7)] {
            let b = (width / 8) as u64;
            // half the lines noise (a change every other sample: written as bits), half slow (a change every 2048
            // samples: written as events)
            let sample = |i: u64| {
                let (h, slow) = ((i.wrapping_mul(2654435761) >> 5) as u32, (i >> 11) as u32);
                if width == 16 {
                    (h & 0xFF) | (slow & 0xFF) << 8
                } else {
                    (h & 0x0F) | (slow & 0x0F) << 4
                }
            };
            let byte = |q: u64| (sample(q / b) >> (8 * (q % b))) as u8;
            // (position, bytes) of each push: odd lengths; a stretch skipped after the third
            let mut pushes = vec![];
            let mut pos = 0u64;
            for k in 0..40u64 {
                let n = if k == 20 { 9 << 20 } else { 16_383 + 2 * k };
                if k == 3 {
                    pos += 1001 * b + 1;
                }
                pushes.push((pos, n));
                pos += n;
            }
            let end = pos;
            let write_pos = end - 50_001;
            let positions: Vec<usize> = (0..lines).rev().collect();
            let run_on = |dir: Option<&Path>, shape: &str, threads: bool| {
                let s = Spool::new(
                    (0..lines).map(|k| format!("L{k}")).collect(),
                    (0..lines as u16).collect(),
                    (200_000_000, 1),
                    Format::Packed {
                        width,
                        positions: positions.clone(),
                    },
                    false,
                    dir,
                );
                let flow = Arc::new(Flow::new(crate::flow::Shape::parse(shape)));
                let mut w = SpoolWorker::start_on(s, flow.clone(), threads);
                for (k, &(p, n)) in pushes.iter().enumerate() {
                    if k % 7 == 0 {
                        w.segment(info(p, n / b, 1_000 + p * 5));
                    }
                    // a frame: a header, the bytes, a tail
                    let mut f = vec![0xA5u8; 15];
                    f.extend((p..p + n).map(byte));
                    f.extend([0x5A; 6]);
                    Feed::run_in(&mut w, p, f, 15..15 + n as usize).unwrap();
                    if k % 9 == 4 {
                        Feed::work(&mut w).unwrap();
                    }
                }
                let out = w.finish(Some(write_pos)).unwrap();
                assert_eq!(flow.backlog(), 0);
                out
            };
            let run = |dir: Option<&Path>, shape: &str| run_on(dir, shape, true);
            let dir = std::env::temp_dir().join(format!("wsk-shapes-{}-{width}", std::process::id()));
            let disk = [
                "",
                "piece=16",
                "piece=24",
                "piece=16,writer",
                "split=stream",
                "piece=16,split_threads=3",
                "piece=24,split_threads=1",
                "split_threads=1",
            ];
            let ds: Vec<PathBuf> = (0..disk.len()).map(|k| dir.join(format!("d{k}"))).collect();
            for d in &ds {
                std::fs::create_dir_all(d).unwrap();
            }
            let mut records: Vec<_> = ds.iter().zip(disk).map(|(d, shape)| run(Some(d), shape)).collect();
            records.push(run(None, ""));
            let mem = records.len() - 1;
            let seen = |(parts, lost): &(Vec<Part>, Vec<Loss>)| {
                let lines: Vec<Vec<(Vec<u8>, u64)>> = parts
                    .iter()
                    .map(|p| {
                        p.channels
                            .iter()
                            .map(|c| {
                                let Chan::Bits { data, n, .. } = c else { panic!("bits") };
                                let bits = data.bytes().unwrap();
                                (bits[..(*n as usize).div_ceil(8)].to_vec(), *n)
                            })
                            .collect()
                    })
                    .collect();
                let heads: Vec<_> = parts.iter().map(|p| (p.tick0, p.samples, p.meta.clone())).collect();
                let losses: Vec<_> = lost.iter().map(|l| format!("{l:?}")).collect();
                (heads, lines, losses)
            };
            let want = seen(&records[mem]);
            assert_eq!(want.0.len(), 2, "two parts");
            assert_eq!(want.2.len(), 1, "one loss");
            for (r, shape) in records[..mem].iter().zip(disk) {
                assert!(seen(r) == want, "width {width}, {shape:?}");
            }
            // with no threads (the web): its work done as it is handed over, the same record
            assert!(seen(&run_on(None, "", false)) == want, "width {width}, in place");
            // the bits are the samples': each part from its first byte, line k at bit positions[k]; the last part
            // ends before the write position
            for ((p0, part), lines_bits) in [0, pushes[3].0].iter().zip(&want.0).zip(&want.1) {
                let n = part.1.unwrap();
                for (k, (bits, _)) in lines_bits.iter().enumerate() {
                    for i in (0..n).step_by(997) {
                        let s = sample(p0 / b + i) as u64;
                        assert_eq!(packed::bit(bits, i as usize) as u64, s >> positions[k] & 1);
                    }
                }
            }
            assert_eq!(pushes[3].0 + want.0[1].1.unwrap() * b, write_pos / b * b);
            for d in &ds {
                assert!(
                    std::fs::read_dir(d)
                        .unwrap()
                        .all(|e| !e.unwrap().path().to_string_lossy().ends_with(".raw"))
                );
            }
            // written out (`save::write_spending`, the lines on disk made into the file a piece at a time): the file
            // the record's changes in memory make (`to_capture`), byte for byte, from every shape; no file of the
            // lines left behind
            let acquired = |(parts, lost): &(Vec<Part>, Vec<Loss>)| crate::parts::Acquired {
                tick_hz: (200_000_000, 1),
                channels: vec![],
                meta: Map::new(),
                parts: Some(parts.clone()),
                lost: lost.clone(),
                layout: "timeline".into(),
                temp_dir: None,
                samples: None,
            };
            let id = "00112233445566778899aabbccddeeff";
            let mut cap = crate::save::to_capture(&acquired(&records[mem]), &Map::new()).unwrap();
            cap.id = Some(id.into());
            let want_file = dir.join("want.wireskein");
            wireskein_io::write::write_wireskein(&want_file, &cap, &[]).unwrap();
            let want_file = std::fs::read(&want_file).unwrap();
            for (k, (r, shape)) in records.iter().zip(disk.iter().chain([&"memory"])).enumerate() {
                let out = dir.join(format!("{k}.wireskein"));
                crate::save::write_spending_as(&acquired(r), &out, &Map::new(), &[], Some(id)).unwrap();
                assert!(
                    std::fs::read(&out).unwrap() == want_file,
                    "width {width}, {shape:?} written"
                );
                if let Some(d) = ds.get(k) {
                    assert_eq!(
                        std::fs::read_dir(d).unwrap().count(),
                        0,
                        "width {width}, {shape:?} spent"
                    );
                }
            }
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// A long stream of fast clocks (a line that changes at every sample, every other, ... beside slow ones: changes
    /// that, held in memory, take 64 times the bits) in many pieces, split on one thread and on three and in one
    /// piece: the same lines' bits as in memory, and written out a piece at a time the file their changes in memory
    /// make, byte for byte, no file of the lines left (§86).
    #[test]
    fn a_long_stream_of_fast_clocks_makes_the_same_record() {
        let lines = 16usize;
        let n = 3_000_017u64;
        let sample = |i: u64| -> u16 {
            let fast = (i & 0xFF) as u16; // D0 changes at every sample, D7 every 128
            let slow = ((i >> 13) & 0x0F) as u16 | (((i.wrapping_mul(2654435761) >> 9) & 0x0F) as u16) << 4;
            fast | slow << 8
        };
        let dir = std::env::temp_dir().join(format!("wsk-fast-{}", std::process::id()));
        let run = |d: Option<&Path>, shape: &str| {
            let mut s = Spool::new(
                (0..lines).map(|k| format!("D{k}")).collect(),
                (0..lines as u16).collect(),
                (200_000_000, 1),
                Format::Packed {
                    width: 16,
                    positions: (0..lines).collect(),
                },
                false,
                d,
            );
            s.flow = Some(Arc::new(Flow::new(crate::flow::Shape::parse(shape))));
            let mut i = 0u64;
            while i < n {
                let k = (n - i).min(333_331);
                let data: Vec<u8> = (i..i + k).flat_map(|j| sample(j).to_le_bytes()).collect();
                s.run(2 * i, &data).unwrap();
                s.work(false, None).unwrap();
                i += k;
            }
            s.finish(None).unwrap();
            s.take()
        };
        let shapes = ["piece=64,split_threads=3", "piece=64,split_threads=1", ""];
        let ds: Vec<PathBuf> = (0..shapes.len()).map(|k| dir.join(format!("d{k}"))).collect();
        for d in &ds {
            std::fs::create_dir_all(d).unwrap();
        }
        let mem = run(None, "");
        let records: Vec<_> = ds.iter().zip(shapes).map(|(d, s)| run(Some(d), s)).collect();
        let bits = |(parts, _): &(Vec<Part>, Vec<Loss>)| -> Vec<Vec<u8>> {
            parts[0]
                .channels
                .iter()
                .map(|c| {
                    let Chan::Bits { data, .. } = c else { panic!("bits") };
                    data.bytes().unwrap()
                })
                .collect()
        };
        let want = bits(&mem);
        assert!(
            (0..n as usize)
                .step_by(4999)
                .all(|i| packed::bit(&want[0], i) == (i & 1) as u8)
        );
        let Chan::Bits { data, .. } = &records[0].0[0].channels[0] else {
            panic!()
        };
        assert!(matches!(data, Data::Pieces(p) if p.len() == (n as usize).div_ceil(32 << 10)));
        for (r, shape) in records.iter().zip(shapes) {
            assert_eq!(r.0.len(), 1);
            assert!(bits(r) == want, "{shape:?}");
        }
        let acquired = |(parts, lost): &(Vec<Part>, Vec<Loss>)| crate::parts::Acquired {
            tick_hz: (200_000_000, 1),
            channels: vec![],
            meta: Map::new(),
            parts: Some(parts.clone()),
            lost: lost.clone(),
            layout: "timeline".into(),
            temp_dir: None,
            samples: None,
        };
        let id = "00112233445566778899aabbccddeeff";
        let mut cap = crate::save::to_capture(&acquired(&mem), &Map::new()).unwrap();
        cap.id = Some(id.into());
        let want_file = dir.join("want.wireskein");
        wireskein_io::write::write_wireskein(&want_file, &cap, &[]).unwrap();
        let want_file = std::fs::read(&want_file).unwrap();
        for ((r, shape), d) in records.iter().zip(shapes).zip(&ds) {
            let out = dir.join("out.wireskein");
            crate::save::write_spending_as(&acquired(r), &out, &Map::new(), &[], Some(id)).unwrap();
            assert!(std::fs::read(&out).unwrap() == want_file, "{shape:?} written");
            assert_eq!(std::fs::read_dir(d).unwrap().count(), 0, "{shape:?} spent");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A stream on disk of samples narrower than a byte (2 lines in 4 bits) is split as it comes, split=after or not:
    /// it has no raw part, and its end makes none into bits (a P4's logic beside analog lines).
    #[test]
    fn a_stream_of_narrow_samples_on_disk_has_no_raw_part() {
        let dir = std::env::temp_dir().join(format!("wsk-narrow-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = Spool::new(
            vec!["A".into(), "B".into()],
            vec![10, 11],
            (1_000_000, 1),
            Format::Packed {
                width: 4,
                positions: vec![0, 1],
            },
            false,
            Some(&dir),
        );
        s.flow = Some(Arc::new(Flow::new(crate::flow::Shape::parse(""))));
        assert!(!s.raw_first());
        let data: Vec<u8> = (0..100u8).collect();
        s.segment(info(0, 200, 1000));
        s.run(0, &data).unwrap();
        s.finish(None).unwrap();
        let (parts, lost) = s.take();
        assert!(lost.is_empty());
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].samples, Some(200));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_stream_without_a_gap_is_one_part() {
        let mut s = spool(true);
        let data: Vec<u8> = (0..100u8).collect();
        s.segment(info(0, 50, 1000));
        s.run(0, &data[..50]).unwrap();
        s.work(false, None).unwrap();
        s.segment(info(50, 50, 51_000));
        s.run(50, &data[50..]).unwrap();
        s.finish(None).unwrap();
        let (parts, lost) = s.take();
        assert!(lost.is_empty());
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].samples, Some(100));
        let Chan::Bits {
            data: Data::Mem(a), n, ..
        } = &parts[0].channels[0]
        else {
            panic!()
        };
        assert_eq!(*n, 100);
        assert_eq!(a.len(), 13);
        assert_eq!(
            (0..100).map(|i| packed::bit(a, i)).collect::<Vec<_>>(),
            (0..100).map(|i| (i & 1) as u8).collect::<Vec<_>>()
        );
    }

    #[test]
    fn a_skipped_position_is_a_loss_and_ends_the_part() {
        for stop in [true, false] {
            let mut s = spool(stop);
            s.segment(info(0, 40, 0));
            s.run(0, &[1u8; 40]).unwrap();
            s.segment(info(80, 40, 80_000));
            s.run(80, &[0u8; 40]).unwrap();
            s.finish(None).unwrap();
            let (parts, lost) = s.take();
            assert_eq!(lost.len(), 1);
            assert_eq!(lost[0].after_part, 0);
            assert_eq!(lost[0].stopped, stop);
            if stop {
                assert_eq!(parts.len(), 1);
            } else {
                assert_eq!(parts.len(), 2);
                assert_eq!(parts[1].tick0, Some(80));
                assert_eq!(lost[0].ticks, Some(40));
            }
        }
    }

    #[test]
    fn rounds_as_python_does() {
        assert_eq!(round_div(5, 2), 2);
        assert_eq!(round_div(7, 2), 4);
        assert_eq!(round_div(-5, 2), -2);
        assert_eq!(round_div(10, 3), 3);
    }

    /// With no threads (`clock::THREADS`) a watcher is told in place, by the time the work that found it is done,
    /// and the last of it before the capture's end; an error stops the spool as it stops its thread.
    #[test]
    fn a_spool_in_place_tells_its_watcher_as_it_goes() {
        let spool = || {
            Spool::new(
                vec!["A".into()],
                vec![0],
                (1_000_000, 1),
                Format::Packed {
                    width: 8,
                    positions: vec![0],
                },
                false,
                None,
            )
        };
        let told = Arc::new(std::sync::Mutex::new(vec![]));
        let t2 = told.clone();
        let ctl = crate::driver::Ctl::new().watching(move |l| t2.lock().unwrap().push((l.last, l.missed)));
        let mut w = SpoolWorker::start_on(spool(), Arc::new(Flow::default()), false);
        w.watch(&ctl);
        for k in 0..4u64 {
            let d: Vec<u8> = (0..1000u64).map(|i| (i / 10 % 2) as u8).collect();
            Feed::run(&mut w, k * 1000, d).unwrap();
            Feed::work(&mut w).unwrap();
            assert_eq!(told.lock().unwrap().len() as u64, k + 1, "told at each poll");
        }
        assert!(!Feed::lost_any(&w));
        Feed::run(&mut w, 5000, vec![0; 100]).unwrap();
        Feed::work(&mut w).unwrap();
        assert!(Feed::lost_any(&w), "the stretch skipped is known at once");
        let (parts, lost) = w.finish(None).unwrap();
        assert_eq!((parts.len(), lost.len()), (2, 1));
        let told = told.lock().unwrap();
        assert!(told.last().unwrap().0, "the last says it is the end: {told:?}");
        assert!(told.iter().all(|t| t.1 == 0), "{told:?}");
    }
}
