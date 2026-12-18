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
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// The vendor bulk interface (transports §3).
pub const VENDOR_CLASS: u8 = 0xFF;
pub const VENDOR_SUBCLASS: u8 = 0x4F;
pub const VENDOR_PROTOCOL: u8 = 0x45;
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

/// The IN transfers' size and depth for a device by its speed.
pub fn urbs_for(speed: Option<nusb::Speed>) -> (usize, usize) {
    match speed {
        Some(nusb::Speed::Super | nusb::Speed::SuperPlus) => (URB_SIZE_SS, DEPTH_SS),
        _ => (URB_SIZE, DEPTH),
    }
}

/// The first shape's bound on the queue to the caller, in chunks (§37; a bench compares it, `Flow::counts`).
pub const BACKLOG: usize = 4096;

/// What the IN side did (meta.probe.link's reader statistics).
#[derive(Debug, Default)]
pub struct Stats {
    pub bytes: AtomicU64,
    pub transfers: AtomicU64,
    /// the fewest transfers queued when one came back (near 0: the stream outran the host)
    pub inflight_min: AtomicU64,
    /// the longest between two completions, in microseconds
    /// (the last gap, before the transfer that comes back last, is not among them: it is the stream's end, the
    /// probe stopped - `gap_tail_us`)
    pub gap_max_us: AtomicU64,
    /// where the longest gap ended: microseconds since the first completion, and the transfers that came back before
    /// it
    pub gap_max_at_us: AtomicU64,
    pub gap_max_after: AtomicU64,
    /// the gap before the transfer that came back last, in microseconds (the stream's end)
    pub gap_tail_us: AtomicU64,
    /// times a chunk was held back (the stream's backlog at its budget) until there was room
    pub held: AtomicU64,
}

/// What came in, in order, as the reader takes it (the bytes counted out of the stream's backlog).
pub struct Incoming {
    rx: Receiver<Vec<u8>>,
    flow: Arc<Flow>,
    /// whether what comes was counted in (a test's channel is not)
    counted: bool,
}

impl Incoming {
    fn took(&self, c: &[u8]) {
        if self.counted {
            self.flow.unqueue(c.len() as u64);
        }
    }
    pub fn recv_timeout(&self, d: Duration) -> std::result::Result<Vec<u8>, RecvTimeoutError> {
        let r = self.rx.recv_timeout(d);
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
}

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
        }
    }

    pub fn write(&mut self, data: &[u8]) -> Result<()> {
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

// ---------------- TCP ----------------

struct TcpSink(TcpStream);

impl Sink for TcpSink {
    fn send(&mut self, data: &[u8]) -> Result<()> {
        self.0.write_all(data).map_err(Error::from)
    }
}

/// A TCP connection to HOST:PORT (length-prefixed frames, transports §1).
pub fn open_tcp(host: &str, port: u16) -> Result<Transport> {
    use std::net::ToSocketAddrs;
    let addr = (host, port)
        .to_socket_addrs()
        .map_err(|e| Error::NotFound(format!("tcp://{host}:{port}: {e}")))?
        .next()
        .ok_or_else(|| Error::NotFound(format!("tcp://{host}:{port}: no address")))?;
    let s = TcpStream::connect_timeout(&addr, Duration::from_secs(3))
        .map_err(|e| Error::Io(format!("tcp://{host}:{port}: {e}")))?;
    let _ = s.set_nodelay(true);
    let mut r = s.try_clone()?;
    let closer = s.try_clone()?;
    let (tx, rx) = channel::<Vec<u8>>();
    let stop = Arc::new(AtomicBool::new(false));
    let stats = Arc::new(Stats::default());
    let flow = Arc::new(Flow::default());
    let (st, stats2, flow2) = (stop.clone(), stats.clone(), flow.clone());
    let thread = std::thread::Builder::new().name("oep-tcp-in".into()).spawn(move || {
        let mut buf = vec![0u8; 64 * 1024];
        while !st.load(Ordering::SeqCst) {
            match r.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    stats2.bytes.fetch_add(n as u64, Ordering::Relaxed);
                    if !deliver(&tx, buf[..n].to_vec(), &flow2, &stats2, &st) {
                        break;
                    }
                }
            }
        }
    })?;
    Ok(Transport {
        rx: Incoming {
            rx,
            flow: flow.clone(),
            counted: true,
        },
        flow,
        out: Box::new(TcpSink(s)),
        stop,
        thread: Some(thread),
        shutdown: Some(Box::new(move || {
            let _ = closer.shutdown(std::net::Shutdown::Both);
        })),
        reader: "TcpStream",
        keeps_boundaries: true,
        stats,
        depth: 0,
        urb_size: 0,
        port_path: None,
        set_baud: None,
        whole_frames: false,
        report_losses: None,
    })
}

// ---------------- USB vendor bulk ----------------

use nusb::MaybeFuture;
use nusb::transfer::{Buffer, Bulk, In, Out};

struct UsbSink {
    ep: Mutex<nusb::Endpoint<Bulk, Out>>,
}

impl Sink for UsbSink {
    fn send(&mut self, data: &[u8]) -> Result<()> {
        let mut ep = self.ep.lock().map_err(|_| Error::Io("the USB OUT endpoint".into()))?;
        let packet = ep.max_packet_size();
        let c = ep.transfer_blocking(Buffer::from(data.to_vec()), Duration::from_secs(2));
        c.status.map_err(|e| Error::Io(format!("USB write: {e}")))?;
        if !data.is_empty() && data.len().is_multiple_of(packet) {
            // a zero-length packet ends the transfer (transports §1)
            let c = ep.transfer_blocking(Buffer::new(0), Duration::from_secs(2));
            c.status.map_err(|e| Error::Io(format!("USB write: {e}")))?;
        }
        Ok(())
    }
}

/// A USB device by its serial number (= the probe's unit_id, transports §3), whatever its VID:PID: (vid, pid).
pub fn find_usb(unit_id: &str) -> Result<nusb::DeviceInfo> {
    let want = unit_id.to_ascii_lowercase();
    let list = nusb::list_devices()
        .wait()
        .map_err(|e| Error::Io(format!("USB devices: {e}")))?;
    for d in list {
        if d.serial_number().map(|s| s.to_ascii_lowercase()) == Some(want.clone()) {
            return Ok(d);
        }
    }
    Err(Error::NotFound(format!(
        "no USB device with serial number (unit id) {unit_id}"
    )))
}

/// The probe's vendor bulk interface opened, `depth` IN transfers of `urb` bytes queued on a thread of their own.
pub fn open_usb(info: &nusb::DeviceInfo, urb: usize, depth: usize) -> Result<Transport> {
    let intf = info
        .interfaces()
        .find(|i| (i.class(), i.subclass(), i.protocol()) == (VENDOR_CLASS, VENDOR_SUBCLASS, VENDOR_PROTOCOL))
        .map(|i| i.interface_number())
        .ok_or_else(|| {
            Error::NotFound("no OEP vendor interface (class 0xFF, subclass 0x4F, protocol 0x45) on the device".into())
        })?;
    let dev = info.open().wait().map_err(|e| Error::Io(format!("USB open: {e}")))?;
    let iface = dev
        .claim_interface(intf)
        .wait()
        .map_err(|e| Error::Io(format!("USB interface {intf}: {e}")))?;
    let desc = iface
        .descriptor()
        .ok_or_else(|| Error::Io("USB interface: no descriptor".into()))?;
    let (mut ep_in, mut ep_out) = (None, None);
    for e in desc.endpoints() {
        if e.transfer_type() != nusb::descriptors::TransferType::Bulk {
            continue;
        }
        if e.address() & 0x80 != 0 {
            ep_in.get_or_insert(e.address());
        } else {
            ep_out.get_or_insert(e.address());
        }
    }
    let (Some(ain), Some(aout)) = (ep_in, ep_out) else {
        return Err(Error::NotFound(
            "the OEP vendor interface has no bulk IN / OUT pair".into(),
        ));
    };
    let mut rd = iface
        .endpoint::<Bulk, In>(ain)
        .map_err(|e| Error::Io(format!("USB IN endpoint: {e}")))?;
    let wr = iface
        .endpoint::<Bulk, Out>(aout)
        .map_err(|e| Error::Io(format!("USB OUT endpoint: {e}")))?;
    let packet = rd.max_packet_size().max(1);
    let urb = urb.div_ceil(packet) * packet;
    for _ in 0..depth {
        let b = rd.allocate(urb);
        rd.submit(b);
    }
    let (tx, rx) = channel::<Vec<u8>>();
    let stop = Arc::new(AtomicBool::new(false));
    let stats = Arc::new(Stats::default());
    let flow = Arc::new(Flow::default());
    stats.inflight_min.store(depth as u64, Ordering::Relaxed);
    let (st, stats2, flow2) = (stop.clone(), stats.clone(), flow.clone());
    let thread = std::thread::Builder::new()
        .name("oep-usb-in".into())
        .spawn(move || usb_in(rd, tx, st, stats2, flow2, urb))?;
    Ok(Transport {
        rx: Incoming {
            rx,
            flow: flow.clone(),
            counted: true,
        },
        flow,
        out: Box::new(UsbSink { ep: Mutex::new(wr) }),
        stop,
        thread: Some(thread),
        shutdown: None,
        reader: "rust-usb-async",
        keeps_boundaries: false,
        stats,
        depth,
        urb_size: urb,
        port_path: None,
        set_baud: None,
        whole_frames: false,
        report_losses: None,
    })
}

/// The IN thread: every transfer that comes back is copied out and sent out again at once, unless the stream's
/// backlog is at its budget - then it waits there (the kernel takes no more into it meanwhile; the others stay
/// queued).
fn usb_in(
    mut ep: nusb::Endpoint<Bulk, In>,
    tx: Sender<Vec<u8>>,
    stop: Arc<AtomicBool>,
    stats: Arc<Stats>,
    flow: Arc<Flow>,
    urb: usize,
) {
    let mut last: Option<std::time::Instant> = None;
    let mut first: Option<std::time::Instant> = None;
    let mut came = 0u64;
    let mut tail: Option<(u64, u64, u64)> = None;
    let mut failed_at_start = 0usize;
    let mut got_any = false;
    while !stop.load(Ordering::SeqCst) && ep.pending() > 0 {
        let Some(c) = ep.wait_next_complete(Duration::from_millis(100)) else {
            continue;
        };
        let now = std::time::Instant::now();
        // a gap is counted once a transfer has come back after it: the last one stays the tail
        if let Some((us, at, after)) = tail.take()
            && us > stats.gap_max_us.fetch_max(us, Ordering::Relaxed)
        {
            stats.gap_max_at_us.store(at, Ordering::Relaxed);
            stats.gap_max_after.store(after, Ordering::Relaxed);
        }
        if let Some(t) = last {
            let us = now.duration_since(t).as_micros() as u64;
            let at = now.duration_since(*first.get_or_insert(t)).as_micros() as u64;
            tail = Some((us, at, came));
            stats.gap_tail_us.store(us, Ordering::Relaxed);
        }
        first.get_or_insert(now);
        last = Some(now);
        came += 1;
        stats.inflight_min.fetch_min(ep.pending() as u64, Ordering::Relaxed);
        match c.status {
            Ok(()) => {
                got_any = true;
                let n = c.actual_len.min(c.buffer.len());
                if n > 0 {
                    stats.bytes.fetch_add(n as u64, Ordering::Relaxed);
                    stats.transfers.fetch_add(1, Ordering::Relaxed);
                    if !deliver(&tx, c.buffer[..n].to_vec(), &flow, &stats, &stop) {
                        return;
                    }
                }
                let mut b = c.buffer;
                b.clear();
                b.set_requested_len(urb);
                ep.submit(b);
            }
            Err(nusb::transfer::TransferError::Cancelled) => {}
            Err(_) if !got_any => {
                // a submit usbfs refused (its memory): the depth is what it took, unless none was taken
                failed_at_start += 1;
            }
            Err(_) => {
                std::thread::sleep(Duration::from_millis(10));
                let mut b = c.buffer;
                b.clear();
                b.set_requested_len(urb);
                ep.submit(b);
            }
        }
    }
    let _ = failed_at_start;
    ep.cancel_all();
    while ep.pending() > 0 {
        if ep.wait_next_complete(Duration::from_secs(1)).is_none() {
            break;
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

// ---------------- a USB device's CDC port ----------------

/// The project's own USB VID:PID (1209:4F45, transports §3): only its CDC ports are taken for an OEP probe's.
pub const PROJECT_VID_PID: (u16, u16) = (0x1209, 0x4F45);

/// The serial ports (CDC) of the USB device whose serial number is `unit_id`, on the project's VID:PID, as paths
/// (/dev/ttyACM0): Linux's sysfs under `root` (/sys normally; `cdc_ports` finds them on each system).
pub fn cdc_ports_in(root: &std::path::Path, unit_id: &str) -> Vec<String> {
    let mut out = vec![];
    let Ok(dir) = std::fs::read_dir(root.join("class/tty")) else {
        return out;
    };
    let read = |p: &std::path::Path| std::fs::read_to_string(p).ok().map(|s| s.trim().to_string());
    let mut names: Vec<String> = dir
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .collect();
    names.sort();
    for name in names {
        // device -> the USB interface; its parent the device with serial, idVendor, idProduct
        let Ok(intf) = std::fs::canonicalize(root.join("class/tty").join(&name).join("device")) else {
            continue;
        };
        let Some(dev) = intf.parent() else { continue };
        let (Some(serial), Some(vid), Some(pid)) = (
            read(&dev.join("serial")),
            read(&dev.join("idVendor")),
            read(&dev.join("idProduct")),
        ) else {
            continue;
        };
        let (Ok(v), Ok(p)) = (u16::from_str_radix(&vid, 16), u16::from_str_radix(&pid, 16)) else {
            continue;
        };
        if is_the_probe(v, p, &serial, unit_id) {
            out.push(format!("/dev/{name}"));
        }
    }
    out
}

/// The serial ports of the probe with USB serial `unit_id` (its CDC functions), in order: on Linux by sysfs
/// (/dev/ttyACMn), on macOS by IOKit (each IOSerialBSDClient's callout device, /dev/cu.usbmodem..., under the USB
/// device), on Windows by the configuration manager (the PortName of the device's functions, COMn).
pub fn cdc_ports(unit_id: &str) -> Vec<String> {
    #[cfg(target_os = "linux")]
    return cdc_ports_in(std::path::Path::new("/sys"), unit_id);
    #[cfg(target_os = "macos")]
    return mac::cdc_ports(unit_id);
    #[cfg(windows)]
    return win::cdc_ports(unit_id);
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        let _ = unit_id;
        vec![]
    }
}

/// Whether a USB device of `vid`:`pid` with serial `serial` is the probe `unit_id` (the serial's case aside).
pub fn is_the_probe(vid: u16, pid: u16, serial: &str, unit_id: &str) -> bool {
    (vid, pid) == PROJECT_VID_PID && serial.eq_ignore_ascii_case(unit_id)
}

/// Windows: the device instance id of the probe `unit_id` as a whole (USB\VID_1209&PID_4F45\<serial>).
pub fn windows_instance_id(unit_id: &str) -> String {
    let (v, p) = PROJECT_VID_PID;
    format!("USB\\VID_{v:04X}&PID_{p:04X}\\{}", unit_id.to_ascii_uppercase())
}

/// Windows: a COM port's name as CreateFile opens it (COM10 and up need the device namespace, `\\.\COM10`; a
/// path already in a namespace, or anything not COMn, as given).
pub fn windows_device_path(path: &str) -> String {
    let is_com =
        path.len() > 3 && path[..3].eq_ignore_ascii_case("COM") && path[3..].bytes().all(|b| b.is_ascii_digit());
    if is_com {
        format!("\\\\.\\{}", path.to_ascii_uppercase())
    } else {
        path.to_string()
    }
}

/// Ports in order: COM2 before COM10, the rest by name.
pub fn port_order(a: &str, b: &str) -> std::cmp::Ordering {
    let num = |s: &str| {
        s.get(..3)
            .filter(|p| p.eq_ignore_ascii_case("COM"))
            .and_then(|_| s[3..].parse::<u32>().ok())
    };
    match (num(a), num(b)) {
        (Some(x), Some(y)) => x.cmp(&y),
        _ => a.cmp(b),
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use core_foundation::base::{CFType, TCFType, kCFAllocatorDefault};
    use core_foundation::number::CFNumber;
    use core_foundation::string::CFString;
    use io_kit_sys::types::{io_iterator_t, io_object_t};
    use io_kit_sys::*;

    const SERVICE_PLANE: &std::ffi::CStr = c"IOService";
    /// kIORegistryIterateRecursively | kIORegistryIterateParents
    const UP: u32 = 0x1 | 0x2;

    /// `key` of `entry` (`up`: of it or the nearest entry above it that has it).
    fn prop(entry: io_object_t, key: &str, up: bool) -> Option<CFType> {
        let k = CFString::new(key);
        // SAFETY: entry is a live registry entry; k a CFString; the result is ours (create rule) or null
        let r = unsafe {
            if up {
                IORegistryEntrySearchCFProperty(
                    entry,
                    SERVICE_PLANE.as_ptr(),
                    k.as_concrete_TypeRef(),
                    kCFAllocatorDefault,
                    UP,
                )
            } else {
                IORegistryEntryCreateCFProperty(entry, k.as_concrete_TypeRef(), kCFAllocatorDefault, 0)
            }
        };
        // SAFETY: a +1 reference from a Create/Search call
        (!r.is_null()).then(|| unsafe { CFType::wrap_under_create_rule(r) })
    }

    fn text(v: Option<CFType>) -> Option<String> {
        v?.downcast::<CFString>().map(|s| s.to_string())
    }

    fn number(v: Option<CFType>) -> Option<u16> {
        v?.downcast::<CFNumber>()?.to_i64().and_then(|n| u16::try_from(n).ok())
    }

    pub fn cdc_ports(unit_id: &str) -> Vec<String> {
        let mut out = vec![];
        // SAFETY: IOServiceMatching's dictionary is consumed by IOServiceGetMatchingServices; every object taken from
        // the iterator, and the iterator, released
        unsafe {
            let matching = IOServiceMatching(c"IOSerialBSDClient".as_ptr());
            if matching.is_null() {
                return out;
            }
            let mut iter: io_iterator_t = 0;
            // 0: the default main port (kIOMainPortDefault)
            if IOServiceGetMatchingServices(0, matching as _, &mut iter) != 0 {
                return out;
            }
            loop {
                let s = IOIteratorNext(iter);
                if s == 0 {
                    break;
                }
                let path = text(prop(s, "IOCalloutDevice", false));
                let serial = text(prop(s, "USB Serial Number", true));
                let vid = number(prop(s, "idVendor", true));
                let pid = number(prop(s, "idProduct", true));
                IOObjectRelease(s);
                if let (Some(path), Some(serial), Some(v), Some(p)) = (path, serial, vid, pid)
                    && super::is_the_probe(v, p, &serial, unit_id)
                {
                    out.push(path);
                }
            }
            IOObjectRelease(iter);
        }
        out.sort();
        out
    }
}

#[cfg(windows)]
mod win {
    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
        CM_Get_Child, CM_Get_Sibling, CM_LOCATE_DEVNODE_NORMAL, CM_Locate_DevNodeW, CM_Open_DevNode_Key,
        CM_REGISTRY_HARDWARE, CR_SUCCESS, RegDisposition_OpenExisting,
    };
    use windows_sys::Win32::System::Registry::{HKEY, KEY_READ, REG_SZ, RegCloseKey, RegQueryValueExW};

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// A device node's PortName (a serial port's COMn), from its hardware key ("Device Parameters").
    fn port_name(dev: u32) -> Option<String> {
        let mut key: HKEY = std::ptr::null_mut();
        // SAFETY: key filled by the call and closed below; the value read into a buffer of the size given
        unsafe {
            if CM_Open_DevNode_Key(
                dev,
                KEY_READ,
                0,
                RegDisposition_OpenExisting,
                &mut key,
                CM_REGISTRY_HARDWARE,
            ) != CR_SUCCESS
            {
                return None;
            }
            let name = wide("PortName");
            let mut buf = [0u16; 64];
            let mut size = std::mem::size_of_val(&buf) as u32;
            let mut kind = 0u32;
            let r = RegQueryValueExW(
                key,
                name.as_ptr(),
                std::ptr::null(),
                &mut kind,
                buf.as_mut_ptr() as *mut u8,
                &mut size,
            );
            RegCloseKey(key);
            if r != 0 || kind != REG_SZ {
                return None;
            }
            let n = (size as usize / 2).min(buf.len());
            let s = String::from_utf16_lossy(&buf[..n]);
            let s = s.trim_end_matches('\0').to_string();
            (!s.is_empty()).then_some(s)
        }
    }

    /// The probe's device node (present only), and its functions' (usbccgp's children: a CDC function's serial
    /// port is one of them, or the device itself when it has one function).
    pub fn cdc_ports(unit_id: &str) -> Vec<String> {
        let id = wide(&super::windows_instance_id(unit_id));
        let mut dev = 0u32;
        let mut out = vec![];
        // SAFETY: id is NUL-terminated; each call fills a u32 it is given
        unsafe {
            if CM_Locate_DevNodeW(&mut dev, id.as_ptr(), CM_LOCATE_DEVNODE_NORMAL) != CR_SUCCESS {
                return out;
            }
            out.extend(port_name(dev));
            let mut child = 0u32;
            let mut ok = CM_Get_Child(&mut child, dev, 0) == CR_SUCCESS;
            while ok {
                out.extend(port_name(child));
                let mut next = 0u32;
                ok = CM_Get_Sibling(&mut next, child, 0) == CR_SUCCESS;
                child = next;
            }
        }
        out.sort_by(|a, b| super::port_order(a, b));
        out.dedup();
        out
    }
}

// ---------------- a serial port (transports §4) ----------------

/// The UART bridge's boot speed (transports §4: 115200 8N1).
pub const BASE_BAUD: u32 = 115_200;

#[cfg(unix)]
fn termios_at(f: &std::fs::File, baud: u32) -> Result<()> {
    use rustix::termios::{self, ControlModes, OptionalActions, SpecialCodeIndex};
    let mut t = termios::tcgetattr(f).map_err(|e| Error::Io(format!("serial port: {e}")))?;
    t.make_raw();
    t.control_modes |= ControlModes::CLOCAL | ControlModes::CREAD;
    t.control_modes -= ControlModes::CRTSCTS | ControlModes::CSTOPB | ControlModes::PARENB;
    t.special_codes[SpecialCodeIndex::VMIN] = 0;
    t.special_codes[SpecialCodeIndex::VTIME] = 1; // a read returns after 100 ms with nothing
    let mut plain = t.clone();
    let set = plain
        .set_speed(baud)
        .and_then(|_| termios::tcsetattr(f, OptionalActions::Now, &plain));
    #[cfg(target_os = "macos")]
    let set = set.or_else(|e| mac_speed(f, t, baud).map_err(|_| e));
    set.map_err(|e| Error::Value(format!("serial port: {baud} baud: {e}")))?;
    let _ = termios::tcflush(f, termios::QueueSelector::IFlush);
    Ok(())
}

/// macOS: a rate termios does not take, by IOSSIOSPEED after the rest is set at 9600 (Apple's way for any rate;
/// pyserial's on macOS).
#[cfg(target_os = "macos")]
fn mac_speed(f: &std::fs::File, mut t: rustix::termios::Termios, baud: u32) -> rustix::io::Result<()> {
    use std::os::fd::AsRawFd;
    /// _IOW('T', 2, speed_t)
    const IOSSIOSPEED: libc::c_ulong = 0x8008_5402;
    t.set_speed(9600)?;
    rustix::termios::tcsetattr(f, rustix::termios::OptionalActions::Now, &t)?;
    let speed: libc::speed_t = baud as libc::speed_t;
    // SAFETY: f is an open tty; the argument is a speed_t the call reads
    let r = unsafe { libc::ioctl(f.as_raw_fd(), IOSSIOSPEED, &speed) };
    if r == -1 { Err(rustix::io::Errno::INVAL) } else { Ok(()) }
}

#[cfg(unix)]
struct FileSink(std::fs::File);

#[cfg(unix)]
impl Sink for FileSink {
    fn send(&mut self, data: &[u8]) -> Result<()> {
        self.0
            .write_all(data)
            .map_err(|e| Error::Io(format!("serial port write: {e}")))
    }
}

/// A serial port opened exclusively (flock and TIOCEXCL: a second open fails), 8N1, no flow control, at `baud`,
/// read on a thread of its own (oep-client-python's `open_serial`).
#[cfg(unix)]
pub fn open_serial(path: &str, baud: u32) -> Result<Transport> {
    use std::os::unix::fs::OpenOptionsExt;
    let f = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(rustix::fs::OFlags::NOCTTY.bits() as i32 | rustix::fs::OFlags::NONBLOCK.bits() as i32)
        .open(path)
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => Error::NotFound(format!("{path}: {e}")),
            _ => Error::Io(format!("{path}: {e}")),
        })?;
    if rustix::fs::flock(&f, rustix::fs::FlockOperation::NonBlockingLockExclusive).is_err() {
        return Err(Error::Io(format!(
            "{path}: the port is in use (another process holds it)"
        )));
    }
    let _ = rustix::termios::ioctl_tiocexcl(&f);
    // blocking again: reads wait VTIME (100 ms) at the most
    let flags = rustix::fs::fcntl_getfl(&f).map_err(|e| Error::Io(format!("{path}: {e}")))?;
    rustix::fs::fcntl_setfl(&f, flags - rustix::fs::OFlags::NONBLOCK).map_err(|e| Error::Io(format!("{path}: {e}")))?;
    termios_at(&f, baud)?;
    let mut r = f.try_clone()?;
    let w = f.try_clone()?;
    let (tx, rx) = channel::<Vec<u8>>();
    let stop = Arc::new(AtomicBool::new(false));
    let stats = Arc::new(Stats::default());
    let flow = Arc::new(Flow::default());
    let (st, stats2, flow2) = (stop.clone(), stats.clone(), flow.clone());
    let thread = std::thread::Builder::new()
        .name("oep-serial-in".into())
        .spawn(move || {
            let mut buf = vec![0u8; 16 * 1024];
            while !st.load(Ordering::SeqCst) {
                match r.read(&mut buf) {
                    Ok(0) => continue,
                    Ok(n) => {
                        stats2.bytes.fetch_add(n as u64, Ordering::Relaxed);
                        if !deliver(&tx, buf[..n].to_vec(), &flow2, &stats2, &st) {
                            break;
                        }
                    }
                    Err(e)
                        if e.kind() == std::io::ErrorKind::Interrupted
                            || e.kind() == std::io::ErrorKind::WouldBlock =>
                    {
                        continue;
                    }
                    Err(_) => break,
                }
            }
        })?;
    let setter = f;
    let closer = setter.try_clone()?;
    Ok(Transport {
        rx: Incoming {
            rx,
            flow: flow.clone(),
            counted: true,
        },
        flow,
        out: Box::new(FileSink(w)),
        stop,
        thread: Some(thread),
        // the port's exclusive mode off as it closes: a pty's other side may keep it open, and the next host's open
        // would find it busy (oep-client-python's _exclusive_off)
        shutdown: Some(Box::new(move || {
            let _ = rustix::termios::ioctl_tiocnxcl(&closer);
        })),
        reader: "rust-serial",
        keeps_boundaries: false,
        stats,
        depth: 0,
        urb_size: 0,
        port_path: Some(path.to_string()),
        set_baud: Some(Box::new(move |b| termios_at(&setter, b))),
        whole_frames: false,
        report_losses: None,
    })
}

/// Windows: a DCB's flag bits for a raw 8N1 port: fBinary (bit 0); DTR and RTS asserted while the port is open
/// (fDtrControl, bits 4-5, and fRtsControl, bits 12-13, ENABLE: transports §4, as pyserial and a POSIX open do); no
/// parity check, no flow control (CTS, DSR, XON/XOFF), no abort on an error.
pub const DCB_RAW_FLAGS: u32 = 1 | (1 << 4) | (1 << 12);

#[cfg(windows)]
mod com {
    use super::*;
    use std::fs::File;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Devices::Communication::{
        COMMTIMEOUTS, DCB, GetCommState, NOPARITY, ONESTOPBIT, PURGE_RXCLEAR, PurgeComm, SetCommState, SetCommTimeouts,
    };
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_IO_PENDING, HANDLE};
    use windows_sys::Win32::Storage::FileSystem::{ReadFile, WriteFile};
    use windows_sys::Win32::System::IO::{GetOverlappedResult, OVERLAPPED};
    use windows_sys::Win32::System::Threading::CreateEventW;

    fn handle(f: &File) -> HANDLE {
        f.as_raw_handle() as HANDLE
    }

    /// A manual-reset event, one thread's overlapped I/O's.
    pub struct Event(HANDLE);
    // SAFETY: an event handle may be used from any thread
    unsafe impl Send for Event {}

    impl Event {
        pub fn new() -> std::io::Result<Event> {
            // SAFETY: no attributes, no name
            let h = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
            if h.is_null() {
                Err(std::io::Error::last_os_error())
            } else {
                Ok(Event(h))
            }
        }
    }

    impl Drop for Event {
        fn drop(&mut self) {
            // SAFETY: ours, closed once
            unsafe { CloseHandle(self.0) };
        }
    }

    /// One overlapped read (`read`) or write of `len` bytes at `buf` on `f`, waited for: how many moved. The port
    /// is opened overlapped so that its reader's wait never holds a write back (a handle opened for synchronous
    /// I/O runs one call at a time).
    pub fn io(f: &File, ev: &Event, buf: *mut u8, len: usize, read: bool) -> std::io::Result<usize> {
        let h = handle(f);
        let len = len.min(u32::MAX as usize) as u32;
        // SAFETY: buf holds len bytes for the call's whole life (waited for below); ov lives as long
        unsafe {
            let mut ov: OVERLAPPED = std::mem::zeroed();
            ov.hEvent = ev.0;
            let ok = if read {
                ReadFile(h, buf, len, std::ptr::null_mut(), &mut ov)
            } else {
                WriteFile(h, buf, len, std::ptr::null_mut(), &mut ov)
            };
            if ok == 0 {
                let e = std::io::Error::last_os_error();
                if e.raw_os_error() != Some(ERROR_IO_PENDING as i32) {
                    return Err(e);
                }
            }
            let mut n = 0u32;
            if GetOverlappedResult(h, &ov, &mut n, 1) == 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(n as usize)
        }
    }

    /// 8N1 at `baud`, DTR and RTS asserted, no flow control; a read returns what has come, or after 100 ms
    /// with nothing (termios's VMIN 0, VTIME 1); a write waits until it is all out. Input waiting is dropped.
    pub fn comm_at(f: &File, baud: u32) -> Result<()> {
        let h = handle(f);
        // SAFETY: d and t are valid structures for the calls; h is f's, open
        unsafe {
            let mut d: DCB = std::mem::zeroed();
            d.DCBlength = std::mem::size_of::<DCB>() as u32;
            if GetCommState(h, &mut d) == 0 {
                return Err(Error::Io(format!("serial port: {}", std::io::Error::last_os_error())));
            }
            d.BaudRate = baud;
            d.ByteSize = 8;
            d.Parity = NOPARITY;
            d.StopBits = ONESTOPBIT;
            d._bitfield = DCB_RAW_FLAGS;
            // SetCommState refuses equal ones even unused (pyserial sets these too)
            d.XonChar = 0x11;
            d.XoffChar = 0x13;
            if SetCommState(h, &d) == 0 {
                return Err(Error::Value(format!(
                    "serial port: {baud} baud: {}",
                    std::io::Error::last_os_error()
                )));
            }
            let t = COMMTIMEOUTS {
                ReadIntervalTimeout: u32::MAX,
                ReadTotalTimeoutMultiplier: u32::MAX,
                ReadTotalTimeoutConstant: 100,
                WriteTotalTimeoutMultiplier: 0,
                WriteTotalTimeoutConstant: 0,
            };
            if SetCommTimeouts(h, &t) == 0 {
                return Err(Error::Io(format!("serial port: {}", std::io::Error::last_os_error())));
            }
            PurgeComm(h, PURGE_RXCLEAR);
        }
        Ok(())
    }

    pub struct ComSink {
        pub f: File,
        pub ev: Event,
    }

    impl Sink for ComSink {
        fn send(&mut self, data: &[u8]) -> Result<()> {
            let mut done = 0;
            while done < data.len() {
                let rest = &data[done..];
                let n = io(&self.f, &self.ev, rest.as_ptr() as *mut u8, rest.len(), false)
                    .map_err(|e| Error::Io(format!("serial port write: {e}")))?;
                if n == 0 {
                    return Err(Error::Io("serial port write: nothing went out".into()));
                }
                done += n;
            }
            Ok(())
        }
    }
}

/// Windows: a COM port (COM3, or \\.\COM12) opened exclusively (Windows opens a COM port for one handle only: a
/// second open fails), 8N1, no flow control, DTR and RTS asserted, at `baud`, read on a thread of its own: as the
/// POSIX one.
#[cfg(windows)]
pub fn open_serial(path: &str, baud: u32) -> Result<Transport> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION};
    use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OVERLAPPED;
    let f = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OVERLAPPED)
        .open(windows_device_path(path))
        .map_err(|e| {
            let busy = [ERROR_ACCESS_DENIED as i32, ERROR_SHARING_VIOLATION as i32];
            match e.kind() {
                std::io::ErrorKind::NotFound => Error::NotFound(format!("{path}: {e}")),
                _ if e.raw_os_error().is_some_and(|c| busy.contains(&c)) => {
                    Error::Io(format!("{path}: the port is in use (another process holds it): {e}"))
                }
                _ => Error::Io(format!("{path}: {e}")),
            }
        })?;
    com::comm_at(&f, baud)?;
    let r = f.try_clone()?;
    let sink = com::ComSink {
        f: f.try_clone()?,
        ev: com::Event::new()?,
    };
    let rev = com::Event::new()?;
    let (tx, rx) = channel::<Vec<u8>>();
    let stop = Arc::new(AtomicBool::new(false));
    let stats = Arc::new(Stats::default());
    let flow = Arc::new(Flow::default());
    let (st, stats2, flow2) = (stop.clone(), stats.clone(), flow.clone());
    let thread = std::thread::Builder::new()
        .name("oep-serial-in".into())
        .spawn(move || {
            let mut buf = vec![0u8; 16 * 1024];
            while !st.load(Ordering::SeqCst) {
                match com::io(&r, &rev, buf.as_mut_ptr(), buf.len(), true) {
                    Ok(0) => continue,
                    Ok(n) => {
                        stats2.bytes.fetch_add(n as u64, Ordering::Relaxed);
                        if !deliver(&tx, buf[..n].to_vec(), &flow2, &stats2, &st) {
                            break;
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
        })?;
    let setter = f;
    Ok(Transport {
        rx: Incoming {
            rx,
            flow: flow.clone(),
            counted: true,
        },
        flow,
        out: Box::new(sink),
        stop,
        thread: Some(thread),
        shutdown: None,
        reader: "rust-serial",
        keeps_boundaries: false,
        stats,
        depth: 0,
        urb_size: 0,
        port_path: Some(path.to_string()),
        set_baud: Some(Box::new(move |b| com::comm_at(&setter, b))),
        whole_frames: false,
        report_losses: None,
    })
}

#[cfg(not(any(unix, windows)))]
pub fn open_serial(path: &str, _baud: u32) -> Result<Transport> {
    Err(Error::Value(format!(
        "{path}: serial ports are not opened on this system"
    )))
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
}

#[cfg(test)]
mod port_names {
    use super::*;

    #[test]
    fn com_ports_open_in_the_device_namespace() {
        assert_eq!(windows_device_path("COM3"), r"\\.\COM3");
        assert_eq!(windows_device_path("com12"), r"\\.\COM12");
        assert_eq!(windows_device_path(r"\\.\COM12"), r"\\.\COM12");
        assert_eq!(windows_device_path("COM"), "COM");
        assert_eq!(windows_device_path("COM1x"), "COM1x");
        assert_eq!(windows_device_path("/dev/ttyACM0"), "/dev/ttyACM0");
    }

    #[test]
    fn ports_in_order_and_the_probe_by_its_serial() {
        let mut v: Vec<String> = ["COM10", "COM2", "COM1"].iter().map(|s| s.to_string()).collect();
        v.sort_by(|a, b| port_order(a, b));
        assert_eq!(v, ["COM1", "COM2", "COM10"]);
        assert_eq!(
            windows_instance_id("30eda0ea068b"),
            r"USB\VID_1209&PID_4F45\30EDA0EA068B"
        );
        assert!(is_the_probe(0x1209, 0x4f45, "30EDA0EA068B", "30eda0ea068b"));
        assert!(!is_the_probe(0x303a, 0x1001, "30EDA0EA068B", "30eda0ea068b"));
        assert!(!is_the_probe(0x1209, 0x4f45, "30EDA0EA068C", "30eda0ea068b"));
    }

    /// The DCB bits (winbase.h's order): fBinary 0, fParity 1, fOutxCtsFlow 2, fOutxDsrFlow 3, fDtrControl 4-5,
    /// fDsrSensitivity 6, fTXContinueOnXoff 7, fOutX 8, fInX 9, fErrorChar 10, fNull 11, fRtsControl 12-13,
    /// fAbortOnError 14.
    #[test]
    fn a_raw_port_s_dcb_flags() {
        let f = DCB_RAW_FLAGS;
        assert_eq!(f & 1, 1);
        assert_eq!((f >> 4) & 3, 1, "DTR_CONTROL_ENABLE");
        assert_eq!((f >> 12) & 3, 1, "RTS_CONTROL_ENABLE");
        for bit in [1, 2, 3, 6, 7, 8, 9, 10, 11, 14] {
            assert_eq!(f & (1 << bit), 0, "bit {bit}");
        }
        assert_eq!(f >> 15, 0);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// A sysfs of two USB devices with the same serial: the probe (1209:4f45) with a CDC tty, another on another
    /// VID:PID.
    #[test]
    fn a_probes_cdc_port_is_found_by_its_serial() {
        let root = std::env::temp_dir().join(format!("ws-sysfs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mk = |dev: &str, vid: &str, pid: &str, tty: &str| {
            let d = root.join("devices").join(dev);
            let intf = d.join(format!("{dev}:1.2"));
            std::fs::create_dir_all(&intf).unwrap();
            std::fs::write(d.join("serial"), "30EDA0EA068B\n").unwrap();
            std::fs::write(d.join("idVendor"), format!("{vid}\n")).unwrap();
            std::fs::write(d.join("idProduct"), format!("{pid}\n")).unwrap();
            let t = root.join("class/tty").join(tty);
            std::fs::create_dir_all(&t).unwrap();
            std::os::unix::fs::symlink(&intf, t.join("device")).unwrap();
        };
        mk("3-1", "1209", "4f45", "ttyACM3");
        mk("3-2", "303a", "1001", "ttyACM4");
        std::fs::create_dir_all(root.join("class/tty/ttyS0")).unwrap();
        assert_eq!(cdc_ports_in(&root, "30eda0ea068b"), vec!["/dev/ttyACM3".to_string()]);
        assert!(cdc_ports_in(&root, "fafe00000003").is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }
}
