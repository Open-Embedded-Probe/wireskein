//! How a stream's bytes flow from a device's IN side to the files (bench/notes/2026-11-24-rust-plan.ja.md §42, shared
//! by every device since §45): the counts the stages share, so the IN side can see the whole backlog, and where it
//! stood still is measured.
//!
//! The IN side never waits for the stages after it while the backlog - the bytes in the transport's queue and the
//! bytes handed to the spool and not yet put together and written out - is within the budget: a stage that stops
//! for a while (the disk's write-back, a host with every core busy) leaves its bytes in memory and catches up after.
//! A spool that stays behind (a disk slower than the stream) does not stop the reading: past `Flow::spool_full`
//! (the budget less `DROP_MARGIN`) the reader drops what it would hand to the spool, counted (`dropped_bytes`) and
//! recorded as a loss where it was (§91), and goes on reading - the probe's link and its keepalives never wait for a
//! disk. Past the whole budget (the reader itself behind: a host with every core busy) the IN side holds back (the
//! probe's own buffer fills and it drops whole frames, which the positions show as a loss): memory stays bounded
//! whatever the host keeps up with. (What the reader took into its own buffer and has not yet handed on - Link::recv
//! takes 8 MiB at most at a time - is not counted: the bound is the budget and that.)

use crate::clock::Instant;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::time::Duration;

/// The backlog a stream may build up by default: bytes received and not yet written out. 512 MiB is 13 s at
/// 40 MB/s, more than oep-client-python's UsbProcessStream holds in its two processes and its spool (64 + 64 +
/// 256 MiB).
pub const BUDGET: u64 = 512 << 20;

/// The part of the budget kept for the reader: the spool's backlog past `budget - budget / DROP_MARGIN` makes the
/// reader drop what it would hand on (a loss on the host, `Flow::spool_full`) before the IN side holds back, so a
/// disk that cannot keep up leaves the link read (its answers, its keepalives) and only the reader's own lag (the
/// rest, 64 MiB of the default) holds the IN side.
pub const DROP_MARGIN: u64 = 8;

/// The spans the spool's pieces of work are counted in (`Flow::work_hist`), their upper ends in microseconds.
pub const WORK_SPANS: [u64; 8] = [100, 300, 1_000, 3_000, 10_000, 30_000, 100_000, 300_000];

/// A spool file's buffer: a channel's bits go to the disk this many bytes at a time.
pub const FILE_BUFFER: usize = 1 << 20;

/// The bytes of a stream written as it came (`split=after`) each file holds: after the stream ends each piece is made
/// into the lines' bits and removed in turn, so the files never hold much more than the stream (64 MiB more at most,
/// §85), where one file for the stream held it twice while it was split.
pub const RAW_PIECE: usize = 64 << 20;

/// The most threads a stream written as it came is made into its lines' bits by after it ends (fewer where the host
/// has fewer CPUs, `Shape::split_threads`): its pieces cut into stretches taken in turn, each piece's file removed
/// once its last stretch is made, one piece at a time (the room: the stream and one piece, as on one thread, §86).
pub const SPLIT_THREADS: usize = 4;

/// The shape of the flow, changed by `WIRESKEIN_CAPTURE_FLOW` (or `WIRESKEIN_OEP_FLOW`, the name an OEP stream has
/// taken it by; words separated by commas): `budget=MIB` the backlog's
/// bound (the host's room is its user's to give), `split_threads=N` (the threads making a stream written as it came
/// into its lines' bits, `SPLIT_THREADS`; 0: as many as the host's CPUs, at most that), and for a bench comparing
/// shapes `counts` (the first shape of §37), `buffer=KIB` (a spool file's buffer), `piece=KIB` (a raw piece's bytes,
/// `RAW_PIECE`), `nice=N` (the spool's thread that much nicer than the IN side), `writer` (the spool's files written
/// on a thread of their own), `split=stream` (a stream's lines' bits made as it comes, as before the default became
/// `split=after`: a stream on disk written as it came, made into its lines' bits after it ends, `Spool::raw_first`),
/// and for a test or a bench of a slow disk `disk=MBPS` (the spool's writes to its files paced at that many MB/s:
/// a disk that writes no faster, §91).
#[derive(Debug, Clone, PartialEq)]
pub struct Shape {
    /// the transport's queue bounded at this many chunks and the spool's at that many pieces, each on its own,
    /// instead of the budget in bytes over both ((0, 0): the budget)
    pub counts: (u64, u64),
    pub budget: u64,
    pub file_buffer: usize,
    /// the spool's thread this much nicer (Linux: its own nice value; 0 leaves it)
    pub spool_nice: i32,
    /// the spool's files written on a thread of their own
    pub writer: bool,
    /// a stream written as it came, made into its lines' bits after it ends (`Spool::raw_first`; the default,
    /// `split=stream` the other way)
    pub split_after: bool,
    /// the bytes of each file of a stream written as it came (`RAW_PIECE`)
    pub raw_piece: usize,
    /// the threads that make it into its lines' bits after it ends (0: the host's CPUs, at most `SPLIT_THREADS`)
    pub split_threads: usize,
    /// a test's or a bench's slow disk: the spool's writes paced at this many MB/s (0: as the disk takes them)
    pub disk_mbps: f64,
}

impl Default for Shape {
    fn default() -> Shape {
        Shape {
            counts: (0, 0),
            budget: BUDGET,
            file_buffer: FILE_BUFFER,
            spool_nice: 0,
            writer: false,
            split_after: true,
            raw_piece: RAW_PIECE,
            split_threads: 0,
            disk_mbps: 0.0,
        }
    }
}

impl Shape {
    /// The default, changed by `WIRESKEIN_CAPTURE_FLOW`, else `WIRESKEIN_OEP_FLOW` (the user's room, or a bench's
    /// shape).
    pub fn from_env() -> Shape {
        let v = std::env::var("WIRESKEIN_CAPTURE_FLOW")
            .or_else(|_| std::env::var("WIRESKEIN_OEP_FLOW"))
            .unwrap_or_default();
        Shape::parse(&v)
    }

    pub fn parse(text: &str) -> Shape {
        let mut s = Shape::default();
        for w in text.split(',').map(str::trim).filter(|w| !w.is_empty()) {
            let (k, v) = w.split_once('=').unwrap_or((w, ""));
            let n = v.parse::<u64>().ok();
            match (k, n) {
                ("counts", _) => {
                    s.counts = (4096, 8192);
                    s.budget = u64::MAX;
                    s.file_buffer = 8 << 10;
                }
                ("budget", Some(n)) => s.budget = n << 20,
                ("buffer", Some(n)) => s.file_buffer = (n as usize) << 10,
                ("piece", Some(n)) => s.raw_piece = (n as usize) << 10,
                ("nice", Some(n)) => s.spool_nice = n as i32,
                ("writer", _) => s.writer = true,
                ("split", _) if v == "after" => s.split_after = true,
                ("split", _) if v == "stream" => s.split_after = false,
                ("split_threads", Some(n)) => s.split_threads = n as usize,
                ("disk", _) => s.disk_mbps = v.parse::<f64>().unwrap_or(0.0).max(0.0),
                _ => {}
            }
        }
        s
    }

    /// The threads a stream written as it came is made into its lines' bits by: `split_threads`, else the host's
    /// CPUs, at most SPLIT_THREADS.
    pub fn split_threads(&self) -> usize {
        match self.split_threads {
            0 => std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(1)
                .min(SPLIT_THREADS),
            n => n,
        }
    }
}

#[derive(Debug)]
pub struct Flow {
    pub shape: Shape,
    /// bytes in the transport's queue (the IN side's, not yet taken by the reader)
    pub queued: AtomicU64,
    /// bytes handed to the spool and not yet taken by it
    pub behind: AtomicU64,
    /// bytes the spool took and has not yet put together (its pending run, set after each piece of its work)
    pub pending: AtomicU64,
    /// bytes handed to the spool's writer and not yet written (`Shape::writer`)
    pub writing: AtomicU64,
    /// the most these came to together
    pub backlog_max: AtomicU64,
    /// the backlog's bound in bytes
    pub budget: AtomicU64,
    /// the longest the IN side held a chunk back (the backlog at its budget), in microseconds
    pub held_max_us: AtomicU64,
    /// the longest one piece of the spool's work took (its writes included), in microseconds
    pub work_max_us: AtomicU64,
    /// how many of the spool's pieces of work took each span of `WORK_SPANS` (the last: longer), and all of
    /// them together in microseconds
    pub work_hist: [AtomicU64; WORK_SPANS.len() + 1],
    pub work_total_us: AtomicU64,
    /// the longest one write to a file took, in microseconds
    pub write_max_us: AtomicU64,
    /// how long a stream written as it came took to make into its lines' bits after it ended, in microseconds
    pub split_us: AtomicU64,
    /// the longest the reader waited to hand bytes to the spool, in microseconds
    pub hand_max_us: AtomicU64,
    /// bytes the reader dropped rather than hand to a spool that stayed behind (`spool_full`), and the runs
    pub dropped_bytes: AtomicU64,
    pub dropped_runs: AtomicU64,
    /// chunks in the transport's queue, and pieces handed to the spool
    pub queued_n: AtomicU64,
    pub behind_n: AtomicU64,
    /// a slow disk's pace (`Shape::disk_mbps`): when its writes so far are done
    pub disk_next: std::sync::Mutex<Option<Instant>>,
    /// a test's stall: the spool's first job waits first (a disk that held it back; the demo device's `stall=`)
    pub stall: std::sync::Mutex<Option<Stall>>,
}

/// How long a test's stall holds the spool (`Flow::stall`).
#[derive(Clone)]
pub enum Stall {
    /// this long (how much the stream moved meanwhile depends on the host: a bench's stall)
    For(Duration),
    /// until this holds of the flow (polled each millisecond, `STALL_CAP` at most): a stall that ends on what
    /// happened - the device dropped a chunk, the backlog reached a size - whatever the host's pace, so a test's
    /// outcome does not change with how busy the host is
    Until(std::sync::Arc<dyn Fn(&Flow) -> bool + Send + Sync>),
}

/// The longest a `Stall::Until` holds (a condition that never came: the stream goes on rather than hang).
pub const STALL_CAP: Duration = Duration::from_secs(60);

impl std::fmt::Debug for Stall {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Stall::For(d) => write!(f, "Stall::For({d:?})"),
            Stall::Until(_) => write!(f, "Stall::Until(..)"),
        }
    }
}

impl Stall {
    /// Until `cond` holds of the flow.
    pub fn until(cond: impl Fn(&Flow) -> bool + Send + Sync + 'static) -> Stall {
        Stall::Until(std::sync::Arc::new(cond))
    }

    /// Hold the calling thread (the spool's) as this stall says.
    pub fn hold(&self, flow: &Flow) {
        match self {
            Stall::For(d) => crate::clock::sleep(*d),
            Stall::Until(cond) => {
                let t = Instant::now();
                while !cond(flow) && t.elapsed() < STALL_CAP {
                    crate::clock::sleep(Duration::from_millis(1));
                }
            }
        }
    }
}

impl Default for Flow {
    fn default() -> Flow {
        Flow::new(Shape::from_env())
    }
}

impl Flow {
    pub fn new(shape: Shape) -> Flow {
        Flow {
            budget: AtomicU64::new(shape.budget),
            shape,
            queued: AtomicU64::new(0),
            behind: AtomicU64::new(0),
            pending: AtomicU64::new(0),
            writing: AtomicU64::new(0),
            backlog_max: AtomicU64::new(0),
            held_max_us: AtomicU64::new(0),
            work_max_us: AtomicU64::new(0),
            work_hist: Default::default(),
            work_total_us: AtomicU64::new(0),
            split_us: AtomicU64::new(0),
            write_max_us: AtomicU64::new(0),
            hand_max_us: AtomicU64::new(0),
            dropped_bytes: AtomicU64::new(0),
            dropped_runs: AtomicU64::new(0),
            queued_n: AtomicU64::new(0),
            behind_n: AtomicU64::new(0),
            stall: std::sync::Mutex::new(None),
            disk_next: std::sync::Mutex::new(None),
        }
    }

    /// A write of `n` bytes to the spool's files held to a slow disk's pace (`Shape::disk_mbps`; nothing without):
    /// the calling thread sleeps until a disk of that rate would have written it, as a write to such a disk blocks.
    pub fn pace_disk(&self, n: usize) {
        if self.shape.disk_mbps <= 0.0 {
            return;
        }
        let now = Instant::now();
        let until = {
            let mut next = self.disk_next.lock().expect("disk");
            let from = next.filter(|t| *t > now).unwrap_or(now);
            let t = from + Duration::from_secs_f64(n as f64 / (self.shape.disk_mbps * 1e6));
            *next = Some(t);
            t
        };
        if until > now {
            crate::clock::sleep(until - now);
        }
    }

    /// The bytes received and not yet written out.
    pub fn backlog(&self) -> u64 {
        self.queued.load(Ordering::Relaxed)
            + self.behind.load(Ordering::Relaxed)
            + self.pending.load(Ordering::Relaxed)
            + self.writing.load(Ordering::Relaxed)
    }

    /// Whether `n` more bytes fit (a chunk always fits an empty backlog).
    pub fn room_for(&self, n: u64) -> bool {
        if self.shape.counts.0 > 0 {
            return self.queued_n.load(Ordering::Relaxed) < self.shape.counts.0;
        }
        let b = self.backlog();
        b == 0 || b.saturating_add(n) <= self.budget.load(Ordering::Relaxed)
    }

    /// Whether `n` more bytes handed to the spool would take the backlog past the budget less its `DROP_MARGIN`
    /// part (never in the first shape, whose reader waits instead, nor into an empty backlog): the reader drops them
    /// rather than hand them on (a loss on the host), and goes on reading.
    pub fn spool_full(&self, n: u64) -> bool {
        if self.shape.counts.0 > 0 {
            return false;
        }
        let b = self.backlog();
        let budget = self.budget.load(Ordering::Relaxed);
        b > 0 && b.saturating_add(n) > budget - budget / DROP_MARGIN
    }

    /// `n` bytes the reader dropped (`spool_full`).
    pub fn dropped(&self, n: u64) {
        self.dropped_bytes.fetch_add(n, Ordering::Relaxed);
        self.dropped_runs.fetch_add(1, Ordering::Relaxed);
    }

    /// Whether the spool takes another piece (always, but in the first shape).
    pub fn spool_room(&self) -> bool {
        self.shape.counts.1 == 0 || self.behind_n.load(Ordering::Relaxed) < self.shape.counts.1
    }

    /// A chunk into the transport's queue, and out of it.
    pub fn queue(&self, n: u64) {
        self.queued.fetch_add(n, Ordering::Relaxed);
        self.queued_n.fetch_add(1, Ordering::Relaxed);
        self.note_backlog();
    }
    pub fn unqueue(&self, n: u64) {
        self.queued.fetch_sub(n, Ordering::Relaxed);
        self.queued_n.fetch_sub(1, Ordering::Relaxed);
    }
    /// A piece handed to the spool, and taken by it.
    pub fn hand(&self, n: u64) {
        self.behind.fetch_add(n, Ordering::Relaxed);
        self.behind_n.fetch_add(1, Ordering::Relaxed);
        self.note_backlog();
    }
    pub fn taken(&self, n: u64) {
        self.behind.fetch_sub(n, Ordering::Relaxed);
        self.behind_n.fetch_sub(1, Ordering::Relaxed);
    }

    pub fn note_backlog(&self) {
        self.backlog_max.fetch_max(self.backlog(), Ordering::Relaxed);
    }

    /// `since` to now as the longest in `which`.
    pub fn longest(which: &AtomicU64, since: Instant) {
        which.fetch_max(since.elapsed().as_micros() as u64, Ordering::Relaxed);
    }

    /// One piece of the spool's work, from `since` to now: the longest, its span's count and the total.
    pub fn worked(&self, since: Instant) {
        let us = since.elapsed().as_micros() as u64;
        self.work_max_us.fetch_max(us, Ordering::Relaxed);
        self.work_total_us.fetch_add(us, Ordering::Relaxed);
        let k = WORK_SPANS.iter().position(|&e| us < e).unwrap_or(WORK_SPANS.len());
        self.work_hist[k].fetch_add(1, Ordering::Relaxed);
    }

    /// The counts for meta.probe.link (bytes and milliseconds).
    pub fn report(&self) -> serde_json::Value {
        let ms = |a: &AtomicU64| a.load(Ordering::Relaxed) as f64 / 1000.0;
        let mut out = serde_json::json!({
            "budget": self.budget.load(Ordering::Relaxed),
            "backlog_max": self.backlog_max.load(Ordering::Relaxed),
            "held_max_ms": ms(&self.held_max_us),
            "work_max_ms": ms(&self.work_max_us),
            "write_max_ms": ms(&self.write_max_us),
            "hand_max_ms": ms(&self.hand_max_us),
        });
        let total = self.work_total_us.load(Ordering::Relaxed);
        if total > 0 {
            out["work_total_ms"] = serde_json::json!(total as f64 / 1000.0);
            // "<0.1": the pieces under 0.1 ms, ..., ">=300": the rest
            let mut hist = serde_json::Map::new();
            for (k, a) in self.work_hist.iter().enumerate() {
                let n = a.load(Ordering::Relaxed);
                if n == 0 {
                    continue;
                }
                let key = match WORK_SPANS.get(k) {
                    Some(&e) => format!("<{}", e as f64 / 1000.0),
                    None => format!(">={}", WORK_SPANS[WORK_SPANS.len() - 1] as f64 / 1000.0),
                };
                hist.insert(key, serde_json::json!(n));
            }
            out["work_hist_ms"] = serde_json::Value::Object(hist);
        }
        let dropped = self.dropped_bytes.load(Ordering::Relaxed);
        if dropped > 0 {
            out["dropped_bytes"] = serde_json::json!(dropped);
            out["dropped_runs"] = serde_json::json!(self.dropped_runs.load(Ordering::Relaxed));
        }
        let split = self.split_us.load(Ordering::Relaxed);
        if split > 0 {
            out["split_ms"] = serde_json::json!(split as f64 / 1000.0);
        }
        if self.shape != Shape::default() {
            out["shape"] = serde_json::json!(format!("{:?}", self.shape));
        }
        out
    }
}

/// An item of `n` bytes to the reader: at once while the stream's backlog has room (whatever the reader and the spool
/// are doing); past its budget it waits there, `held` counting the times - false: stopped, or nobody reads. (A
/// device whose own buffer can wait uses `Flow::room_for` and keeps the item instead.)
pub fn deliver<T>(tx: &Sender<T>, item: T, n: u64, flow: &Flow, held: &AtomicU64, stop: &AtomicBool) -> bool {
    if !flow.room_for(n) {
        held.fetch_add(1, Ordering::Relaxed);
        let t = Instant::now();
        while !flow.room_for(n) {
            if stop.load(Ordering::SeqCst) {
                return false;
            }
            crate::clock::sleep(Duration::from_millis(1));
        }
        Flow::longest(&flow.held_max_us, t);
    }
    flow.queue(n);
    if tx.send(item).is_err() {
        flow.unqueue(n);
        return false;
    }
    true
}

/// The calling thread `n` nicer, below the threads that receive. Linux: a thread has its own nice value, `n` added
/// to it. macOS: the thread's QoS class to utility (the system's class for work a user does not wait on; a thread
/// has no nice value of its own there). Windows: the thread's priority one step below normal, two from n >= 10.
/// Elsewhere nothing.
pub fn nicer(n: i32) {
    if n <= 0 {
        return;
    }
    #[cfg(target_os = "linux")]
    {
        let now = rustix::process::getpriority_process(None).unwrap_or(0);
        let _ = rustix::process::setpriority_process(None, (now + n).min(19));
    }
    #[cfg(target_os = "macos")]
    {
        // SAFETY: sets the calling thread's own QoS class; no pointers
        let _ = unsafe { libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_UTILITY, 0) };
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL, THREAD_PRIORITY_LOWEST,
        };
        let p = if n >= 10 {
            THREAD_PRIORITY_LOWEST
        } else {
            THREAD_PRIORITY_BELOW_NORMAL
        };
        // SAFETY: the calling thread's pseudo handle
        let _ = unsafe { SetThreadPriority(GetCurrentThread(), p) };
    }
    // elsewhere (wasm, other systems): nothing to set
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    let _ = n;
}
