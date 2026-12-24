//! A probe reached through a page's WebUSB: what the page gives (`Page`: the probes it may use, one opened, a write,
//! a wait) made into a `Transport`, everything over it the same as on a system.
//!
//! There are no threads there. The page keeps many IN transfers queued and hands over what comes back (`Inlet::came`,
//! from the browser's events); the call that waits for it is suspended meanwhile (`Link::wait`: JavaScript Promise
//! Integration, `wireskein_capture::clock`), so the events, the screen and a press on Stop go on in between. When the
//! stream's backlog is at its budget (`Inlet::room`) the page sends no transfer out again: the probe's own buffer
//! fills and it drops whole frames, which the stream's positions show as a loss, as on a system.
//!
//! Only the vendor bulk way in: a browser gives no HID or CDC of these to a page here, no TCP, no serial port.

use crate::acquire::{self, Address, Held, Via, probe_link};
use crate::driver::OepDevice;
use crate::flow::Flow;
use crate::host::Host;
use crate::kept::{Keeps, KeptSession};
use crate::msg::{Error, Result};
use crate::transport::{self, Sink, Speed, Stats, Transport};
use serde_json::{Map, json};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use wireskein_capture::clock::Instant;
use wireskein_capture::driver::{Device, Driver, Found, Open};

/// A probe the page may use: a USB device with OEP's vendor interface, chosen by the user in the browser's list.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WebProbe {
    /// its USB serial number (the unit_id)
    pub serial: String,
    pub product: Option<String>,
    pub vid: u16,
    pub pid: u16,
}

/// What the page's code does. A call may suspend (the browser's promises waited for).
pub trait Page: Send + Sync {
    /// The probes the user gave the page.
    fn list(&self) -> Result<Vec<WebProbe>>;
    /// The probe of this serial number opened, its vendor interface claimed and its IN transfers queued: what comes
    /// back goes into `inlet`.
    fn open(&self, serial: &str, inlet: Inlet) -> Result<Box<dyn Link>>;
    /// Where the open session's id is kept for the page's next run (`kept`; None: nowhere).
    fn keeps(&self) -> Option<Arc<dyn Keeps>> {
        None
    }
}

/// A probe the page opened.
pub trait Link: Send + Sync {
    fn send(&self, data: &[u8]) -> Result<()>;
    /// Wait for something to come in, this long at most.
    fn wait(&self, d: Duration);
    /// The interface let go; nothing comes in after it.
    fn close(&self);
    /// The bulk endpoint's packet (its device's speed), an IN transfer's size and how many are queued.
    fn shape(&self) -> Shape;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shape {
    pub packet: usize,
    pub transfer: usize,
    pub depth: usize,
}

/// The speed a bulk endpoint's packet says (a page is not told it): 1024 bytes SuperSpeed, 512 High Speed, else
/// Full Speed.
pub fn speed_of(packet: usize) -> Speed {
    match packet {
        1024.. => Speed::Super,
        512.. => Speed::High,
        _ => Speed::Full,
    }
}

/// Where what comes in goes.
#[derive(Clone)]
pub struct Inlet {
    tx: Arc<Mutex<Option<Sender<Vec<u8>>>>>,
    flow: Arc<Flow>,
    stats: Arc<Stats>,
    gaps: Arc<Mutex<transport::Gaps>>,
    stop: Arc<AtomicBool>,
}

impl Inlet {
    /// A transfer came back with `chunk`, `inflight` others still queued -> whether there is room for more: false,
    /// and the page waits to send it out again until `room`.
    pub fn came(&self, chunk: Vec<u8>, inflight: u64) -> bool {
        let s = &self.stats;
        if self.stop.load(Ordering::SeqCst) {
            return false;
        }
        if let Ok(mut g) = self.gaps.lock() {
            g.came(s, Instant::now(), transport::unix_ms(), inflight);
            g.sent(inflight + 1);
        }
        s.inflight_min.fetch_min(inflight, Ordering::Relaxed);
        let n = chunk.len() as u64;
        if n > 0 {
            s.bytes.fetch_add(n, Ordering::Relaxed);
            s.transfers.fetch_add(1, Ordering::Relaxed);
            self.flow.queue(n);
            let sent = self
                .tx
                .lock()
                .ok()
                .and_then(|t| t.as_ref().map(|t| t.send(chunk).is_ok()))
                .unwrap_or(false);
            if !sent {
                self.flow.unqueue(n);
                return false;
            }
        }
        let room = self.room();
        if !room {
            s.held.fetch_add(1, Ordering::Relaxed);
        }
        room
    }
    /// Whether the stream's backlog has room for another transfer.
    pub fn room(&self) -> bool {
        self.flow.room_for(transport::URB_SIZE as u64)
    }
    /// The IN side ended (the probe unplugged): the reader sees the link closed, `why` its reason.
    pub fn ended(&self, why: &str) {
        if let Ok(mut f) = self.stats.failed.lock()
            && !why.is_empty()
        {
            f.get_or_insert_with(|| why.to_string());
        }
        if let Ok(mut t) = self.tx.lock() {
            *t = None;
        }
    }
    /// Whether the stream was let go.
    pub fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }
}

struct PageSink(Arc<dyn Link>, usize);

impl Sink for PageSink {
    fn send(&mut self, data: &[u8]) -> Result<()> {
        self.0.send(data)?;
        if !data.is_empty() && data.len().is_multiple_of(self.1) {
            // a zero-length packet ends the transfer (transports §1)
            self.0.send(&[])?;
        }
        Ok(())
    }
}

/// The probe of USB serial `serial` opened by the page.
fn open_link(page: &dyn Page, serial: &str) -> Result<Transport> {
    let (tx, rx) = channel();
    let (flow, stats, stop) = (
        Arc::new(Flow::default()),
        Arc::new(Stats::default()),
        Arc::new(AtomicBool::new(false)),
    );
    stats.inflight_min.store(u64::MAX, Ordering::Relaxed);
    let inlet = Inlet {
        tx: Arc::new(Mutex::new(Some(tx))),
        flow: flow.clone(),
        stats: stats.clone(),
        gaps: Default::default(),
        stop: stop.clone(),
    };
    let link: Arc<dyn Link> = Arc::from(page.open(serial, inlet)?);
    let shape = link.shape();
    stats.inflight_min.fetch_min(shape.depth as u64, Ordering::Relaxed);
    let (waits, closes) = (link.clone(), link.clone());
    let mut t = Transport::with_parts(
        rx,
        flow,
        Box::new(PageSink(link, shape.packet.max(1))),
        stop,
        None,
        "webusb",
        stats,
    )
    .waiting(Box::new(move |d| waits.wait(d)))
    .closing(move || closes.close());
    t.depth = shape.depth;
    t.urb_size = shape.transfer;
    t.bytes_per_s = Some(transport::usb_bytes_per_s("vendor", Some(speed_of(shape.packet))));
    Ok(t)
}

/// The driver of the probes a page may use, kind `oep` as a system's: oep:oep://UNIT_ID, oep:usb (the one there is).
pub struct WebOep {
    page: Arc<dyn Page>,
}

impl WebOep {
    pub fn new(page: Arc<dyn Page>) -> WebOep {
        WebOep { page }
    }

    /// The probe at `addr` among those the page may use, opened and confirmed (the probing rule).
    fn reach(&self, addr: &Address) -> Result<Host> {
        let probes = self.page.list()?;
        let serial = match addr {
            Address::Usb {
                unit,
                via: Via::Any | Via::Usb | Via::Bulk,
            } => probes
                .iter()
                .find(|p| p.serial.eq_ignore_ascii_case(unit))
                .map(|p| p.serial.clone())
                .ok_or_else(|| {
                    Error::NotFound(format!(
                        "oep://{unit}: not among the probes this page was given (choose it in the browser's list; is \
                         it plugged in?)"
                    ))
                })?,
            Address::UsbAny => match probes.as_slice() {
                [one] => one.serial.clone(),
                [] => return Err(Error::NotFound("no probe was given to this page".into())),
                many => {
                    return Err(Error::Value(format!(
                        "{} probes were given to this page ({}); not choosing one: name one as oep://<unit_id>",
                        many.len(),
                        many.iter().map(|p| p.serial.as_str()).collect::<Vec<_>>().join(", ")
                    )));
                }
            },
            _ => {
                return Err(Error::Value(
                    "a browser reaches a probe by its USB vendor interface only: oep://UNIT_ID or usb".into(),
                ));
            }
        };
        let hst = probe_link(open_link(self.page.as_ref(), &serial)?, false, None)?;
        acquire::checked(hst, addr)
    }
}

impl Driver for WebOep {
    fn kind(&self) -> &'static str {
        "oep"
    }
    fn about(&self) -> &'static str {
        "an OEP probe on USB, given to this page: oep:oep://UNIT_ID, oep:usb"
    }
    fn list(&self) -> wireskein_capture::Result<Vec<Found>> {
        let probes = self.page.list()?;
        let found = probes.into_iter().filter(|p| !p.serial.is_empty()).map(|p| {
            let unit = p.serial.to_ascii_lowercase();
            let mut facts = Map::new();
            facts.insert("unit_id".into(), json!(unit));
            facts.insert("ways".into(), json!(["vendor"]));
            facts.insert("vid_pid".into(), json!(format!("{:04x}:{:04x}", p.vid, p.pid)));
            if let Some(n) = &p.product {
                facts.insert("product".into(), json!(n));
            }
            Found {
                source: format!("oep:oep://{unit}"),
                label: crate::driver::label(&unit, p.product.as_deref()),
                facts,
            }
        });
        Ok(found.collect())
    }
    fn open(&self, address: &str, how: &Open) -> wireskein_capture::Result<Box<dyn Device>> {
        let addr = acquire::address_of(address)?;
        let kept = KeptSession::at(self.page.keeps());
        let held = Held::open_by(|a| self.reach(a), kept, &addr, address, &how.owner)
            .map_err(|e| acquire::probe_error(address, e))?;
        Ok(Box::new(OepDevice::holding(held)))
    }
}
