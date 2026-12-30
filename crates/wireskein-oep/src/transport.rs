//! The byte streams a probe is reached on (transports §1-§3): a TCP connection (a probe's TCP transport, the virtual
//! bench of oep-client-python) and the USB vendor bulk interface (class 0xFF, subclass 'O', protocol 'E').
//!
//! Each has a thread of its own taking what comes in, so a stream is taken while the caller is busy: the USB one keeps
//! many IN transfers queued in the kernel (oep-client-python's usb-async / UsbProcessStream: the probe ends a transfer
//! with a short packet, so a transfer holds one frame and the depth is how many frames the host can hold back), and
//! puts what came in on a queue the reader takes from. It does not wait for the reader, nor for what the reader hands
//! on (the spool), while the stream's backlog in bytes is within its budget (`flow`); past it the transfers are not
//! sent out again, the probe's own buffer fills and it drops whole frames, which the stream's positions show as a
//! loss (memory stays bounded whatever the host keeps up with).

use crate::flow::Flow;
use crate::msg::{Error, Result};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;
use wireskein_capture::clock::Instant;

/// The vendor bulk interface (transports §3).
pub const VENDOR_CLASS: u8 = 0xFF;
pub const VENDOR_SUBCLASS: u8 = 0x4F;
pub const VENDOR_PROTOCOL: u8 = 0x45;
/// The project's own USB VID:PID (1209:4F45, transports §3): only its CDC ports are taken for an OEP probe's.
pub const PROJECT_VID_PID: (u16, u16) = (0x1209, 0x4F45);
/// The UART bridge's boot speed (transports §4: 115200 8N1).
pub const BASE_BAUD: u32 = 115_200;
/// An IN transfer's size: a frame's most (the probe ends each transfer with a short packet).
pub const URB_SIZE: usize = 32 * 1024;
/// IN transfers kept queued: 480 x 32 KiB is 15 MiB of usbfs_memory_mb's default 16 (a submit refused leaves the depth
/// at what it took).
pub const DEPTH: usize = 480;
/// A SuperSpeed device's IN transfers: 256 KiB x 60, the same 15 MiB. Its probe (a CH32H417's, oep-probe-arduino
/// 26a16d0 on) fills each transfer, sending whole 1024-byte packets: at 32 KiB, 200 MB/s were about 6700 completions
/// a second and the kernel held none for 171-232 ms of each second. A High Speed probe (P4, P4X) ends each frame
/// with a short packet, so a transfer holds one frame: 32 KiB stays (oep-client-python's UsbAsyncStream.open).
pub const URB_SIZE_SS: usize = 256 * 1024;
pub const DEPTH_SS: usize = 60;

#[cfg(not(target_arch = "wasm32"))]
mod native;
#[cfg(not(target_arch = "wasm32"))]
pub use native::*;
#[cfg(not(target_arch = "wasm32"))]
pub use nusb::Speed;

/// A USB device's speed (nusb's, where there is nusb).
#[cfg(target_arch = "wasm32")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Speed {
    Low,
    Full,
    High,
    Super,
    SuperPlus,
}

/// The IN transfers' size and depth for a device by its speed (what `urbs_within` starts from).
pub fn urbs_for(speed: Option<Speed>) -> (usize, usize) {
    match speed {
        Some(Speed::Super | Speed::SuperPlus) => (URB_SIZE_SS, DEPTH_SS),
        _ => (URB_SIZE, DEPTH),
    }
}

/// Where Linux says how much usbfs may hold for every process's USB transfers together, in MiB (0: no limit).
pub const USBFS_LIMIT_PATH: &str = "/sys/module/usbcore/parameters/usbfs_memory_mb";
/// What the IN transfers leave of usbfs's limit: a quarter of it, 2 MiB at least (another process's transfers, a
/// probe opened beside this one) ...
pub const USBFS_SPARE_MIN: usize = 2 << 20;
/// ... and the OUT writes' (a command or a keepalive, its zero-length packet).
pub const OUT_ROOM: usize = 64 << 10;
/// A SuperSpeed device's transfers are halved (to `URB_SIZE_SS_MIN` at least) before their depth falls under this.
pub const DEPTH_SS_MIN: usize = 16;
pub const URB_SIZE_SS_MIN: usize = 32 << 10;

/// The IN transfers chosen for a device: their size and depth, and from what (meta.probe.link.usb).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UrbPlan {
    pub urb: usize,
    pub depth: usize,
    /// usbfs_memory_mb as read (None: not read - not Linux, or no such file)
    pub usbfs_limit_mb: Option<u64>,
    /// the bytes the IN transfers may hold within it (None: no limit to fit)
    pub budget: Option<usize>,
    pub why: &'static str,
}

/// usbfs_memory_mb (Linux; elsewhere, or not read, None).
pub fn usbfs_limit_mb() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        std::fs::read_to_string(USBFS_LIMIT_PATH).ok()?.trim().parse().ok()
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

/// The IN transfers for a device by its speed within usbfs's limit of `limit_mb` (rust plan notes §92). usbfs's
/// memory is the host's, shared by every process: the default 16 MiB held 60 x 256 KiB (15 MiB) and a keepalive's
/// write was refused (ENOMEM) part way through a stream. So the transfers take the limit less a quarter of it (2 MiB
/// at least) and the OUT writes' room: as many of `urbs_for`'s size as fit, never more bytes than it; a SuperSpeed
/// device's halved while fewer than `DEPTH_SS_MIN` would fit. Not read, or 0 (no limit): `urbs_for`'s.
pub fn urbs_within(speed: Option<Speed>, limit_mb: Option<u64>) -> UrbPlan {
    let (urb0, depth0) = urbs_for(speed);
    let plan = |urb, depth, budget, why| UrbPlan {
        urb,
        depth,
        usbfs_limit_mb: limit_mb,
        budget,
        why,
    };
    let limit = match limit_mb {
        None => return plan(urb0, depth0, None, "usbfs's limit not read: the default"),
        Some(0) => return plan(urb0, depth0, None, "usbfs has no limit: the default"),
        Some(mb) => (mb.min(1 << 20) as usize) << 20,
    };
    let spare = (limit / 4).max(USBFS_SPARE_MIN) + OUT_ROOM;
    let budget = limit.saturating_sub(spare);
    if urb0 * depth0 <= budget {
        return plan(urb0, depth0, Some(budget), "the default, within usbfs's limit");
    }
    let mut urb = urb0;
    if urb0 == URB_SIZE_SS {
        while budget / urb < DEPTH_SS_MIN && urb / 2 >= URB_SIZE_SS_MIN {
            urb /= 2;
        }
    }
    plan(urb, (budget / urb).max(1), Some(budget), "fitted to usbfs's limit")
}

/// The IN transfers for a device by its speed within this host's usbfs limit (`urbs_within`).
pub fn urbs_planned(speed: Option<Speed>) -> UrbPlan {
    urbs_within(speed, usbfs_limit_mb())
}

/// The first shape's bound on the queue to the caller, in chunks (§37; a bench compares it, `Flow::counts`).
pub const BACKLOG: usize = 4096;

/// The longest gaps between IN transfers kept with their time and what was queued (meta.probe.link.usb.gaps).
pub const GAPS_KEPT: usize = 5;

/// One gap between two IN transfers coming back, as the IN side saw it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GapNote {
    pub us: u64,
    /// where it ended: microseconds since the stream's first transfer, and the host's clock (Unix ms)
    pub at_us: u64,
    pub unix_ms: u64,
    /// the transfers that came back before it
    pub after: u64,
    /// the IN transfers queued in the kernel through it (after the one before it was sent again), and still queued
    /// when it ended (the one that ended it not counted)
    pub inflight_before: u64,
    pub inflight_after: u64,
}

/// What the IN side did (meta.probe.link's reader statistics).
#[derive(Debug, Default)]
pub struct Stats {
    pub bytes: AtomicU64,
    pub transfers: AtomicU64,
    /// the fewest transfers queued when one came back (near 0: the stream outran the host)
    pub inflight_min: AtomicU64,
    /// the longest between two completions, in microseconds - a stream's only, from its start to its stop and the
    /// rest taken after it (`stream_begins` / `stream_ends`: not the answers after it, a keepalive's while the record
    /// is put together; with no stream, every completion's)
    /// (the last gap, before the transfer that comes back last, is not among them: it is the stream's end, the
    /// probe stopped - `gap_tail_us`)
    pub gap_max_us: AtomicU64,
    /// where the longest gap ended: microseconds since the first completion, and the transfers that came back before
    /// it
    pub gap_max_at_us: AtomicU64,
    pub gap_max_after: AtomicU64,
    /// the gap before the transfer that came back last, in microseconds (the stream's end)
    pub gap_tail_us: AtomicU64,
    /// the longest gaps (`GAPS_KEPT`, longest first; the tail not among them)
    pub gaps: Mutex<Vec<GapNote>>,
    /// times a chunk was held back (the stream's backlog at its budget) until there was room
    pub held: AtomicU64,
    /// the stream's window of the gaps: 0 none yet, odd open, even closed
    pub window: AtomicU64,
    /// usbfs with no room (ENOMEM, its limit shared by the host's processes): IN transfers sent again, OUT writes
    /// tried again, the time waited for it, IN transfers given up (the depth one less each)
    pub no_room_in: AtomicU64,
    pub no_room_out: AtomicU64,
    pub no_room_wait_us: AtomicU64,
    pub no_room_given_up: AtomicU64,
    /// IN transfers refused at the start for another reason (the depth is what was taken)
    pub refused_at_start: AtomicU64,
    /// why the IN side ended by itself (its reader then sees the link closed)
    pub failed: Mutex<Option<String>>,
}

impl Stats {
    /// A stream starts: the gaps counted from here (each stream's own), until `stream_ends`.
    pub fn stream_begins(&self) {
        let w = self.window.load(Ordering::SeqCst);
        for a in [
            &self.gap_max_us,
            &self.gap_max_at_us,
            &self.gap_max_after,
            &self.gap_tail_us,
        ] {
            a.store(0, Ordering::Relaxed);
        }
        if let Ok(mut g) = self.gaps.lock() {
            g.clear();
        }
        self.window
            .store(if w % 2 == 1 { w + 2 } else { w + 1 }, Ordering::SeqCst);
    }

    /// The stream's last byte came: what comes back after it (answers, keepalives) is not a gap of the stream.
    pub fn stream_ends(&self) {
        let w = self.window.load(Ordering::SeqCst);
        if w % 2 == 1 {
            self.window.store(w + 1, Ordering::SeqCst);
        }
    }

    /// The longest gaps kept, longest first.
    pub fn gaps(&self) -> Vec<GapNote> {
        self.gaps.lock().map(|g| g.clone()).unwrap_or_default()
    }

    /// Why the IN side ended by itself, if it did.
    pub fn failed(&self) -> Option<String> {
        self.failed.lock().ok().and_then(|f| f.clone())
    }

    fn note_gap(&self, g: GapNote) {
        if g.us > self.gap_max_us.fetch_max(g.us, Ordering::Relaxed) {
            self.gap_max_at_us.store(g.at_us, Ordering::Relaxed);
            self.gap_max_after.store(g.after, Ordering::Relaxed);
        }
        if let Ok(mut top) = self.gaps.lock()
            && (top.len() < GAPS_KEPT || top.last().is_some_and(|l| g.us > l.us))
        {
            let at = top.partition_point(|x| x.us >= g.us);
            top.insert(at, g);
            top.truncate(GAPS_KEPT);
        }
    }
}

/// The host's clock now, in Unix ms.
pub(crate) fn unix_ms() -> u64 {
    wireskein_capture::clock::unix().as_millis() as u64
}

/// The IN side's count of the gaps between transfers coming back (a thread's own; `Stats` has what it found). A gap
/// is counted once a transfer has come back after it: the last one stays the tail. Within a stream's window only
/// once one was opened (`Stats::stream_begins`).
#[derive(Debug, Default)]
pub(crate) struct Gaps {
    window: u64,
    /// the last transfer back, and the transfers queued after it was sent again
    last: Option<(Instant, u64)>,
    first: Option<Instant>,
    came: u64,
    tail: Option<GapNote>,
}

impl Gaps {
    /// A transfer came back at `now` (`unix_ms` the host's clock), `inflight` others still queued.
    pub(crate) fn came(&mut self, stats: &Stats, now: Instant, unix_ms: u64, inflight: u64) {
        let w = stats.window.load(Ordering::SeqCst);
        if w != self.window {
            *self = Gaps {
                window: w,
                ..Gaps::default()
            };
        }
        if w != 0 && w.is_multiple_of(2) {
            // after the stream: nothing counted, its tail stays
            return;
        }
        if let Some(g) = self.tail.take() {
            stats.note_gap(g);
        }
        if let Some((t, before)) = self.last {
            let us = now.duration_since(t).as_micros() as u64;
            let at_us = now.duration_since(*self.first.get_or_insert(t)).as_micros() as u64;
            self.tail = Some(GapNote {
                us,
                at_us,
                unix_ms,
                after: self.came,
                inflight_before: before,
                inflight_after: inflight,
            });
            stats.gap_tail_us.store(us, Ordering::Relaxed);
        }
        self.first.get_or_insert(now);
        self.last = Some((now, inflight));
        self.came += 1;
    }

    /// The transfer that came back last was sent again: `inflight` queued now.
    pub(crate) fn sent(&mut self, inflight: u64) {
        if let Some(l) = self.last.as_mut() {
            l.1 = inflight;
        }
    }
}

/// What came in, in order, as the reader takes it (the bytes counted out of the stream's backlog).
pub struct Incoming {
    rx: Receiver<Vec<u8>>,
    flow: Arc<Flow>,
    /// whether what comes was counted in (a test's channel is not)
    counted: bool,
    /// how to wait for more where no thread brings it (a browser: `crate::browser`); back when something came, or
    /// sooner
    wait: Option<Waiter>,
    /// what comes is kept as this kind's (`wireskein_capture::talk`)
    noted: Option<&'static str>,
}

/// Waits at most this long for something to come in.
pub(crate) type Waiter = Box<dyn Fn(Duration) + Send>;

impl Incoming {
    fn took(&self, c: &[u8]) {
        if self.counted {
            self.flow.unqueue(c.len() as u64);
        }
        if let Some(of) = self.noted {
            wireskein_capture::talk::came(of, c);
        }
    }
    pub fn recv_timeout(&self, d: Duration) -> std::result::Result<Vec<u8>, RecvTimeoutError> {
        let r = match &self.wait {
            None => self.rx.recv_timeout(d),
            Some(wait) => {
                let end = Instant::now() + d;
                loop {
                    match self.rx.try_recv() {
                        Ok(c) => break Ok(c),
                        Err(TryRecvError::Disconnected) => break Err(RecvTimeoutError::Disconnected),
                        Err(TryRecvError::Empty) => {}
                    }
                    let left = end.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        break Err(RecvTimeoutError::Timeout);
                    }
                    wait(left);
                }
            }
        };
        if let Ok(c) = &r {
            self.took(c);
        }
        r
    }
    pub fn try_recv(&self) -> std::result::Result<Vec<u8>, TryRecvError> {
        let r = self.rx.try_recv();
        if let Ok(c) = &r {
            self.took(c);
        }
        r
    }
}

/// A chunk to the reader: at once while the stream's backlog has room (whatever the reader and the spool are doing);
/// past its budget it waits there - false: stopped, or nobody reads.
fn deliver(tx: &Sender<Vec<u8>>, chunk: Vec<u8>, flow: &Flow, stats: &Stats, stop: &AtomicBool) -> bool {
    let n = chunk.len() as u64;
    crate::flow::deliver(tx, chunk, n, flow, &stats.held, stop)
}

pub(crate) trait Sink: Send {
    fn send(&mut self, data: &[u8]) -> Result<()>;
}

/// One open stream: what came in (chunks, in order), how to write, and what reads it.
pub struct Transport {
    pub rx: Incoming,
    out: Box<dyn Sink>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    shutdown: Option<Box<dyn FnOnce() + Send>>,
    /// how it reads: "rust-usb-async" or "TcpStream" (meta.probe.link.reader)
    pub reader: &'static str,
    /// a stream that never loses a frame boundary (TCP)
    pub keeps_boundaries: bool,
    pub stats: Arc<Stats>,
    /// the stream's backlog, shared with what the reader hands on (the spool)
    pub flow: Arc<Flow>,
    /// the IN transfers queued (USB), and each one's size
    pub depth: usize,
    pub urb_size: usize,
    /// a serial port: its path, and how its line speed is set (the host side of port_speed)
    pub port_path: Option<String>,
    set_baud: Option<Box<dyn FnMut(u32) -> Result<()> + Send>>,
    /// a stream that hands whole frames only (HID: its reports' first): a resync reads nothing past
    pub whole_frames: bool,
    /// HID: reports found missing or broken
    pub report_losses: Option<Arc<AtomicU64>>,
    /// USB: how its IN transfers were chosen (`urbs_planned`)
    pub plan: Option<UrbPlan>,
    /// what it carries from the probe at most, bytes a second (None: not known; a serial port's is its baud's)
    pub bytes_per_s: Option<u64>,
}

/// What a probe's USB way in ("vendor", "hid", "cdc") carries from it, bytes a second, by the device's speed: what
/// was measured with the probes of oep-probe-arduino (its README's table; a CH32H417 on SuperSpeed 16 lines at 200
/// MS/s), or what the class gives (a HID report of 64 bytes, on low speed 8, each ms). An unknown speed: full
/// speed's, the slowest a probe with a USB peripheral has.
pub fn usb_bytes_per_s(way: &str, speed: Option<Speed>) -> u64 {
    use Speed as S;
    match (way, speed) {
        ("vendor", Some(S::Super | S::SuperPlus)) => 400_000_000,
        ("vendor", Some(S::High)) => 40_000_000,
        ("hid", Some(S::Super | S::SuperPlus | S::High)) => 1_000_000,
        ("hid", Some(S::Low)) => 8_000,
        ("hid", _) => 64_000,
        ("cdc", Some(S::Super | S::SuperPlus | S::High)) => 8_000_000,
        ("cdc", _) => 800_000,
        _ => 1_000_000,
    }
}
/// What a TCP connection is taken to carry (a 100 Mb/s network's; one over Wi-Fi less): not known by itself.
pub const TCP_BYTES_PER_S: u64 = 10_000_000;

impl Transport {
    /// A stream from its parts: what comes in (counted in `flow`), how to write, what stops its reader.
    pub(crate) fn with_parts(
        rx: Receiver<Vec<u8>>,
        flow: Arc<Flow>,
        out: Box<dyn Sink>,
        stop: Arc<AtomicBool>,
        thread: Option<JoinHandle<()>>,
        reader: &'static str,
        stats: Arc<Stats>,
    ) -> Transport {
        Transport {
            rx: Incoming {
                rx,
                flow: flow.clone(),
                counted: true,
                wait: None,
                noted: None,
            },
            flow,
            out,
            stop,
            thread,
            shutdown: None,
            reader,
            keeps_boundaries: false,
            stats,
            depth: 0,
            urb_size: 0,
            port_path: None,
            set_baud: None,
            whole_frames: false,
            report_losses: None,
            plan: None,
            bytes_per_s: None,
        }
    }

    /// What comes in waited for by `wait` (a browser: no thread brings it).
    pub(crate) fn waiting(mut self, wait: Waiter) -> Transport {
        self.rx.wait = Some(wait);
        self
    }

    /// `f` called once the stream is let go, before what is left of it is dropped.
    pub(crate) fn closing(mut self, f: impl FnOnce() + Send + 'static) -> Transport {
        self.shutdown = Some(Box::new(f));
        self
    }

    /// What goes and comes on it kept as `of`'s (`wireskein_capture::talk`).
    pub fn noted(mut self, of: &'static str) -> Transport {
        self.rx.noted = Some(of);
        self
    }

    pub fn write(&mut self, data: &[u8]) -> Result<()> {
        if let Some(of) = self.rx.noted {
            wireskein_capture::talk::sent(of, data);
        }
        self.out.send(data)
    }

    /// A serial port's host side to `baud` (what was read so far is the caller's to drop).
    pub fn set_baud(&mut self, baud: u32) -> Result<()> {
        match self.set_baud.as_mut() {
            Some(f) => f(baud),
            None => Err(Error::Value("not a serial port".into())),
        }
    }
}

impl Drop for Transport {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(f) = self.shutdown.take() {
            f();
        }
        // the reader may wait to hand a chunk over: empty the queue so it sees the stop
        while self.rx.try_recv().is_ok() {}
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

struct NullSink;

impl Sink for NullSink {
    fn send(&mut self, _: &[u8]) -> Result<()> {
        Ok(())
    }
}

impl Transport {
    /// A stream that only brings what `rx` gives (writes go nowhere): for a test of what reads it.
    pub fn from_rx(rx: Receiver<Vec<u8>>) -> Transport {
        let flow = Arc::new(Flow::default());
        Transport {
            rx: Incoming {
                rx,
                flow: flow.clone(),
                counted: false,
                wait: None,
                noted: None,
            },
            flow,
            out: Box::new(NullSink),
            stop: Arc::new(AtomicBool::new(false)),
            thread: None,
            shutdown: None,
            reader: "test",
            keeps_boundaries: false,
            stats: Arc::new(Stats::default()),
            depth: 0,
            urb_size: 0,
            port_path: None,
            set_baud: None,
            whole_frames: false,
            report_losses: None,
            plan: None,
            bytes_per_s: None,
        }
    }

    /// A stream whose IN side takes what `kernel` gives as the USB one takes its transfers back (a test's or a bench's
    /// probe: what it cannot put in `kernel` it drops), counted in `flow`; writes go nowhere.
    pub fn in_side_of(kernel: Receiver<Vec<u8>>, flow: Arc<Flow>) -> Transport {
        let (tx, rx) = channel::<Vec<u8>>();
        let stop = Arc::new(AtomicBool::new(false));
        let stats = Arc::new(Stats::default());
        let (st, stats2, flow2) = (stop.clone(), stats.clone(), flow.clone());
        let thread = std::thread::Builder::new()
            .name("oep-test-in".into())
            .spawn(move || {
                let mut last: Option<Instant> = None;
                while !st.load(Ordering::SeqCst) {
                    let c = match kernel.recv_timeout(Duration::from_millis(100)) {
                        Ok(c) => c,
                        Err(RecvTimeoutError::Timeout) => continue,
                        Err(RecvTimeoutError::Disconnected) => break,
                    };
                    let now = Instant::now();
                    if let Some(t) = last {
                        stats2
                            .gap_max_us
                            .fetch_max(now.duration_since(t).as_micros() as u64, Ordering::Relaxed);
                    }
                    last = Some(now);
                    stats2.bytes.fetch_add(c.len() as u64, Ordering::Relaxed);
                    stats2.transfers.fetch_add(1, Ordering::Relaxed);
                    if !deliver(&tx, c, &flow2, &stats2, &st) {
                        break;
                    }
                }
            })
            .expect("a thread");
        Transport {
            rx: Incoming {
                rx,
                flow: flow.clone(),
                counted: true,
                wait: None,
                noted: None,
            },
            flow,
            out: Box::new(NullSink),
            stop,
            thread: Some(thread),
            shutdown: None,
            reader: "test",
            keeps_boundaries: false,
            stats,
            depth: 0,
            urb_size: 0,
            port_path: None,
            set_baud: None,
            whole_frames: false,
            report_losses: None,
            plan: None,
            bytes_per_s: None,
        }
    }

    /// A stream whose writes go to `answer` and whose reads are what it gives back (a scripted probe for tests);
    /// `keeps_boundaries` as TCP's.
    pub fn scripted<F: FnMut(&[u8]) -> Vec<Vec<u8>> + Send + 'static>(answer: F, keeps_boundaries: bool) -> Transport {
        let (tx, rx) = channel::<Vec<u8>>();
        let flow = Arc::new(Flow::default());
        Transport {
            rx: Incoming {
                rx,
                flow: flow.clone(),
                counted: false,
                wait: None,
                noted: None,
            },
            flow,
            out: Box::new(ScriptSink { answer, tx }),
            stop: Arc::new(AtomicBool::new(false)),
            thread: None,
            shutdown: None,
            reader: "test",
            keeps_boundaries,
            stats: Arc::new(Stats::default()),
            depth: 0,
            urb_size: 0,
            port_path: None,
            set_baud: None,
            whole_frames: false,
            report_losses: None,
            plan: None,
            bytes_per_s: None,
        }
    }
}

/// A stand-in probe for tests: each write handed to `answer`, whose chunks come back as what was read.
struct ScriptSink<F: FnMut(&[u8]) -> Vec<Vec<u8>> + Send> {
    answer: F,
    tx: Sender<Vec<u8>>,
}

impl<F: FnMut(&[u8]) -> Vec<Vec<u8>> + Send> Sink for ScriptSink<F> {
    fn send(&mut self, data: &[u8]) -> Result<()> {
        for c in (self.answer)(data) {
            self.tx
                .send(c)
                .map_err(|_| Error::Io("the scripted probe's reader went".into()))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod urbs {
    use super::*;

    #[test]
    fn a_superspeed_device_takes_fewer_larger_transfers_of_the_same_bytes() {
        assert_eq!(urbs_for(Some(nusb::Speed::Super)), (256 * 1024, 60));
        assert_eq!(urbs_for(Some(nusb::Speed::SuperPlus)), (256 * 1024, 60));
        assert_eq!(urbs_for(Some(nusb::Speed::High)), (32 * 1024, 480));
        assert_eq!(urbs_for(None), (URB_SIZE, DEPTH));
        assert_eq!(URB_SIZE_SS * DEPTH_SS, URB_SIZE * DEPTH);
    }

    const SS: Option<nusb::Speed> = Some(nusb::Speed::Super);
    const HS: Option<nusb::Speed> = Some(nusb::Speed::High);

    #[test]
    fn the_transfers_fit_usbfs_s_limit_with_room_left() {
        // not read (not Linux) or no limit: as before
        for l in [None, Some(0)] {
            let p = urbs_within(SS, l);
            assert_eq!((p.urb, p.depth, p.budget), (URB_SIZE_SS, DEPTH_SS, None), "{p:?}");
            assert_eq!(p.usbfs_limit_mb, l);
        }
        // the default 16 MiB: 16 - 4 - 1/16 MiB for the IN transfers, the same size, fewer
        let p = urbs_within(SS, Some(16));
        assert_eq!(p.budget, Some((16 << 20) - (4 << 20) - (64 << 10)));
        assert_eq!((p.urb, p.depth), (256 << 10, 47), "{p:?}");
        assert_eq!(p.why, "fitted to usbfs's limit");
        let p = urbs_within(HS, Some(16));
        assert_eq!((p.urb, p.depth), (32 << 10, 382), "{p:?}");
        // a small limit: a SuperSpeed device's transfers halved to keep 16 queued; a High Speed one's stay a frame
        let p = urbs_within(SS, Some(4));
        assert_eq!((p.urb, p.depth), (64 << 10, 31), "{p:?}");
        let p = urbs_within(HS, Some(4));
        assert_eq!((p.urb, p.depth), (32 << 10, 62), "{p:?}");
        // nothing left: one transfer still
        let p = urbs_within(SS, Some(1));
        assert_eq!((p.urb, p.depth), (URB_SIZE_SS_MIN, 1), "{p:?}");
        // room enough: never more than before
        for l in [64, 1000, u64::MAX] {
            let p = urbs_within(SS, Some(l));
            assert_eq!((p.urb, p.depth), (URB_SIZE_SS, DEPTH_SS), "{p:?}");
            assert_eq!(p.why, "the default, within usbfs's limit");
        }
        for mb in 2..=64u64 {
            for sp in [SS, HS] {
                let p = urbs_within(sp, Some(mb));
                let b = p.budget.unwrap();
                assert!(p.urb * p.depth <= b.max(p.urb), "{mb} {p:?}");
                assert!(p.urb * p.depth <= URB_SIZE * DEPTH, "{mb} {p:?}");
                assert!(b + (mb as usize * 1024 * 1024) / 4 <= (mb as usize) << 20, "{mb} {p:?}");
            }
        }
    }
}
