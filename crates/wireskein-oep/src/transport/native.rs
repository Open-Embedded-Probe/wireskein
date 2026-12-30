//! The streams a system gives (transports §1-§4): a TCP connection, USB (nusb), a USB device's CDC port, a serial
//! port. A browser has none of them (`crate::browser`).

use super::*;
use std::io::{Read, Write};
use std::net::TcpStream;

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
        bytes_per_s: Some(TCP_BYTES_PER_S),
        rx: Incoming {
            rx,
            flow: flow.clone(),
            counted: true,
            wait: None,
            noted: None,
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
        plan: None,
    })
}

// ---------------- USB vendor bulk ----------------

use nusb::MaybeFuture;
use nusb::transfer::{Buffer, Bulk, In, Out};

/// How long usbfs may have no room (ENOMEM) for a transfer before it is given up: an OUT write tried again, an IN
/// transfer sent again, a few ms apart at first and 100 ms at most (`no_room_wait`).
pub const NO_ROOM_FOR: Duration = Duration::from_secs(2);

/// The wait before trying again, `since` the first refusal: 5 ms, 20 ms after 50 ms, 100 ms after 500 ms.
pub(crate) fn no_room_wait(since: Duration) -> Duration {
    Duration::from_millis(match since.as_millis() {
        0..50 => 5,
        50..500 => 20,
        _ => 100,
    })
}

/// A transfer refused for usbfs's memory (Linux's ENOMEM: its usbfs_memory_mb is shared by every process).
pub(crate) fn no_room(e: &nusb::transfer::TransferError) -> bool {
    #[cfg(target_os = "linux")]
    {
        matches!(e, nusb::transfer::TransferError::Unknown(12))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = e;
        false
    }
}

/// `f` (a write) tried again while it is refused for room (`no_room`), `no_room_wait` apart, for `for_` at most:
/// each try again and the time waited counted in `stats` -> its last result.
pub(crate) fn with_room<E>(
    stats: &Stats,
    for_: Duration,
    no_room: impl Fn(&E) -> bool,
    mut f: impl FnMut() -> std::result::Result<(), E>,
) -> std::result::Result<(), E> {
    let t0 = Instant::now();
    loop {
        match f() {
            Err(e) if no_room(&e) && t0.elapsed() < for_ => {
                let w = no_room_wait(t0.elapsed());
                stats.no_room_out.fetch_add(1, Ordering::Relaxed);
                stats.no_room_wait_us.fetch_add(w.as_micros() as u64, Ordering::Relaxed);
                wireskein_capture::clock::sleep(w);
            }
            r => return r,
        }
    }
}

struct UsbSink {
    ep: Mutex<nusb::Endpoint<Bulk, Out>>,
    stats: Arc<Stats>,
}

impl UsbSink {
    fn transfer(&self, ep: &mut nusb::Endpoint<Bulk, Out>, data: &[u8]) -> Result<()> {
        with_room(&self.stats, NO_ROOM_FOR, no_room, || {
            let b = if data.is_empty() {
                Buffer::new(0)
            } else {
                Buffer::from(data.to_vec())
            };
            ep.transfer_blocking(b, Duration::from_secs(2)).status
        })
        .map_err(|e| {
            let why = if no_room(&e) {
                format!(
                    " (usbfs had no room for {} s: its usbfs_memory_mb is shared by every process on the host)",
                    NO_ROOM_FOR.as_secs()
                )
            } else {
                String::new()
            };
            Error::Io(format!("USB write: {e}{why}"))
        })
    }
}

impl Sink for UsbSink {
    fn send(&mut self, data: &[u8]) -> Result<()> {
        let mut ep = self.ep.lock().map_err(|_| Error::Io("the USB OUT endpoint".into()))?;
        let packet = ep.max_packet_size();
        self.transfer(&mut ep, data)?;
        if !data.is_empty() && data.len().is_multiple_of(packet) {
            // a zero-length packet ends the transfer (transports §1)
            self.transfer(&mut ep, &[])?;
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

/// The probe's vendor bulk interface opened, `plan`'s IN transfers queued on a thread of their own (`urbs_planned`).
pub fn open_usb(info: &nusb::DeviceInfo, plan: &UrbPlan) -> Result<Transport> {
    let (urb, depth) = (plan.urb, plan.depth);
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
        .spawn(move || take_in(UsbIn { ep: rd, urb }, tx, st, stats2, flow2, NO_ROOM_FOR))?;
    Ok(Transport {
        bytes_per_s: None,
        rx: Incoming {
            rx,
            flow: flow.clone(),
            counted: true,
            wait: None,
            noted: None,
        },
        flow,
        out: Box::new(UsbSink {
            ep: Mutex::new(wr),
            stats: stats.clone(),
        }),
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
        plan: Some(plan.clone()),
    })
}

/// How an IN transfer came back, as the IN side reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Came {
    Ok,
    Cancelled,
    /// refused for usbfs's memory (`no_room`): sent again a little later
    NoRoom,
    Failed,
}

/// The IN transfers queued in the kernel, as the IN side uses them (nusb's endpoint; a test's stand-in).
pub(crate) trait InPipe {
    type Buf: std::ops::Deref<Target = [u8]>;
    fn pending(&self) -> usize;
    /// The next transfer back within `wait`: its buffer, the bytes it holds, how it came.
    fn next(&mut self, wait: Duration) -> Option<(Self::Buf, usize, Came)>;
    /// A transfer's buffer queued again, emptied, for a transfer's size.
    fn submit(&mut self, b: Self::Buf);
    fn cancel_all(&mut self);
}

struct UsbIn {
    ep: nusb::Endpoint<Bulk, In>,
    urb: usize,
}

impl InPipe for UsbIn {
    type Buf = Buffer;
    fn pending(&self) -> usize {
        self.ep.pending()
    }
    fn next(&mut self, wait: Duration) -> Option<(Buffer, usize, Came)> {
        let c = self.ep.wait_next_complete(wait)?;
        let came = match &c.status {
            Ok(()) => Came::Ok,
            Err(nusb::transfer::TransferError::Cancelled) => Came::Cancelled,
            Err(e) if no_room(e) => Came::NoRoom,
            Err(_) => Came::Failed,
        };
        Some((c.buffer, c.actual_len, came))
    }
    fn submit(&mut self, mut b: Buffer) {
        b.clear();
        b.set_requested_len(self.urb);
        self.ep.submit(b);
    }
    fn cancel_all(&mut self) {
        self.ep.cancel_all();
    }
}

/// The IN thread: every transfer that comes back is copied out and sent out again at once, unless the stream's
/// backlog is at its budget - then it waits there (the kernel takes no more into it meanwhile; the others stay
/// queued). A transfer refused for usbfs's memory (ENOMEM: its limit is the host's, shared) is sent again
/// `no_room_wait` later, the others going on meanwhile; one refused for `no_room_for` since the last transfer came
/// back is given up (the depth one less), and with every one given up the IN side ends, saying why
/// (`Stats::failed`: its reader sees the link closed).
pub(crate) fn take_in<P: InPipe>(
    mut pipe: P,
    tx: Sender<Vec<u8>>,
    stop: Arc<AtomicBool>,
    stats: Arc<Stats>,
    flow: Arc<Flow>,
    no_room_for: Duration,
) {
    let mut gaps = Gaps::default();
    // transfers refused for room, each with when it is sent again
    let mut again: Vec<(Instant, P::Buf)> = Vec::new();
    let mut no_room_since: Option<Instant> = None;
    let mut got_any = false;
    while !stop.load(Ordering::SeqCst) && (pipe.pending() > 0 || !again.is_empty()) {
        let now = Instant::now();
        let mut i = 0;
        while i < again.len() {
            if again[i].0 <= now {
                let (_, b) = again.swap_remove(i);
                stats.no_room_in.fetch_add(1, Ordering::Relaxed);
                pipe.submit(b);
            } else {
                i += 1;
            }
        }
        let wait = again
            .iter()
            .map(|(due, _)| due.saturating_duration_since(now))
            .min()
            .unwrap_or(Duration::from_millis(100))
            .min(Duration::from_millis(100));
        let Some((buf, len, came)) = pipe.next(wait) else {
            continue;
        };
        let now = Instant::now();
        match came {
            Came::Ok => {
                got_any = true;
                no_room_since = None;
                let inflight = pipe.pending() as u64;
                gaps.came(&stats, now, unix_ms(), inflight);
                stats.inflight_min.fetch_min(inflight, Ordering::Relaxed);
                let n = len.min(buf.len());
                if n > 0 {
                    stats.bytes.fetch_add(n as u64, Ordering::Relaxed);
                    stats.transfers.fetch_add(1, Ordering::Relaxed);
                    if !deliver(&tx, buf[..n].to_vec(), &flow, &stats, &stop) {
                        return;
                    }
                }
                pipe.submit(buf);
                gaps.sent(pipe.pending() as u64);
            }
            Came::Cancelled => {}
            Came::NoRoom => {
                let since = now.duration_since(*no_room_since.get_or_insert(now));
                if since >= no_room_for {
                    stats.no_room_given_up.fetch_add(1, Ordering::Relaxed);
                } else {
                    let w = no_room_wait(since);
                    stats.no_room_wait_us.fetch_add(w.as_micros() as u64, Ordering::Relaxed);
                    again.push((now + w, buf));
                }
            }
            Came::Failed if !got_any => {
                // a submit refused at the start: the depth is what it took, unless none was taken
                stats.refused_at_start.fetch_add(1, Ordering::Relaxed);
            }
            Came::Failed => {
                wireskein_capture::clock::sleep(Duration::from_millis(10));
                pipe.submit(buf);
            }
        }
    }
    if !stop.load(Ordering::SeqCst)
        && stats.no_room_given_up.load(Ordering::Relaxed) > 0
        && let Ok(mut f) = stats.failed.lock()
    {
        f.get_or_insert_with(|| {
            format!(
                "usbfs had no room for the IN transfers for {} s (ENOMEM; its usbfs_memory_mb is shared by every \
                     process on the host)",
                no_room_for.as_secs_f64()
            )
        });
    }
    pipe.cancel_all();
    while pipe.pending() > 0 {
        if pipe.next(Duration::from_secs(1)).is_none() {
            break;
        }
    }
}

// ---------------- a USB device's CDC port ----------------

/// The serial ports (CDC) of the USB device whose serial number is `unit_id`, on the project's VID:PID, as paths
/// (/dev/ttyACM0): Linux's sysfs under `root` (/sys normally; `cdc_ports` finds them on each system).
pub fn cdc_ports_in(root: &std::path::Path, unit_id: &str) -> Vec<String> {
    ports_in(root, PROJECT_VID_PID, unit_id)
}

/// The same of any device: of `usb` (its VID, PID) with serial number `serial_no`.
fn ports_in(root: &std::path::Path, usb: (u16, u16), serial_no: &str) -> Vec<String> {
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
        if is_the((v, p), &serial, usb, serial_no) {
            out.push(format!("/dev/{name}"));
        }
    }
    out
}

/// The serial ports of the probe with USB serial `unit_id` (its CDC functions), in order: on Linux by sysfs
/// (/dev/ttyACMn), on macOS by IOKit (each IOSerialBSDClient's callout device, /dev/cu.usbmodem..., under the USB
/// device), on Windows by the configuration manager (the PortName of the device's functions, COMn).
pub fn cdc_ports(unit_id: &str) -> Vec<String> {
    cdc_ports_of(PROJECT_VID_PID, unit_id)
}

/// The same of any device that is a USB serial port: of `usb` (its VID, PID) with serial number `serial_no`.
pub fn cdc_ports_of(usb: (u16, u16), serial_no: &str) -> Vec<String> {
    #[cfg(target_os = "linux")]
    return ports_in(std::path::Path::new("/sys"), usb, serial_no);
    #[cfg(target_os = "macos")]
    return mac::cdc_ports(usb, serial_no);
    #[cfg(windows)]
    return win::cdc_ports(usb, serial_no);
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        let _ = (usb, serial_no);
        vec![]
    }
}

/// The serial numbers of the USB devices of `usb` (VID, PID) connected now, in order.
pub fn usb_serials(usb: (u16, u16)) -> Result<Vec<String>> {
    let list = nusb::list_devices()
        .wait()
        .map_err(|e| Error::Io(format!("USB devices: {e}")))?;
    let mut out: Vec<String> = list
        .filter(|d| (d.vendor_id(), d.product_id()) == usb)
        .filter_map(|d| d.serial_number().map(String::from))
        .collect();
    out.sort();
    Ok(out)
}

/// Whether a USB device of `vid`:`pid` with serial `serial` is the probe `unit_id` (the serial's case aside).
pub fn is_the_probe(vid: u16, pid: u16, serial: &str, unit_id: &str) -> bool {
    is_the((vid, pid), serial, PROJECT_VID_PID, unit_id)
}

/// Whether a USB device (`seen`, its VID and PID, and `serial`) is the one of `usb` with serial `serial_no`.
fn is_the(seen: (u16, u16), serial: &str, usb: (u16, u16), serial_no: &str) -> bool {
    seen == usb && serial.eq_ignore_ascii_case(serial_no)
}

/// Windows: the device instance id of the probe `unit_id` as a whole (USB\VID_1209&PID_4F45\<serial>).
pub fn windows_instance_id(unit_id: &str) -> String {
    instance_id(PROJECT_VID_PID, unit_id)
}

fn instance_id((v, p): (u16, u16), serial_no: &str) -> String {
    format!("USB\\VID_{v:04X}&PID_{p:04X}\\{}", serial_no.to_ascii_uppercase())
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

    pub fn cdc_ports(usb: (u16, u16), serial_no: &str) -> Vec<String> {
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
                    && super::is_the((v, p), &serial, usb, serial_no)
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

    /// The device's node (present only), and its functions' (usbccgp's children: a CDC function's serial
    /// port is one of them, or the device itself when it has one function).
    pub fn cdc_ports(usb: (u16, u16), serial_no: &str) -> Vec<String> {
        let id = wide(&super::instance_id(usb, serial_no));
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

/// The port's DTR and RTS set or cleared (a meter's cable takes its power from them). A port that has none (a pty, a
/// USB device's own) stays as it is.
#[cfg(unix)]
fn control_lines(f: &std::fs::File, dtr: bool, rts: bool) {
    use rustix::ioctl::{Opcode, Setter, ioctl};
    // (TIOCMBIS, TIOCMBIC; TIOCM_DTR, TIOCM_RTS)
    #[cfg(target_os = "macos")]
    const OPS: [Opcode; 2] = [0x8004_746C, 0x8004_746B];
    #[cfg(not(target_os = "macos"))]
    const OPS: [Opcode; 2] = [0x5416, 0x5417];
    let bits = |of: bool| {
        let bit = |line: bool, bit: std::ffi::c_int| if line == of { bit } else { 0 };
        bit(dtr, 2) | bit(rts, 4)
    };
    // SAFETY: f is open; both take a pointer to an int, which they read
    unsafe {
        let _ = ioctl(f, Setter::<{ OPS[0] }, std::ffi::c_int>::new(bits(true)));
        let _ = ioctl(f, Setter::<{ OPS[1] }, std::ffi::c_int>::new(bits(false)));
    }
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
/// read on a thread of its own (oep-client-python's `open_serial`). `lines`: its DTR and RTS, where they are not both
/// to be asserted.
#[cfg(unix)]
pub fn open_serial_lines(path: &str, baud: u32, lines: Option<(bool, bool)>) -> Result<Transport> {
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
    if let Some((dtr, rts)) = lines {
        control_lines(&f, dtr, rts);
    }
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
        bytes_per_s: None,
        rx: Incoming {
            rx,
            flow: flow.clone(),
            counted: true,
            wait: None,
            noted: None,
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
        plan: None,
    })
}

/// A serial port at `baud`, DTR and RTS asserted (`open_serial_lines`).
pub fn open_serial(path: &str, baud: u32) -> Result<Transport> {
    open_serial_lines(path, baud, None)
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
        CLRDTR, CLRRTS, COMMTIMEOUTS, DCB, EscapeCommFunction, GetCommState, NOPARITY, ONESTOPBIT, PURGE_RXCLEAR,
        PurgeComm, SETDTR, SETRTS, SetCommState, SetCommTimeouts,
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

    /// Its DTR and RTS, as asked (a port without them stays as it is).
    pub fn control_lines(f: &File, dtr: bool, rts: bool) {
        // SAFETY: the handle is f's, open
        unsafe {
            EscapeCommFunction(handle(f), if dtr { SETDTR } else { CLRDTR });
            EscapeCommFunction(handle(f), if rts { SETRTS } else { CLRRTS });
        }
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
pub fn open_serial_lines(path: &str, baud: u32, lines: Option<(bool, bool)>) -> Result<Transport> {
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
    if let Some((dtr, rts)) = lines {
        com::control_lines(&f, dtr, rts);
    }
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
        bytes_per_s: None,
        rx: Incoming {
            rx,
            flow: flow.clone(),
            counted: true,
            wait: None,
            noted: None,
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
        plan: None,
    })
}

#[cfg(not(any(unix, windows)))]
pub fn open_serial(path: &str, _baud: u32) -> Result<Transport> {
    Err(Error::Value(format!(
        "{path}: serial ports are not opened on this system"
    )))
}

#[cfg(test)]
mod in_side {
    use super::*;
    use std::collections::VecDeque;

    /// A stand-in for the kernel's queue of IN transfers: transfer k (from 1) comes back as `how(k)` says, after
    /// `pause(k)`; an Ok one holds k's 4 bytes.
    struct FakePipe {
        queued: VecDeque<Vec<u8>>,
        k: u32,
        how: Box<dyn FnMut(u32) -> Came + Send>,
        pause: Box<dyn FnMut(u32) -> Duration + Send>,
    }

    impl InPipe for FakePipe {
        type Buf = Vec<u8>;
        fn pending(&self) -> usize {
            self.queued.len()
        }
        fn next(&mut self, wait: Duration) -> Option<(Vec<u8>, usize, Came)> {
            let Some(mut b) = self.queued.pop_front() else {
                std::thread::sleep(wait);
                return None;
            };
            self.k += 1;
            std::thread::sleep((self.pause)(self.k));
            let came = (self.how)(self.k);
            if came == Came::Ok {
                b = self.k.to_le_bytes().to_vec();
            }
            let n = if came == Came::Ok { 4 } else { 0 };
            Some((b, n, came))
        }
        fn submit(&mut self, b: Vec<u8>) {
            self.queued.push_back(b);
        }
        fn cancel_all(&mut self) {
            self.queued.clear();
        }
    }

    fn run(
        depth: usize,
        how: impl FnMut(u32) -> Came + Send + 'static,
        pause: impl FnMut(u32) -> Duration + Send + 'static,
        no_room_for: Duration,
    ) -> (Receiver<Vec<u8>>, Arc<AtomicBool>, Arc<Stats>, JoinHandle<()>) {
        run_with(Arc::new(Stats::default()), depth, how, pause, no_room_for)
    }

    fn run_with(
        stats: Arc<Stats>,
        depth: usize,
        how: impl FnMut(u32) -> Came + Send + 'static,
        pause: impl FnMut(u32) -> Duration + Send + 'static,
        no_room_for: Duration,
    ) -> (Receiver<Vec<u8>>, Arc<AtomicBool>, Arc<Stats>, JoinHandle<()>) {
        let pipe = FakePipe {
            queued: (0..depth).map(|_| vec![0u8; 4]).collect(),
            k: 0,
            how: Box::new(how),
            pause: Box::new(pause),
        };
        let (tx, rx) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let flow = Arc::new(Flow::default());
        let (st, s2) = (stop.clone(), stats.clone());
        let h = std::thread::spawn(move || take_in(pipe, tx, st, s2, flow, no_room_for));
        (rx, stop, stats, h)
    }

    fn word(c: &[u8]) -> u32 {
        u32::from_le_bytes(c.try_into().unwrap())
    }

    /// usbfs refusing transfers for room for a while (ENOMEM): each sent again a little later, nothing lost, no failure.
    #[test]
    fn a_transfer_refused_for_room_is_sent_again() {
        let no_room = |k: u32| if (5..=10).contains(&k) { Came::NoRoom } else { Came::Ok };
        // a transfer back a ms: the ones refused are back in the queue long before the 40th
        let (rx, stop, stats, h) = run(4, no_room, |_| Duration::from_millis(1), NO_ROOM_FOR);
        let got: Vec<u32> = (0..40)
            .map(|_| word(&rx.recv_timeout(Duration::from_secs(5)).expect("a transfer")))
            .collect();
        stop.store(true, Ordering::SeqCst);
        drop(rx);
        h.join().unwrap();
        assert!(got.windows(2).all(|w| w[0] < w[1]), "{got:?}");
        assert!(got.iter().all(|k| !(5..=10).contains(k)), "{got:?}");
        assert_eq!(stats.no_room_in.load(Ordering::Relaxed), 6);
        assert_eq!(stats.no_room_given_up.load(Ordering::Relaxed), 0);
        assert!(stats.no_room_wait_us.load(Ordering::Relaxed) >= 6 * 5000);
        assert_eq!(stats.failed(), None);
    }

    /// No room at all past `no_room_for`: every transfer given up, the IN side ends by itself and says why.
    #[test]
    fn transfers_never_given_room_end_the_in_side_and_say_why() {
        let no_room = |k: u32| if k > 3 { Came::NoRoom } else { Came::Ok };
        let (rx, _stop, stats, h) = run(4, no_room, |_| Duration::ZERO, Duration::from_millis(60));
        let mut n = 0;
        loop {
            match rx.recv_timeout(Duration::from_secs(5)) {
                Ok(_) => n += 1,
                Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => panic!("the IN side did not end"),
            }
        }
        h.join().unwrap();
        assert_eq!(n, 3);
        assert_eq!(stats.no_room_given_up.load(Ordering::Relaxed), 4);
        assert!(stats.no_room_in.load(Ordering::Relaxed) >= 4);
        assert!(
            stats.failed().unwrap().contains("usbfs had no room"),
            "{:?}",
            stats.failed()
        );
    }

    /// An OUT write refused for room is tried again (counted), up to its time; another failure is not.
    #[test]
    fn a_write_refused_for_room_is_tried_again() {
        let s = Stats::default();
        let mut left = 3;
        let r = with_room(
            &s,
            NO_ROOM_FOR,
            |e: &&str| *e == "room",
            || {
                if left > 0 {
                    left -= 1;
                    Err("room")
                } else {
                    Ok(())
                }
            },
        );
        assert_eq!(r, Ok(()));
        assert_eq!(s.no_room_out.load(Ordering::Relaxed), 3);
        let s = Stats::default();
        let t0 = Instant::now();
        // (a time that holds three tries though a host's sleep runs long: a 5 ms wait was 15 ms and more on macOS's CI)
        let r = with_room(&s, Duration::from_millis(300), |e: &&str| *e == "room", || Err("room"));
        assert_eq!(r, Err("room"));
        assert!(t0.elapsed() >= Duration::from_millis(300));
        assert!(s.no_room_out.load(Ordering::Relaxed) >= 3);
        let s = Stats::default();
        let r = with_room(&s, NO_ROOM_FOR, |e: &&str| *e == "room", || Err("gone"));
        assert_eq!(r, Err("gone"));
        assert_eq!(s.no_room_out.load(Ordering::Relaxed), 0);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn enomem_is_no_room() {
        use nusb::transfer::TransferError;
        assert!(no_room(&TransferError::Unknown(12)));
        assert!(!no_room(&TransferError::Disconnected));
        assert!(!no_room(&TransferError::Unknown(5)));
    }

    fn at(t0: Instant, ms: u64) -> Instant {
        t0 + Duration::from_millis(ms)
    }

    /// The gaps are a stream's: what comes back after its end (a keepalive's answer a second while the record is put
    /// together) is not among them, and its last gap stays the tail.
    #[test]
    fn the_gaps_are_the_stream_s_only() {
        let s = Stats::default();
        let mut g = Gaps::default();
        let t0 = Instant::now();
        // answers before the stream starts: not counted
        g.came(&s, t0, 0, 4);
        s.stream_begins();
        for (ms, inflight) in [(500, 3), (505, 3), (540, 1), (547, 3)] {
            g.came(&s, at(t0, ms), 10_000 + ms, inflight);
            g.sent(4);
        }
        s.stream_ends();
        for ms in [1547, 2548, 3549] {
            g.came(&s, at(t0, ms), 10_000 + ms, 4);
            g.sent(4);
        }
        assert_eq!(s.gap_max_us.load(Ordering::Relaxed), 35_000);
        assert_eq!(s.gap_max_at_us.load(Ordering::Relaxed), 40_000);
        assert_eq!(s.gap_max_after.load(Ordering::Relaxed), 2);
        assert_eq!(s.gap_tail_us.load(Ordering::Relaxed), 7_000);
        let top = s.gaps();
        assert_eq!(top.len(), 2, "{top:?}");
        assert_eq!(
            top[0],
            GapNote {
                us: 35_000,
                at_us: 40_000,
                unix_ms: 10_540,
                after: 2,
                inflight_before: 4,
                inflight_after: 1
            }
        );
        assert_eq!(top[1].us, 5_000);
        // the next stream's gaps its own
        s.stream_begins();
        assert_eq!(s.gap_max_us.load(Ordering::Relaxed), 0);
        for ms in [5000, 5002, 5004] {
            g.came(&s, at(t0, ms), 0, 4);
        }
        assert_eq!(s.gap_max_us.load(Ordering::Relaxed), 2_000);
        assert_eq!(s.gaps().len(), 1);
    }

    /// With no stream (a one-shot's read), every gap but the last as before; the longest few kept, longest first.
    #[test]
    fn with_no_stream_every_gap_counts_and_the_longest_are_kept() {
        let s = Stats::default();
        let mut g = Gaps::default();
        let t0 = Instant::now();
        let mut ms = 0;
        for d in [1, 9, 2, 8, 3, 7, 4, 6, 5, 100] {
            ms += d;
            g.came(&s, at(t0, ms), ms, 1);
        }
        assert_eq!(s.gap_max_us.load(Ordering::Relaxed), 9_000);
        assert_eq!(s.gap_tail_us.load(Ordering::Relaxed), 100_000);
        let top: Vec<u64> = s.gaps().iter().map(|g| g.us / 1000).collect();
        assert_eq!(top, vec![9, 8, 7, 6, 5]);
    }

    /// Through the IN side: a stream's transfers close together, then (its end) answers a while apart - its gap_max
    /// is the stream's.
    #[test]
    fn answers_after_the_stream_are_not_its_gaps() {
        let stats = Arc::new(Stats::default());
        let s = stats.clone();
        // transfers 1-10 the stream's, 1 ms apart; then the stream ends; 11-13 answers 150 ms apart
        let pause = move |k: u32| {
            if k == 1 {
                s.stream_begins();
            }
            if k == 11 {
                s.stream_ends();
            }
            Duration::from_millis(if k > 11 { 150 } else { 1 })
        };
        let (rx, stop, stats, h) = run_with(stats, 2, |_| Came::Ok, pause, NO_ROOM_FOR);
        for _ in 0..13 {
            rx.recv_timeout(Duration::from_secs(5)).unwrap();
        }
        stop.store(true, Ordering::SeqCst);
        drop(rx);
        h.join().unwrap();
        let gap = stats.gap_max_us.load(Ordering::Relaxed);
        assert!(
            stats.window.load(Ordering::SeqCst) == 2,
            "the stream's window opened and closed"
        );
        assert!(gap < 100_000, "gap_max {gap} us took an answer's");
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
            windows_instance_id("30eda0123456"),
            r"USB\VID_1209&PID_4F45\30EDA0123456"
        );
        assert!(is_the_probe(0x1209, 0x4f45, "30EDA0123456", "30eda0123456"));
        assert!(!is_the_probe(0x303a, 0x1001, "30EDA0123456", "30eda0123456"));
        assert!(!is_the_probe(0x1209, 0x4f45, "30EDA0123457", "30eda0123456"));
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
            std::fs::write(d.join("serial"), "30EDA0123456\n").unwrap();
            std::fs::write(d.join("idVendor"), format!("{vid}\n")).unwrap();
            std::fs::write(d.join("idProduct"), format!("{pid}\n")).unwrap();
            let t = root.join("class/tty").join(tty);
            std::fs::create_dir_all(&t).unwrap();
            std::os::unix::fs::symlink(&intf, t.join("device")).unwrap();
        };
        mk("3-1", "1209", "4f45", "ttyACM3");
        mk("3-2", "303a", "1001", "ttyACM4");
        std::fs::create_dir_all(root.join("class/tty/ttyS0")).unwrap();
        assert_eq!(cdc_ports_in(&root, "30eda0123456"), vec!["/dev/ttyACM3".to_string()]);
        assert!(cdc_ports_in(&root, "fafe00000003").is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }
}
