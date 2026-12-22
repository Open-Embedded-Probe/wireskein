//! One capture from a probe, put together (oep-client-python's `acquire`): the request in; the parts with their
//! losses, times and the probe's facts out. Logic channels (oep.fixture.logic): one-shot, repeat and stream, capture
//! format 0 and format 1's reductions, a trigger on a logic line, the glitch filter.

use crate::assemble::{self, AnalogChan, Chan, Feed, Format, Loss, Part, Spool, SpoolWorker};
use crate::blocks;
use crate::capture::{self, Calibration, Config, Group, Logic, Setting};
use crate::host::{self, ClockReading, Host};
use crate::link::Link;
use crate::msg::{self, Error, Result};
use crate::ratio::Ratio;
use crate::transport;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub use wireskein_capture::request::{ANALOG_TRIGGERS, Keep, Mode, REDUCTIONS, Request, TRIGGERS};
use wireskein_capture::tally::{Taker, Tally};
/// a stream's notifications: at least this much a frame, or after this long (core §10.3)
const STREAM_MIN_BYTES: u16 = 16384;
const STREAM_MAX_DELAY_MS: u32 = 20;
const STREAM_POLL: Duration = Duration::from_millis(200);
const LEASE_MS: u32 = 30_000;

pub use wireskein_capture::parts::Acquired;

/// How an OEP address's probe is reached (host guide §5.3: `?via=`): `Any` (none named) is the host's choice - its
/// USB device by its serial (vendor bulk, then HID, then its one CDC port), else DNS-SD.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Via {
    Any,
    Usb,
    Bulk,
    Hid,
    Cdc,
    Net,
}

/// Where a probe is: an OEP address (oep://UNIT_ID[?via=usb|bulk|hid|cdc|net|tcp:HOST:PORT|tty:PATH]), tcp://HOST:PORT
/// or a serial port's path.
#[derive(Debug, Clone, PartialEq)]
pub enum Address {
    /// found by its unit_id: on USB (its serial number) or by DNS-SD
    Usb { unit: String, via: Via },
    Tcp {
        host: String,
        port: u16,
        unit: Option<String>,
    },
    /// a serial port (a UART bridge or a CDC port by its path): COBS frames (transports §4)
    Serial { path: String, unit: Option<String> },
    /// tcp://HOST without a port (a short form, host guide §5.3): the port of the probe DNS-SD finds on that host
    TcpFind { host: String, text: String },
    /// a bare `usb` (a short form): the one probe on the project's VID:PID, whatever its unit_id
    UsbAny,
}

impl Address {
    /// The probe itself without its route (host guide §5.3), when its unit_id is known.
    pub fn place(&self) -> Option<String> {
        self.unit().map(|u| format!("oep://{u}"))
    }
    pub fn unit(&self) -> Option<&str> {
        match self {
            Address::Usb { unit, .. }
            | Address::Tcp { unit: Some(unit), .. }
            | Address::Serial { unit: Some(unit), .. } => Some(unit),
            _ => None,
        }
    }
}

fn host_port(s: &str, what: &str) -> Result<(String, u16)> {
    let (h, p) = s
        .rsplit_once(':')
        .ok_or_else(|| Error::Value(format!("{what}: HOST:PORT (a port is needed here)")))?;
    let port = p
        .parse::<u16>()
        .map_err(|_| Error::Value(format!("{what}: {p:?} is not a port")))?;
    let h = h.trim_start_matches('[').trim_end_matches(']');
    Ok((
        if h.is_empty() {
            "127.0.0.1".into()
        } else {
            h.to_string()
        },
        port,
    ))
}

/// tcp://HOST[:PORT] (oep-client-python's `link.tcp_address`): [v6]:PORT for an IPv6 address; HOST alone (or an
/// IPv6 address without brackets) has no port; HOST empty is 127.0.0.1.
fn tcp_short(text: &str) -> Result<Address> {
    let rest = text["tcp://".len()..].trim_end_matches('/');
    let (host, port) = if let Some(r) = rest.strip_prefix('[') {
        let (a, tail) = r.split_once(']').unwrap_or((r, ""));
        (a, tail.strip_prefix(':').unwrap_or(""))
    } else if rest.matches(':').count() == 1 {
        rest.split_once(':').expect("one colon")
    } else {
        (rest, "")
    };
    let host = if host.is_empty() { "127.0.0.1" } else { host }.to_string();
    if port.is_empty() {
        return Ok(Address::TcpFind {
            host,
            text: text.to_string(),
        });
    }
    let port = port
        .parse::<u16>()
        .map_err(|_| Error::Value(format!("{text}: {port:?} is not a port")))?;
    Ok(Address::Tcp { host, port, unit: None })
}

/// An address as oep-client-python's `open_host` takes it: an OEP address (oep://UNIT_ID[?via=...], host guide
/// §5.3), or a tool's short forms for a probe whose unit_id is not known - tcp://HOST[:PORT] (without a port, the one
/// DNS-SD finds on that host), a bare `usb` (the one probe on the project's VID:PID) and anything else a serial port by
/// its path (/dev/ttyACM0, /dev/cu.usbmodem...; COM3 on Windows). `tcp:...` and `usb:...` are refused
/// (an OEP address names them). Some always (the Option is for a form this client may leave to another).
pub fn parse_address(text: &str) -> Result<Option<Address>> {
    let Some(rest) = text
        .get(..6)
        .filter(|p| p.eq_ignore_ascii_case("oep://"))
        .map(|_| &text[6..])
    else {
        if text.starts_with("tcp://") {
            return tcp_short(text).map(Some);
        }
        if text == "usb" {
            return Ok(Some(Address::UsbAny));
        }
        if text.starts_with("tcp:") || text.starts_with("usb:") {
            return Err(Error::Value(format!(
                "{text}: name the probe as oep://<unit_id>[?via=net|usb|tcp:<host>:<port>] (host guide §5.3)"
            )));
        }
        return Ok(Some(Address::Serial {
            path: text.to_string(),
            unit: None,
        }));
    };
    let (place, query) = rest.split_once('?').unwrap_or((rest, ""));
    let unit = place.split('/').next().unwrap_or("").to_string();
    if unit.is_empty() || !unit.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.') {
        return Err(Error::Value(format!(
            "{text}: the place is <probe>[/<port>[/<target>]]"
        )));
    }
    if unit.to_ascii_lowercase().starts_with("x-") {
        return Err(Error::Value(format!(
            "{text}: an x- unit_id names no unit (core §7.5), so no probe is found by it"
        )));
    }
    let via = match query {
        "" => None,
        q => Some(
            q.strip_prefix("via=")
                .ok_or_else(|| Error::Value(format!("{text}: the only query is one via=<route> (host guide §5.3)")))?,
        ),
    };
    let named = |v| {
        Some(Address::Usb {
            unit: unit.clone(),
            via: v,
        })
    };
    Ok(match via {
        None => named(Via::Any),
        Some("usb") => named(Via::Usb),
        Some("bulk") => named(Via::Bulk),
        Some("hid") => named(Via::Hid),
        Some("cdc") => named(Via::Cdc),
        Some("net") => named(Via::Net),
        Some(v) if v.starts_with("tcp:") && v.len() > 4 => {
            let (host, port) = host_port(&v[4..], text)?;
            Some(Address::Tcp {
                host,
                port,
                unit: Some(unit),
            })
        }
        Some(v) if v.starts_with("tty:") && v.len() > 4 => Some(Address::Serial {
            path: v[4..].to_string(),
            unit: Some(unit),
        }),
        Some(v) => {
            return Err(Error::Value(format!(
                "{text}: via={v}: a route is one of usb, bulk, hid, cdc, net, tcp:<host>:<port> or tty:<path>"
            )));
        }
    })
}

/// The probing rule on a transport just opened (transports §3): confirm first, nothing else until a valid answer;
/// a serial port's confirms at the boot speed for port_speed_idle_ms + host_wait_add_ms first.
fn probe_link(t: transport::Transport, serial: bool, tcp: Option<(String, u16)>) -> Result<Host> {
    let quiet = !t.keeps_boundaries && !serial && !t.whole_frames;
    let mut link = if serial {
        let mut lk = Link::with_framing(t, crate::link::Framing::Cobs);
        lk.baud = Some(transport::BASE_BAUD);
        lk.judge.base_baud = Some(transport::BASE_BAUD);
        lk
    } else {
        Link::new(t)
    };
    if let Some((h, p)) = tcp.clone() {
        // transports §5: a connection whose framing broke is closed and opened again
        link.reopener = Some(Box::new(move || transport::open_tcp(&h, p)));
    }
    if quiet {
        // pushes of a session before may still come: they stop with its lease (transports §5)
        link.discard_until_quiet(Duration::from_millis(50), Duration::from_secs(61));
    }
    let mut hst = Host::new(link);
    hst.probing = true; // the probing rule: one confirm and its resend, no resync (transports §3)
    if serial {
        // transports §4: confirms at the boot speed for port_speed_idle_ms + host_wait_add_ms - a host that raised
        // the speed and died leaves the probe at that rate until it runs out
        hst.wait_boot_speed().map_err(|e| {
            Error::Runtime(format!(
                "no valid confirm answer ({e}); closed, nothing else sent (transports §3)"
            ))
        })?;
    }
    hst.confirm().map_err(|e| {
        Error::Runtime(format!(
            "no valid confirm answer ({e}); closed, nothing else sent (transports §3)"
        ))
    })?;
    hst.probing = false;
    if tcp.is_some() {
        // behind a broker: outlast its own retry towards the probe (oep-client-python's TCP_TIMEOUT)
        hst.link.timeout = Duration::from_secs(15);
    }
    Ok(hst)
}

/// A probe found by its unit_id as the USB serial: its ways in by `via` (vendor bulk, then HID, then its one CDC
/// port - oep-client-python's `_open_address`).
fn open_usb_ways(unit: &str, via: Via) -> Result<Host> {
    let info = transport::find_usb(unit)?;
    let (vid, pid) = (info.vendor_id(), info.product_id());
    let kinds: &[&str] = match via {
        Via::Bulk => &["vendor"],
        Via::Hid => &["hid"],
        Via::Cdc => &[],
        _ => &["vendor", "hid"],
    };
    let (mut errors, mut probed) = (vec![], false);
    for &k in kinds {
        let t = match k {
            "vendor" => {
                let plan = transport::urbs_planned(info.speed());
                transport::open_usb(&info, &plan)
            }
            _ => crate::hid::open_hid(&info),
        };
        let t = match t {
            Ok(mut t) => {
                t.bytes_per_s = Some(transport::usb_bytes_per_s(k, info.speed()));
                t
            }
            Err(e) => {
                errors.push(format!("{k}: {e}"));
                continue;
            }
        };
        match probe_link(t, false, None) {
            Ok(h) => return Ok(h),
            Err(e) => {
                errors.push(format!("{k}: {e}"));
                probed = true;
            }
        }
    }
    if !kinds.is_empty() && (probed || matches!(via, Via::Bulk | Via::Hid)) {
        let m = format!("no way in to {vid:04x}:{pid:04x}: {}", errors.join("; "));
        return Err(if probed { Error::Runtime(m) } else { Error::NotFound(m) });
    }
    let ports = if (vid, pid) == transport::PROJECT_VID_PID {
        transport::cdc_ports(unit)
    } else {
        vec![]
    };
    if ports.len() != 1 {
        return Err(Error::NotFound(format!(
            "oep://{unit}: {} CDC port(s) of this USB device to open{}",
            if ports.is_empty() {
                "no".to_string()
            } else {
                ports.len().to_string()
            },
            if ports.is_empty() {
                ""
            } else {
                ": name one with via=tty:<path>"
            }
        )));
    }
    let mut t = transport::open_serial(&ports[0], transport::BASE_BAUD)?;
    t.bytes_per_s = Some(transport::usb_bytes_per_s("cdc", info.speed()));
    probe_link(t, true, None)
}

/// One USB device on the project's VID:PID, whatever ways in it has (oep-client-python's `link.UsbProbe`): its USB
/// serial (the unit_id; None when it could not be read), its ways in (vendor, hid, cdc in that order), its CDC
/// serial ports and its USB location (bus-ports).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct UsbProbe {
    pub unit_id: Option<String>,
    pub ways: Vec<&'static str>,
    pub ports: Vec<String>,
    pub location: Option<String>,
}

impl std::fmt::Display for UsbProbe {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let who = match &self.unit_id {
            Some(u) => u.clone(),
            None => format!(
                "no USB serial (at {})",
                self.location.as_deref().unwrap_or("an unknown place")
            ),
        };
        let ways: Vec<String> = self
            .ways
            .iter()
            .map(|w| {
                if *w == "cdc" && !self.ports.is_empty() {
                    format!("cdc {}", self.ports.join(" "))
                } else {
                    w.to_string()
                }
            })
            .collect();
        let ways = if ways.is_empty() {
            "no way in".to_string()
        } else {
            ways.join(", ")
        };
        write!(f, "{who}: {ways}")
    }
}

/// Every USB device on the project's VID:PID (`link.usb_probes`), each once, with the device to open it by.
pub fn usb_probes() -> Result<Vec<(UsbProbe, nusb::DeviceInfo)>> {
    use nusb::MaybeFuture;
    let list = nusb::list_devices()
        .wait()
        .map_err(|e| Error::Io(format!("USB devices: {e}")))?;
    let mut out = vec![];
    for d in list {
        if (d.vendor_id(), d.product_id()) != transport::PROJECT_VID_PID {
            continue;
        }
        let has = |w: &str| {
            d.interfaces().any(|i| match w {
                "vendor" => {
                    (i.class(), i.subclass(), i.protocol())
                        == (
                            transport::VENDOR_CLASS,
                            transport::VENDOR_SUBCLASS,
                            transport::VENDOR_PROTOCOL,
                        )
                }
                "hid" => i.class() == 3,
                _ => i.class() == 2 || i.class() == 0x0A,
            })
        };
        let unit_id = d.serial_number().filter(|s| !s.is_empty()).map(str::to_string);
        let ports = unit_id.as_deref().map(transport::cdc_ports).unwrap_or_default();
        // bus-ports.ports: the bus as Linux numbers it (sysfs's "3-1.4"), else nusb's bus id (macOS: the location
        // id's top byte in hex; Windows: the root hub's place from its location paths)
        #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
        let location = (!d.port_chain().is_empty()).then(|| {
            #[cfg(target_os = "linux")]
            let bus = d.busnum().to_string();
            #[cfg(not(target_os = "linux"))]
            let bus = d.bus_id().to_string();
            let chain: Vec<String> = d.port_chain().iter().map(|p| p.to_string()).collect();
            format!("{bus}-{}", chain.join("."))
        });
        #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
        let location = None;
        let p = UsbProbe {
            ways: ["vendor", "hid", "cdc"].into_iter().filter(|w| has(w)).collect(),
            unit_id,
            ports,
            location,
        };
        out.push((p, d));
    }
    Ok(out)
}

/// How a bare `usb` opens what `usb_probes` found (`link._open_host`'s): one device with vendor bulk or HID by
/// those (Some(None): none found, the error says so), one with a CDC port only by that port (Err when it has
/// none or several), several: refused, not guessed.
pub fn choose_usb(probes: &[UsbProbe]) -> Result<std::result::Result<Option<usize>, String>> {
    let (vid, pid) = transport::PROJECT_VID_PID;
    if probes.len() > 1 {
        let list: Vec<String> = probes.iter().map(|p| p.to_string()).collect();
        return Err(Error::Value(format!(
            "{} probes on {vid:04x}:{pid:04x} ({}); not choosing one: name one as oep://<unit_id>",
            probes.len(),
            list.join("; ")
        )));
    }
    let Some(one) = probes.first() else {
        return Ok(Ok(None));
    };
    if one.ways.iter().any(|w| *w == "vendor" || *w == "hid") {
        return Ok(Ok(Some(0)));
    }
    match one.ports.len() {
        1 => Ok(Err(one.ports[0].clone())),
        0 => Err(Error::NotFound(format!(
            "the probe on {vid:04x}:{pid:04x} ({one}) has no serial port this host can open"
        ))),
        n => Err(Error::Value(format!(
            "the probe on {vid:04x}:{pid:04x} ({one}) has {n} serial ports: name one"
        ))),
    }
}

/// A bare `usb` opened (`link._open_host`): the one probe on the project's VID:PID by vendor bulk then HID, else its
/// one CDC port; none, or several, is said.
fn open_bare_usb() -> Result<Host> {
    let (vid, pid) = transport::PROJECT_VID_PID;
    let found = usb_probes()?;
    let probes: Vec<UsbProbe> = found.iter().map(|(p, _)| p.clone()).collect();
    match choose_usb(&probes)? {
        Ok(None) => Err(Error::NotFound(format!(
            "no way in to {vid:04x}:{pid:04x}: vendor: no USB device on {vid:04x}:{pid:04x}; hid: no USB device on \
             {vid:04x}:{pid:04x}; cdc: no serial port on {vid:04x}:{pid:04x}"
        ))),
        Ok(Some(k)) => {
            let (one, info) = &found[k];
            let mut errors = vec![];
            let mut probed = false;
            for kind in ["vendor", "hid"] {
                let t = match kind {
                    "vendor" => {
                        let plan = transport::urbs_planned(info.speed());
                        transport::open_usb(info, &plan)
                    }
                    _ => crate::hid::open_hid(info),
                };
                let t = match t {
                    Ok(mut t) => {
                        t.bytes_per_s = Some(transport::usb_bytes_per_s(kind, info.speed()));
                        t
                    }
                    Err(e) => {
                        errors.push(format!("{kind}: {e}"));
                        continue;
                    }
                };
                match probe_link(t, false, None) {
                    Ok(h) => return Ok(h),
                    Err(e) => {
                        errors.push(format!("{kind}: {e}"));
                        probed = true;
                    }
                }
            }
            let m = format!("no way in to {vid:04x}:{pid:04x}: {}", errors.join("; "));
            if probed {
                return Err(Error::Runtime(m));
            }
            Err(Error::NotFound(if one.ports.is_empty() {
                format!("{m}; cdc: no serial port on {vid:04x}:{pid:04x}")
            } else {
                // a raw CDC may sit beside vendor bulk / HID: only the one their describe declares is OEP
                format!(
                    "{m}; its serial port ({}) is not opened unless named: a CDC beside vendor bulk / HID is OEP only \
                     when their describe declares it",
                    one.ports.join(", ")
                )
            }))
        }
        Err(port) => probe_link(transport::open_serial(&port, transport::BASE_BAUD)?, true, None),
    }
}

/// Open the link to the probe at `addr` and confirm it (the probing rule, transports §3); an oep:// address's
/// unit_id checked against describe's.
pub fn open(addr: &Address) -> Result<Host> {
    let mut hst = match addr {
        Address::UsbAny => open_bare_usb()?,
        Address::TcpFind { host, text } => {
            let port = crate::discovery::port_of(host, Duration::from_secs(2))?.ok_or_else(|| {
                Error::NotFound(format!(
                    "{text}: no port given and no _oep._tcp probe found on {host} by DNS-SD; name it as \
                     tcp://{host}:PORT (the probe's port: a TCP probe need not advertise, transports §3; the reference \
                     probe listens on 7450)"
                ))
            })?;
            probe_link(transport::open_tcp(host, port)?, false, Some((host.clone(), port)))?
        }
        Address::Usb { unit, via: Via::Net } => {
            let (h, p) = crate::discovery::find_unit(unit)?;
            probe_link(transport::open_tcp(&h, p)?, false, Some((h, p)))?
        }
        Address::Usb { unit, via } => match open_usb_ways(unit, *via) {
            // not on USB: the host's next choice is DNS-SD
            Err(Error::NotFound(_)) if *via == Via::Any && transport::find_usb(unit).is_err() => {
                let (h, p) = crate::discovery::find_unit(unit)?;
                probe_link(transport::open_tcp(&h, p)?, false, Some((h, p)))?
            }
            r => r?,
        },
        Address::Tcp { host, port, .. } => {
            probe_link(transport::open_tcp(host, *port)?, false, Some((host.clone(), *port)))?
        }
        Address::Serial { path, .. } => probe_link(transport::open_serial(path, transport::BASE_BAUD)?, true, None)?,
    };
    if let Some(unit) = addr.unit() {
        let said = hst
            .describe(host::CORE_FN)?
            .into_iter()
            .find(|(t, _)| *t == host::TAG_UNIT_ID)
            .map(|(_, v)| String::from_utf8_lossy(&v).to_string());
        if said.as_deref().map(str::to_ascii_lowercase) != Some(unit.to_ascii_lowercase()) {
            return Err(Error::Runtime(format!(
                "the probe named as unit_id {unit} says unit_id {said:?} in describe; closed"
            )));
        }
    }
    Ok(hst)
}

/// ASCII case folded (names compare ignoring ASCII case).
fn fold(s: &str) -> String {
    s.to_ascii_lowercase()
}

/// The probe's channel numbers (valid for this boot) of lines named as kept in scripts: a channel name (fn 0's
/// channel_name, core §7.5; GPIO47) or a port's line label (host guide §5.3: S.N by its role, x035.swdio; S@P by the
/// target pin, x035@pb9) - acquire's `_channels`. ASCII case aside.
fn channel_ids(hst: &mut Host, lines: &[String]) -> Result<Vec<u16>> {
    let mut names: Vec<(String, u16)> = vec![];
    let mut shown = vec![];
    for (t, v) in hst.describe(host::CORE_FN).unwrap_or_default() {
        if t == host::TAG_CHANNEL_NAME && v.len() >= 2 {
            let name = String::from_utf8_lossy(&v[2..]).to_string();
            names.push((fold(&name), u16::from_le_bytes([v[0], v[1]])));
            shown.push(name);
        }
    }
    let mut labels: Option<Vec<(u16, String)>> = None;
    let mut out = vec![];
    for line in lines {
        if let Some((port, role, pin)) = crate::labels::parse_label(line) {
            if labels.is_none() {
                labels = Some(crate::labels::labels(hst)?);
            }
            let ls = labels.as_deref().unwrap_or_default();
            let ch = match (role, pin) {
                (Some(role), _) => crate::labels::line_from_labels(ls, role, port),
                (None, Some(pin)) => crate::labels::pin_from_labels(ls, pin, port),
                (None, None) => None,
            };
            let Some(ch) = ch else {
                return Err(Error::Value(format!(
                    "{line}: no channel carries that label (host guide §5.3)"
                )));
            };
            out.push(ch);
            continue;
        }
        let found: Vec<u16> = names
            .iter()
            .filter(|(n, _)| *n == fold(line))
            .map(|(_, c)| *c)
            .collect();
        if found.len() != 1 {
            let known = shown.iter().take(8).cloned().collect::<Vec<_>>().join(", ")
                + if shown.len() > 8 { ", ..." } else { "" };
            return Err(Error::Value(format!(
                "{line}: {} of that name (the probe's channel names: {}; or a line label S.N)",
                if found.is_empty() {
                    "no channel"
                } else {
                    "several channels"
                },
                if known.is_empty() { "none".to_string() } else { known }
            )));
        }
        out.push(found[0]);
    }
    Ok(out)
}

/// What the probe says about itself (describe of fn 0), its boot_id and address.
fn probe_info(hst: &mut Host, boot_id: Option<u32>, addr: &Address) -> Map<String, Value> {
    let mut info = Map::new();
    for (t, v) in hst.describe(host::CORE_FN).unwrap_or_default() {
        let key = match t {
            host::TAG_CHIP => "chip",
            host::TAG_MODEL => "model",
            host::TAG_FIRMWARE => "firmware",
            host::TAG_UNIT_ID => "unit_id",
            _ => continue,
        };
        if !info.contains_key(key) {
            info.insert(key.into(), json!(String::from_utf8_lossy(&v).trim_end_matches('\0')));
        }
    }
    if let Some(b) = boot_id {
        info.insert("boot_id".into(), json!(b));
    }
    if let Some(p) = addr.place() {
        info.insert("address".into(), json!(p));
    } else if let Some(u) = info.get("unit_id").and_then(|v| v.as_str()).filter(|u| !u.is_empty()) {
        info.insert("address".into(), json!(format!("oep://{u}")));
    }
    info
}

/// meta.probe.clock: each reading, and the probe clock's rate against the host's when both are of one boot.
fn clock_info(before: Option<ClockReading>, after: Option<ClockReading>) -> Map<String, Value> {
    let mut out = Map::new();
    // the host's wall clock at each reading: the monotonic clock's offset from it now (within microseconds; a wall
    // clock stepped during the capture moves both readings alike)
    let wall = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as i128 - crate::host::monotonic_ns())
        .ok();
    for (name, r) in [("before", before), ("after", after)] {
        if let Some(r) = r {
            let mut v = json!({"host_ns": r.host_ns() as i64, "uptime_ns": r.uptime_ns, "boot_id": r.boot_id,
                               "uncertainty_ns": r.uncertainty_ns() as i64});
            if let Some(off) = wall {
                v["unix_ns"] = json!((r.host_ns() + off) as i64);
            }
            out.insert(name.into(), v);
        }
    }
    if let (Some(b), Some(a)) = (before, after)
        && b.boot_id == a.boot_id
    {
        let host_d = (a.host_ns() - b.host_ns()) as f64;
        let probe_d = a.uptime_ns as f64 - b.uptime_ns as f64;
        if host_d > 0.0 {
            out.insert("rate_ppm".into(), json!((probe_d / host_d - 1.0) * 1e6));
            out.insert(
                "rate_ppm_uncertainty".into(),
                json!((b.uncertainty_ns() + a.uncertainty_ns()) as f64 / host_d * 1e6),
            );
        }
    }
    out
}

fn round3(x: f64) -> f64 {
    wireskein_io::pyfmt::round_n(x, 3)
}

/// meta.probe.link: how the link went; `oneshot`: a one-shot's (a serial port's rate is said there, as acquire says it).
fn link_info(hst: &Host, open_s: f64, read_bytes: u64, read_s: f64, oneshot: bool) -> Map<String, Value> {
    let mut out = Map::new();
    out.insert("open_s".into(), json!(round3(open_s)));
    out.insert("read_bytes".into(), json!(read_bytes));
    out.insert("read_s".into(), json!(round3(read_s)));
    let t = &hst.link.t;
    out.insert("reader".into(), json!(t.reader));
    // port_speed (acquire's _link_info): what was asked, the rate in force, each trial, what the record skipped
    let sp = &hst.speed;
    if !sp.asked.is_empty() {
        out.insert("asked".into(), json!(sp.asked));
    }
    if let Some(r) = &sp.report {
        r.link_fields(&mut out);
    }
    if oneshot {
        if sp.remembered {
            out.insert("remembered".into(), json!(true));
        }
        if !out.contains_key("rate") {
            if let Some(b) = hst.link.judge.base_baud {
                out.insert("rate".into(), json!(b)); // nothing tried: the boot speed
                out.insert("raised".into(), json!(false));
            } else if sp.by_record && t.port_path.is_none() {
                out.insert("rate".into(), json!(0));
                out.insert("why".into(), json!("the link is not a serial port this host opened"));
            }
        }
    }
    if hst.link.baud.is_some() {
        out.insert("broken".into(), json!(hst.link.corrupt));
    }
    if t.depth > 0 {
        out.insert("usb".into(), usb_report(t));
    }
    if !oneshot {
        out.insert("flow".into(), t.flow.report());
    }
    out
}

/// meta.probe.link.usb: the IN transfers (their size and depth, and how they were chosen within usbfs's limit, §92),
/// the gaps between them in the stream (the longest, where, and the longest few with the host's clock and what was
/// queued: a host that stopped taking them back shows there), and usbfs's refusals for room (ENOMEM) tried again.
fn usb_report(t: &transport::Transport) -> Value {
    use std::sync::atomic::Ordering::Relaxed;
    let s = &t.stats;
    let ms = |us: u64| round3(us as f64 / 1000.0);
    let mut v = json!({"urb_size": t.urb_size, "depth": t.depth, "transfers": s.transfers.load(Relaxed),
                       "inflight_min": s.inflight_min.load(Relaxed),
                       "gap_max_ms": ms(s.gap_max_us.load(Relaxed)),
                       "gap_max_at_ms": ms(s.gap_max_at_us.load(Relaxed)),
                       "gap_max_after": s.gap_max_after.load(Relaxed),
                       "gap_tail_ms": ms(s.gap_tail_us.load(Relaxed)),
                       "held": s.held.load(Relaxed)});
    if let Some(p) = &t.plan {
        v["usbfs_limit_mb"] = json!(p.usbfs_limit_mb);
        v["urb_budget"] = json!(p.budget);
        v["plan"] = json!(p.why);
    }
    let gaps: Vec<Value> = s
        .gaps()
        .iter()
        .map(|g| {
            json!({"ms": ms(g.us), "at_ms": ms(g.at_us), "unix_ms": g.unix_ms, "after": g.after,
                   "inflight_before": g.inflight_before, "inflight_after": g.inflight_after})
        })
        .collect();
    if !gaps.is_empty() {
        v["gaps"] = json!(gaps);
    }
    let (ri, ro, given) = (
        s.no_room_in.load(Relaxed),
        s.no_room_out.load(Relaxed),
        s.no_room_given_up.load(Relaxed),
    );
    if ri + ro + given > 0 {
        v["no_room"] = json!({"in_again": ri, "out_again": ro, "given_up": given,
                              "wait_ms": ms(s.no_room_wait_us.load(Relaxed))});
    }
    let refused = s.refused_at_start.load(Relaxed);
    if refused > 0 {
        v["refused_at_start"] = json!(refused);
    }
    if let Some(f) = s.failed() {
        v["failed"] = json!(f);
    }
    v
}

/// A configure item for people (the probe names the TLV it refused with its tag as sent).
fn what(tag: Option<u8>) -> String {
    match tag.map(|t| t & 0x7F) {
        Some(capture::T_TRIGGER) => "a trigger".into(),
        Some(capture::T_PRETRIGGER) => "a pretrigger".into(),
        Some(0x02) => "this rate (outside the probe's rate range for this track: ask a lower --rate)".into(),
        Some(0x01) => "this mode (--mode: the probe does not take it on this track)".into(),
        Some(capture::T_FORMAT) => {
            "this data format (NAME=ID/D: the probe keeps a line as its changes only in some modes)".into()
        }
        Some(capture::T_TRIGGER_OPTS) => "these trigger options (--arm now)".into(),
        Some(t) => format!("configure item 0x{t:02x}"),
        None => "configure item None".into(),
    }
}

/// configure's answer, a refusal, or no query on this probe (OEP v1: query is optional).
enum Asked {
    Took(Box<Config>),
    Refused(Error),
    NoQuery,
}

/// configure on `track`; a refusal (unsupported, naming the TLV) in one line (acquire's `_configure`).
fn configure_on(
    hst: &mut Host,
    track: &mut Logic,
    s: &Setting,
    target: &str,
    what_: &str,
    most_said: bool,
) -> Result<Config> {
    match track.configure(hst, s, false) {
        Ok(c) => Ok(c),
        Err(e) if e.is_rejected(msg::UNSUPPORTED) => Err(Error::Runtime(format!(
            "probe {target} cannot capture {what_} with {}{}",
            what(e.unsupported_tag()),
            if most_said {
                said_most(hst, track, s, &e)
            } else {
                String::new()
            }
        ))),
        Err(e @ Error::Rejected(..)) if !s.carriage.is_empty() => Err(Error::Runtime(format!(
            "probe {target} cannot capture {what_} with lines kept as their changes (NAME=ID/D, capture format 1) this \
             way: {e} - the probe has not the room for it here; without /D the lines go as samples"
        ))),
        Err(e) => Err(e),
    }
}

/// configure's query (the same rules, nothing set).
fn query_on(hst: &mut Host, track: &mut Logic, s: &Setting) -> Result<Asked> {
    match track.configure(hst, s, true) {
        Ok(c) => Ok(Asked::Took(Box::new(c))),
        Err(e) if e.is_rejected(msg::UNKNOWN_OPERATION) => Ok(Asked::NoQuery),
        Err(e @ Error::Rejected(..)) => Ok(Asked::Refused(e)),
        Err(e) => Err(e),
    }
}

/// For a refused pretrigger: the most this setting takes, as words; else "".
fn said_most(hst: &mut Host, track: &mut Logic, s: &Setting, e: &Error) -> String {
    if e.unsupported_tag().map(|t| t & 0x7F) != Some(capture::T_PRETRIGGER) || !s.pretrigger.is_some_and(|p| p > 0) {
        return String::new();
    }
    match most_pretrigger_on(hst, track, s) {
        Some(m) => format!(
            " (at most {m} samples before the trigger here, of {})",
            s.samples.unwrap_or(0)
        ),
        None => String::new(),
    }
}

/// The largest pretrigger the probe takes with these settings, by query and bisection.
fn most_pretrigger_on(hst: &mut Host, track: &mut Logic, s: &Setting) -> Option<u64> {
    let mut q = s.clone();
    let mut ask = |p: u64, l: &mut Logic, h: &mut Host| -> Option<bool> {
        q.pretrigger = Some(p);
        match l.configure(h, &q, true) {
            Ok(_) => Some(true),
            Err(e) if e.is_rejected(msg::UNKNOWN_OPERATION) => None,
            Err(_) => Some(false),
        }
    };
    let mut hi = s.pretrigger? - 1;
    if hi < 1 || !ask(1, track, hst)? {
        return None;
    }
    let mut lo = 1;
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if ask(mid, track, hst)? {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    Some(lo)
}

struct Run<'a> {
    hst: Host,
    /// the logic track (a stand-in of fn 0, never used, when only analog lines are captured)
    logic: Logic,
    /// the analog track, its lines' names and channels, its frontends' ranges (describe)
    an: Option<Logic>,
    anames: Vec<String>,
    aids: Vec<u16>,
    req: &'a Request,
    target: String,
    names: Vec<String>,
    ids: Vec<u16>,
    probe: Map<String, Value>,
    open_s: f64,
    clock_before: Option<ClockReading>,
    /// the analog describe's frontends: number -> its measurable range
    frontends: BTreeMap<u8, Value>,
    /// the caller's: a stream stopped early, how it goes heard
    ctl: wireskein_capture::Ctl,
}

impl Run<'_> {
    fn configure(&mut self, s: &Setting, what_: &str) -> Result<Config> {
        let mode_none = s.mode == capture::ONE_SHOT;
        configure_on(&mut self.hst, &mut self.logic, s, &self.target, what_, mode_none)
    }

    fn note_used(&mut self, c: &Config) {
        if let Some(ns) = c.glitch_used {
            self.probe.insert("glitch_filter_ns".into(), json!(ns));
        }
        if let Some(h) = c.hysteresis_used {
            self.probe.insert("input_hysteresis".into(), json!(h));
        }
    }

    fn setting(&self, mode: u8) -> Setting {
        let req = self.req;
        let trigger = req.trigger.as_ref().map(|(name, kind)| {
            let role = self.names.iter().position(|n| n == name).unwrap_or(0) as u8;
            let (ty, v) = match kind.as_str() {
                "high" => (capture::TRIGGER_LEVEL, 1),
                "low" => (capture::TRIGGER_LEVEL, 0),
                "rise" => (capture::TRIGGER_EDGE, 0),
                "fall" => (capture::TRIGGER_EDGE, 1),
                _ => (capture::TRIGGER_EDGE, 2),
            };
            (ty, role, v)
        });
        let carriage = req
            .resolution
            .iter()
            .map(|(n, (m, d))| {
                let role = self.names.iter().position(|x| x == n).unwrap_or(0);
                (role, (blocks::carriage_of(m).unwrap_or(blocks::SAMPLE), *d as usize))
            })
            .collect();
        let trigger_opts = match mode {
            capture::REPEAT if trigger.is_some() => Some((if req.arm_now { 0 } else { 1 }, 1)),
            _ if req.arm_now && trigger.is_some() => Some((0, 0)),
            _ => None,
        };
        Setting {
            mode,
            rate: req.rate_hz,
            samples: (mode != capture::STREAMING).then_some(req.samples),
            segments: (mode == capture::REPEAT).then_some(req.segments.unwrap_or(1)),
            trigger: if mode == capture::STREAMING { None } else { trigger },
            pretrigger: req.pretrigger,
            trigger_opts,
            carriage,
            roles: (0..self.names.len()).collect(),
            glitch_filter_ns: req.glitch_filter_ns,
            input_hysteresis: req.input_hysteresis,
            frontends: vec![],
            ..Setting::default()
        }
    }

    fn format(c: &Config) -> Format {
        match c.blocks() {
            Some(b) => Format::Blocks(std::sync::Arc::new(b)),
            None => Format::Packed {
                width: c.width,
                positions: c.positions.clone(),
            },
        }
    }

    fn generation(&mut self) {
        let mut g = Map::new();
        if let Some(x) = self.logic.generation.filter(|_| !self.names.is_empty()) {
            g.insert("logic".into(), json!(x));
        }
        if let Some(x) = self.an.as_ref().and_then(|a| a.generation) {
            g.insert("analog".into(), json!(x));
        }
        if !g.is_empty() {
            self.probe.insert("generation".into(), Value::Object(g));
        }
    }

    fn clock_after(&mut self) {
        let after = self.hst.clock_best(4).ok();
        let c = clock_info(self.clock_before, after);
        if !c.is_empty() {
            self.probe.insert("clock".into(), Value::Object(c));
        }
    }

    fn base_meta(&self) -> Map<String, Value> {
        let mut m = Map::new();
        let pc: Map<String, Value> = self
            .names
            .iter()
            .zip(&self.ids)
            .map(|(n, i)| (n.clone(), json!(i)))
            .collect();
        m.insert("probe_channels".into(), Value::Object(pc));
        m
    }

    fn oneshot(&mut self) -> Result<Acquired> {
        let s = self.setting(capture::ONE_SHOT);
        let cfg = self.configure(&s, "logic")?;
        self.note_used(&cfg);
        let logic_force = capture::offers_force(&mut self.hst, self.logic.fn_);
        self.logic.start(&mut self.hst)?;
        let trig = self.req.trigger.as_ref().map(|(n, k)| format!("{n}:{k}"));
        let force = self.ctl.force_flag();
        let segs = self.logic.wait(
            &mut self.hst,
            Duration::from_secs_f64(self.req.timeout_s),
            trig.as_deref(),
            logic_force.then_some(&*force),
        )?;
        let seg = *segs
            .first()
            .ok_or_else(|| Error::Runtime("the probe finished without a segment".into()))?;
        let t_read = Instant::now();
        let data = self.logic.read(
            &mut self.hst,
            seg.position,
            cfg.segment_bytes(seg.samples),
            if seg.generation != 0 {
                seg.generation
            } else {
                self.logic.generation.unwrap_or(0)
            },
        )?;
        let read_s = t_read.elapsed().as_secs_f64();
        self.probe.insert(
            "link".into(),
            Value::Object(link_info(&self.hst, self.open_s, data.len() as u64, read_s, true)),
        );
        self.clock_after();
        let mut meta = self.base_meta();
        meta.insert("start_ns".into(), json!(seg.start_ns));
        meta.insert("start_uncertainty_ns".into(), json!(seg.start_uncertainty_ns));
        if seg.flags & capture::SEGMENT_SLIPPED != 0 {
            meta.insert("time_base_slipped".into(), json!(true));
        }
        if let Some(t) = seg.trigger_index {
            meta.insert("trigger_tick".into(), json!(t));
        }
        let fmt = Self::format(&cfg);
        let chans = assemble::segment_channels(&fmt, &data, seg.samples, &self.names, &self.ids)?;
        if let Some(b) = cfg.blocks() {
            self.probe.insert(
                "data".into(),
                json!({"format": cfg.format, "block": cfg.block, "bytes": data.len(),
                       "expected_bytes": b.segment_bytes(seg.samples as usize),
                       "format0_bytes": (seg.samples * self.names.len() as u64).div_ceil(8)}),
            );
        }
        self.generation();
        meta.insert("probe".into(), Value::Object(std::mem::take(&mut self.probe)));
        Ok(Acquired {
            tick_hz: cfg.rate,
            channels: chans,
            meta,
            parts: None,
            lost: vec![],
            layout: "timeline".into(),
            temp_dir: None,
            samples: Some(seg.samples),
        })
    }

    fn repeat(&mut self) -> Result<Acquired> {
        let s = self.setting(capture::REPEAT);
        let cfg = self.configure(&s, "logic in repeat")?;
        self.note_used(&cfg);
        let req = self.req;
        let want = req.segments.unwrap_or(1) as usize;
        let rate = cfg.rate;
        if cfg.segments > 0 {
            self.probe.insert("repeat".into(), json!({"ring": cfg.segments}));
        }
        let fmt = Self::format(&cfg);
        let t0 = Instant::now();
        let (mut parts, mut nxt, mut first_ns, mut received): (Vec<Part>, u32, Option<u64>, u64) = (vec![], 0, None, 0);
        let mut prev: Option<(i64, u64)> = None;
        let logic_force = capture::offers_force(&mut self.hst, self.logic.fn_);
        self.logic.start(&mut self.hst)?;
        let out: Result<()> = (|| {
            let (mut last, mut kept) = (Instant::now(), Instant::now());
            while parts.len() < want {
                if kept.elapsed() >= Duration::from_secs(1) && self.hst.session.is_some() {
                    self.hst.keepalive()?;
                    kept = Instant::now();
                }
                let st = self.logic.status(&mut self.hst)?;
                if st.state == capture::STATE_ERROR {
                    return Err(Error::Failed(format!(
                        "the capture stopped with an error ({})",
                        st.error_name()
                    )));
                }
                // force: the waiting segment triggers now (the probe does nothing when it does not wait)
                if st.state == capture::STATE_WAITING && logic_force && self.ctl.take_force() {
                    self.logic.force(&mut self.hst)?;
                }
                let ready: Vec<capture::Segment> = if st.serial_done > nxt {
                    self.logic
                        .segments(&mut self.hst, nxt)?
                        .into_iter()
                        .filter(|x| x.serial < st.serial_done)
                        .collect()
                } else {
                    vec![]
                };
                if ready.is_empty() {
                    if last.elapsed().as_secs_f64() > req.timeout_s {
                        let w = match &req.trigger {
                            Some((n, k)) => format!("no trigger ({n}:{k})"),
                            None => "no segment".into(),
                        };
                        return Err(Error::Timeout(format!(
                            "{w} within {} s (--timeout) after {} of {want} segments",
                            crate::fmt_g(req.timeout_s),
                            parts.len()
                        )));
                    }
                    std::thread::sleep(Duration::from_millis(2));
                    continue;
                }
                let mut ready = ready;
                ready.sort_by_key(|x| x.serial);
                for seg in ready {
                    if parts.len() == want {
                        break;
                    }
                    let g = if seg.generation != 0 {
                        seg.generation
                    } else {
                        self.logic.generation.unwrap_or(0)
                    };
                    let data = self
                        .logic
                        .read(&mut self.hst, seg.position, cfg.segment_bytes(seg.samples), g)?;
                    received += data.len() as u64;
                    self.logic.release(&mut self.hst, seg.serial, g)?;
                    nxt = seg.serial.wrapping_add(1);
                    let chans = assemble::segment_channels(&fmt, &data, seg.samples, &self.names, &self.ids)?;
                    let mut meta = Map::new();
                    meta.insert("start_ns".into(), json!(seg.start_ns));
                    meta.insert("start_uncertainty_ns".into(), json!(seg.start_uncertainty_ns));
                    if let Some(t) = seg.trigger_index {
                        meta.insert("trigger_tick".into(), json!(t));
                    }
                    if seg.flags & capture::SEGMENT_SLIPPED != 0 {
                        meta.insert("time_base_slipped".into(), json!(true));
                    }
                    let f = *first_ns.get_or_insert(seg.start_ns);
                    let tick0 = match prev {
                        Some((t, n)) if req.trigger.is_none() && seg.flags & capture::SEGMENT_GAP == 0 => t + n as i64,
                        _ => assemble::round_div(
                            (seg.start_ns as i128 - f as i128) * rate.0 as i128,
                            1_000_000_000 * rate.1 as i128,
                        ) as i64,
                    };
                    prev = Some((tick0, seg.samples));
                    parts.push(Part {
                        channels: chans,
                        meta,
                        tick0: Some(tick0),
                        samples: Some(seg.samples),
                    });
                }
                last = Instant::now();
            }
            Ok(())
        })();
        let _ = self.logic.stop(&mut self.hst);
        out?;
        let read_s = t0.elapsed().as_secs_f64();
        self.probe.insert(
            "link".into(),
            Value::Object(link_info(&self.hst, self.open_s, received, read_s, false)),
        );
        self.clock_after();
        self.generation();
        let mut meta = self.base_meta();
        meta.insert("probe".into(), Value::Object(std::mem::take(&mut self.probe)));
        let mut rep = json!({"segments": parts.len(), "triggered": req.trigger.is_some()});
        if req.trigger.is_some() {
            let without: Vec<usize> = parts
                .iter()
                .enumerate()
                .filter(|(_, p)| !p.meta.contains_key("trigger_tick"))
                .map(|(k, _)| k)
                .collect();
            if !without.is_empty() {
                rep["without_trigger"] = json!(without);
            }
        }
        meta.insert("repeat".into(), rep);
        Ok(Acquired {
            tick_hz: rate,
            channels: parts[0].channels.clone(),
            meta,
            parts: Some(parts),
            lost: vec![],
            layout: if req.trigger.is_some() { "segments" } else { "timeline" }.into(),
            temp_dir: None,
            samples: None,
        })
    }

    fn stream(&mut self) -> Result<Acquired> {
        let s = self.setting(capture::STREAMING);
        let cfg = self.configure(&s, "logic")?;
        self.note_used(&cfg);
        if let Some(b) = cfg.stream_buffer {
            self.probe.insert(
                "stream_buffer".into(),
                json!({"bytes": b, "tolerable_delay_s": cfg.tolerable_delay_s()}),
            );
        }
        if let Some(r) = cfg.data_rate.filter(|&r| r > 0 && self.an.is_none()) {
            self.probe.insert("data_rate".into(), json!(r));
        }
        // logic and analog: both streamed in one group (capture §4.1)
        let acfg = match self.an.is_some() {
            true => {
                let a = self.analog_setting(capture::STREAMING, None, None);
                let an = self.an.as_mut().expect("analog");
                Some(configure_on(&mut self.hst, an, &a, &self.target, "analog", false)?)
            }
            false => None,
        };
        // a tally keeps nothing on disk (`Keep::Losses`)
        if self.req.keep == Keep::Losses {
            return self.stream_into(&cfg, acfg.as_ref(), None);
        }
        let base = self.req.spool_dir.clone().unwrap_or_else(std::env::temp_dir);
        let dir = make_temp_dir(&base, ".oep-acquire-stream-")?;
        let out = self.stream_into(&cfg, acfg.as_ref(), Some(&dir));
        if out.is_err() {
            let _ = std::fs::remove_dir_all(&dir);
        }
        out
    }

    /// A stream collected and put together in `dir` (None: tallied, nothing kept, `Keep::Losses`); with `acfg`, the
    /// analog track streamed beside it in one group (acquire's `_group_stream_result`). The session is kept alive a
    /// second at a time from the start to the end, while the stream is put together after it too (`Keeper`, §91: a
    /// slow disk's split of a long stream outlasted the lease). A failure part way (the link gone, the probe refusing
    /// a request) keeps what was taken: the record is made of it, the failure a loss there that stopped the stream
    /// (and meta.stream.failed); only with nothing taken is it the capture's error.
    fn stream_into(&mut self, cfg: &Config, acfg: Option<&Config>, dir: Option<&std::path::Path>) -> Result<Acquired> {
        let req = self.req;
        let format = Self::format(cfg);
        let bits = match &format {
            Format::Packed { width, .. } => Some(*width),
            Format::Blocks(_) => None,
        };
        let mut spool: Taker = match dir {
            None => Taker::Tally(Tally::new(self.names.clone(), bits, req.on_loss_stop)),
            // the spool's backlog counted with the transport's: its IN side sees the whole of it
            Some(dir) => Taker::Spool(SpoolWorker::start_with(
                Spool::new(
                    self.names.clone(),
                    self.ids.clone(),
                    cfg.rate,
                    format,
                    req.on_loss_stop,
                    Some(dir),
                ),
                self.hst.link.t.flow.clone(),
            )),
        };
        // a watcher (a window drawing the stream as it comes) told what the spool puts together at each poll
        spool.watch(&self.ctl);
        let mut col = Collector::default();
        let fn_ = self.logic.fn_;
        let mut ag = Received::default();
        let mut group = match acfg {
            Some(_) => {
                let mut g = Group::new(&mut self.hst)?;
                let afn = self.an.as_ref().expect("analog").fn_;
                g.bind(&mut self.hst, &[fn_, afn], &[])?;
                Some(g)
            }
            None => None,
        };
        let afn = self.an.as_ref().map(|a| a.fn_).unwrap_or(0);
        // the analog calibration read before the start, as acquire does
        let calib = match (group.is_some(), self.an.as_mut()) {
            (true, Some(an)) => Some(an.calibration(&mut self.hst)?),
            _ => None,
        };
        self.hst.subscribe(fn_, STREAM_MIN_BYTES, STREAM_MAX_DELAY_MS)?;
        if let Some(g) = group.as_mut() {
            self.hst.subscribe(afn, STREAM_MIN_BYTES, STREAM_MAX_DELAY_MS)?;
            let an = self.an.as_mut().expect("analog");
            g.start(&mut self.hst, &mut [&mut self.logic, an])?;
        } else {
            self.logic.start(&mut self.hst)?;
        }
        // the USB gaps are the stream's from here to its last byte (not the answers after it, §92)
        self.hst.link.t.stats.stream_begins();
        let t_read = Instant::now();
        let deadline = t_read + Duration::from_secs_f64(req.duration_s.unwrap_or(0.0));
        let mut keeper = Keeper::new();
        let collected: Result<()> = (|| {
            while Instant::now() < deadline {
                let slice = STREAM_POLL.min(deadline.saturating_duration_since(Instant::now()));
                let end = Instant::now() + slice;
                while Instant::now() < end {
                    self.hst.pump(Duration::from_millis(20), true)?;
                    col.take(&mut self.hst.link, fn_, self.logic.generation, &mut spool)?;
                    if let Some(an) = self.an.as_ref().filter(|_| group.is_some()) {
                        ag.collect(&mut self.hst.link, afn, an.generation)?;
                    }
                    if keeper.due() {
                        keeper.keep(&mut self.hst)?;
                    }
                }
                spool.work()?;
                self.ctl.tell(&wireskein_capture::Progress {
                    stage: wireskein_capture::driver::Stage::Taking,
                    elapsed_s: t_read.elapsed().as_secs_f64(),
                    bytes: col.bytes,
                    of_bytes: None,
                    backlog: self.hst.link.t.flow.backlog(),
                    losses: spool.lost_any() as usize,
                });
                if req.on_loss_stop && (spool.lost_any() || ag.lost()) {
                    break;
                }
                if self.ctl.stopped() {
                    break;
                }
            }
            Ok(())
        })();
        // a failure part way: what came before it is kept, the failure said as a loss that stopped the stream
        let mut failure: Option<Error> = collected.err();
        let stopped = match group.as_mut() {
            Some(g) => g.stop(&mut self.hst),
            None => self.logic.stop(&mut self.hst),
        };
        if let Err(e) = stopped {
            failure.get_or_insert(e);
        }
        // the rest, up to the last byte captured (status's write position); not after a failure (the link may be
        // gone: nothing more is asked of it)
        let mut st: Option<capture::Status> = None;
        if failure.is_none() {
            let rest: Result<capture::Status> = (|| {
                let st = self.logic.status(&mut self.hst)?;
                let error = st.state == capture::STATE_ERROR;
                let fin = Instant::now()
                    + if error {
                        Duration::from_millis(100)
                    } else {
                        Duration::from_secs(5)
                    };
                while Instant::now() < fin {
                    if !error && col.end.is_some_and(|e| e >= st.write_pos) {
                        break;
                    }
                    self.hst.pump(Duration::from_millis(20), true)?;
                    col.take(&mut self.hst.link, fn_, self.logic.generation, &mut spool)?;
                    if keeper.due() {
                        keeper.keep(&mut self.hst)?;
                    }
                }
                Ok(st)
            })();
            match rest {
                Ok(s) => st = Some(s),
                Err(e) => failure = Some(e),
            }
        }
        let mut analog_end = None;
        if let Some(g) = group.as_mut().filter(|_| failure.is_none()) {
            let an = self.an.as_mut().expect("analog");
            let ended: Result<capture::Status> = (|| {
                finish_received(&mut self.hst, an, &mut ag)?;
                g.bind(&mut self.hst, &[], &[])?;
                an.status(&mut self.hst)
            })();
            match ended {
                Ok(s) => analog_end = Some(s),
                Err(e) => failure = Some(e),
            }
        }
        self.hst.link.t.stats.stream_ends();
        let read_s = t_read.elapsed().as_secs_f64();
        if failure.is_none() {
            match self.logic.status(&mut self.hst) {
                Ok(s) => st = Some(s),
                Err(e) => failure = Some(e),
            }
        }
        let error = st.as_ref().is_some_and(|s| s.state == capture::STATE_ERROR);
        let write_pos = st.as_ref().filter(|_| error).map(|s| s.write_pos);
        // put together (a long stream's split on a slow disk takes tens of seconds) with the session kept alive
        let taken = kept_while(&mut self.hst, &mut keeper, move || spool.finish(write_pos))?;
        let (parts, mut lost) = (taken.parts, taken.lost);
        let mut drops_line = String::new();
        for (name, v) in st.iter().flat_map(|s| s.named.iter()) {
            if name == capture::CAPTURE_DROPS {
                if let Some(d) = drops(v) {
                    drops_line = ["no_stage_bytes", "unqueued_bytes", "dma_overruns", "queue_overflows"]
                        .iter()
                        .filter_map(|k| {
                            d.get(*k)
                                .and_then(|x| x.as_u64())
                                .filter(|&x| x > 0)
                                .map(|x| format!("{k} {x}"))
                        })
                        .collect::<Vec<_>>()
                        .join(", ");
                    self.probe.insert("drops".into(), Value::Object(d));
                }
            } else if name == capture::CAPTURE_SPILL && v.len() == 44 {
                let q = |i: usize| u64::from_le_bytes(v[i..i + 8].try_into().expect("8"));
                let d = |i: usize| u32::from_le_bytes(v[i..i + 4].try_into().expect("4")) as u64;
                let (gap, hz) = (d(36), d(40));
                self.probe.insert(
                    "spill".into(),
                    json!({"in_bytes": q(0), "in_cycles": q(8), "out_bytes": q(16), "out_cycles": q(24),
                           "overruns_with_room": d(32), "harvest_gap_max_cycles": gap, "cpu_hz": hz,
                           "harvest_gap_max_us": if hz > 0 { Some(gap as f64 / hz as f64 * 1e6) } else { None }}),
                );
            }
        }
        let received = col.bytes + ag.data.len() as u64;
        // the bytes the probe wrote that did not come (not known after a failure: the failure says it)
        let tail = st
            .as_ref()
            .filter(|_| !error && failure.is_none())
            .and_then(|s| match col.end {
                Some(e) => (s.write_pos > e).then(|| s.write_pos - e),
                None => (s.write_pos > 0).then_some(s.write_pos),
            });
        let mut link = link_info(&self.hst, self.open_s, received, read_s, false);
        link.insert("keepalive".into(), keeper.report());
        self.probe.insert("link".into(), Value::Object(link));
        self.clock_after();
        self.generation();
        if let Some(c) = calib.as_ref().filter(|c| !c.factory.is_empty()) {
            self.probe.insert("calibration".into(), calibration_json(c));
        }
        let mut meta = self.base_meta();
        if analog_end.is_some() {
            let pc = meta
                .get_mut("probe_channels")
                .and_then(|v| v.as_object_mut())
                .expect("probe_channels");
            for (n, i) in self.anames.iter().zip(&self.aids) {
                pc.insert(n.clone(), json!(i));
            }
        }
        meta.insert("probe".into(), Value::Object(std::mem::take(&mut self.probe)));
        let mut stream = json!({"duration_s": req.duration(), "on_loss": if req.on_loss_stop { "stop" } else { "continue" },
                   "frames": col.frames + ag.frames, "bytes": received, "read_s": round3(read_s)});
        if req.keep != Keep::All {
            stream["keep"] = json!(req.keep.name());
        }
        if let Some(e) = &failure {
            stream["failed"] = json!(e.to_string());
        }
        meta.insert("stream".into(), stream);
        let tallied = taken.tally.is_some();
        if let Some(t) = taken.tally {
            meta.insert("tally".into(), t);
        }
        if parts.is_empty() && !(tallied && col.bytes > 0) {
            if let Some(e) = failure {
                return Err(e);
            }
            return Err(Error::Runtime(format!(
                "the stream brought no data{}",
                if lost.is_empty() {
                    ""
                } else {
                    " (the probe dropped it all)"
                }
            )));
        }
        // the last part (a tally's last stretch), and where the stream got to in ticks (a tally's losses say it)
        let last = match meta.get("tally") {
            Some(t) => t["stretches"].as_i64().unwrap_or(0) - 1,
            None => parts.len() as i64 - 1,
        };
        let end_tick = match (tallied, bits, col.end) {
            (true, Some(b), Some(e)) => Some((e * 8 / b.max(1) as u64) as i64),
            _ => None,
        };
        let none_lost = lost.is_empty();
        let mut at_end = |reason: String, stopped: bool, ticks: Option<i64>| {
            let mut l = Loss::new(last, reason, stopped);
            l.at_tick = end_tick;
            l.ticks = ticks.filter(|_| tallied);
            lost.push(l);
        };
        if let Some(s) = st.as_ref().filter(|_| error) {
            at_end(format!("the probe stopped in error ({})", s.error_name()), true, None);
        } else if st.as_ref().is_some_and(|s| s.dropped()) && none_lost {
            at_end("the probe dropped data (status flags bit 0)".into(), false, None);
        }
        if let Some(t) = tail {
            let ticks = bits.map(|b| (t * 8 / b.max(1) as u64) as i64);
            at_end(
                format!("the stream's last {t} bytes did not arrive after the stop"),
                true,
                ticks,
            );
        }
        if let Some(e) = &failure {
            at_end(format!("the stream failed: {e}"), true, None);
        }
        if !drops_line.is_empty()
            && let Some(l) = lost.last_mut()
        {
            l.reason += &format!(" - the probe's counts since start: {drops_line}");
        }
        let mut parts = parts;
        if let (Some(ast), Some(acfg)) = (analog_end, acfg) {
            let an = self.an.as_ref().expect("analog");
            let calib = calib.unwrap_or_default();
            let ctx = AnalogCtx {
                an,
                acfg,
                req,
                aids: &self.aids,
                frontends: &self.frontends,
                calib: &calib,
            };
            place_analog(&ctx, cfg.rate.into(), &ag, &ast, &mut parts, &mut lost)?;
        }
        Ok(Acquired {
            tick_hz: cfg.rate,
            channels: parts.first().map(|p| p.channels.clone()).unwrap_or_default(),
            meta,
            parts: Some(parts),
            lost,
            layout: "timeline".into(),
            temp_dir: dir.map(|d| d.to_path_buf()),
            samples: None,
        })
    }
}

/// How often a stream's session is kept alive (its lease, LEASE_MS, is 30 s).
const KEEP_EVERY: Duration = Duration::from_secs(1);

/// A stream's keepalives (§91): one a second from its start to its record put together, never waiting on the spool
/// (the reader hands its runs over, or drops them when the spool is behind, `Flow::spool_full`), while the stream is
/// put together after it too (`kept_while`). The longest between two (and from the last to the end) and the first
/// that failed go to meta.probe.link.keepalive.
struct Keeper {
    last: Instant,
    gap_max: Duration,
    sent: u64,
    failed: Option<String>,
}

impl Keeper {
    fn new() -> Keeper {
        Keeper {
            last: Instant::now(),
            gap_max: Duration::ZERO,
            sent: 0,
            failed: None,
        }
    }

    fn due(&self) -> bool {
        self.last.elapsed() >= KEEP_EVERY
    }

    fn keep(&mut self, hst: &mut Host) -> Result<()> {
        self.gap_max = self.gap_max.max(self.last.elapsed());
        let r = hst.keepalive();
        self.last = Instant::now();
        self.sent += 1;
        if let Err(e) = &r {
            self.failed.get_or_insert_with(|| e.to_string());
        }
        r
    }

    /// meta.probe.link.keepalive: how many, the longest between two (to now for the last), the first failure.
    fn report(&self) -> Value {
        let gap = self.gap_max.max(self.last.elapsed());
        let mut v = json!({"sent": self.sent, "gap_max_ms": round3(gap.as_secs_f64() * 1000.0)});
        if let Some(f) = &self.failed {
            v["failed"] = json!(f);
        }
        v
    }
}

/// `job` run on a thread of its own while this one keeps the session alive (`Keeper`, a second at a time; after a
/// keepalive failed it asks no more: the job goes on, the failure is reported) -> what `job` came to.
fn kept_while<T: Send>(hst: &mut Host, keeper: &mut Keeper, job: impl FnOnce() -> T + Send) -> T {
    std::thread::scope(|s| {
        let h = s.spawn(job);
        while !h.is_finished() {
            std::thread::sleep(Duration::from_millis(10));
            if keeper.due() && keeper.failed.is_none() {
                let _ = keeper.keep(hst);
            }
        }
        match h.join() {
            Ok(v) => v,
            Err(p) => std::panic::resume_unwind(p),
        }
    })
}

// ---------------- analog lines (oep.fixture.analog) and the capture group ----------------

/// What an analog track's channels are made with (acquire's `_analog_chans` arguments).
struct AnalogCtx<'a> {
    an: &'a Logic,
    acfg: &'a Config,
    req: &'a Request,
    aids: &'a [u16],
    frontends: &'a BTreeMap<u8, Value>,
    calib: &'a Calibration,
}

/// An analog track's data -> its channels: raw values at its own rate, the first sample at tick `t0` (plus each
/// channel's skew), with what was used to take them (pin, frontend, reference, Vrefint, the start's uncertainty).
fn analog_chans(
    ctx: &AnalogCtx,
    data: &[u8],
    samples: u64,
    t0: Ratio,
    tick: Ratio,
    uncertainty_ns: Option<u64>,
    trigger_index: Option<u64>,
) -> Result<Vec<Chan>> {
    let c = ctx.acfg;
    let mut out = vec![];
    for (k, ((name, _, _), ch)) in ctx.req.analog.iter().zip(ctx.aids).enumerate() {
        let values = ctx.an.values(data, k, samples as usize)?;
        let mut acq = Map::new();
        acq.insert("pin".into(), json!(ch));
        if let Some(fe) = c.frontend.get(&k) {
            acq.insert(
                "frontend".into(),
                ctx.frontends
                    .get(fe)
                    .cloned()
                    .unwrap_or_else(|| json!({"frontend": fe})),
            );
        }
        if let Some((source, mv, measured)) = &c.reference {
            let m = match measured {
                Value::Bool(b) => *b,
                Value::String(s) => !s.is_empty(),
                _ => true,
            };
            acq.insert("reference".into(), json!({"source": source, "mv": mv, "measured": m}));
        }
        if let Some((raw, ns)) = ctx.calib.vrefint {
            acq.insert("vrefint_raw".into(), json!(raw));
            acq.insert("vrefint_ns".into(), json!(ns));
        }
        if let Some(mv) = ctx.calib.vrefint_nominal_mv {
            acq.insert("vrefint_nominal_mv".into(), json!(mv));
        }
        acq.insert("start_uncertainty_ns".into(), json!(uncertainty_ns));
        if let Some(t) = trigger_index {
            acq.insert("trigger_index".into(), json!(t));
        }
        let skew = Ratio::int(*c.skew_ns.get(&k).unwrap_or(&0) as i128);
        let n = values.len() as u64 / (c.slot as u64 / 8).max(1);
        out.push(Chan::Analog(Box::new(AnalogChan {
            name: name.clone(),
            data: values,
            n,
            rate: c.rate.into(),
            t0: t0 + skew * tick / Ratio::int(1_000_000_000),
            width: c.slot as u32,
            value_bits: (c.bits > 0).then_some(c.bits),
            zero: c.zero.get(&k).copied(),
            scale_nv: c.scale_nv.get(&k).copied(),
            acquisition: acq,
        })));
    }
    Ok(out)
}

/// meta.probe.calibration: the factory calibration, raw.
fn calibration_json(c: &Calibration) -> Value {
    Value::Array(
        c.factory
            .iter()
            .map(|(fe, scheme, raw)| {
                json!({"frontend": fe, "scheme": scheme,
                       "raw": raw.iter().map(|b| format!("{b:02x}")).collect::<String>()})
            })
            .collect(),
    )
}

/// The analog describe's frontends (capture §3.5): number -> its measurable range (a value of another length than 9
/// bytes is broken and not used).
fn frontends_of(hst: &mut Host, fn_: u16) -> BTreeMap<u8, Value> {
    let mut out = BTreeMap::new();
    for (t, v) in hst.describe(fn_).unwrap_or_default() {
        if t == 0x44 && v.len() == 9 {
            let i = |a: usize| i32::from_le_bytes([v[a], v[a + 1], v[a + 2], v[a + 3]]);
            out.insert(
                v[0],
                json!({"frontend": v[0], "range_min_mv": i(1), "range_max_mv": i(5)}),
            );
        }
    }
    out
}

/// What a track's stream collected (capture.Received): the bytes in arrival order, where the stream skipped, the
/// segments' records; pushes of another generation dropped.
#[derive(Debug, Default)]
struct Received {
    data: Vec<u8>,
    /// stream position of data[0]
    start: Option<u64>,
    /// (index in data where it skipped, bytes skipped)
    gaps: Vec<(usize, i64)>,
    seq_lost: u64,
    frames: u64,
    stale: u64,
    /// a segment's position -> what its frames said (the latest)
    segments: BTreeMap<u64, capture::SegmentInfo>,
    seq: Option<u16>,
    event_seqs: Vec<u16>,
}

impl Received {
    /// The pushes of `fn_` waiting on the link (LogicCapture._collect's rules: seq, generation, gaps, segments).
    fn collect(&mut self, link: &mut Link, fn_: u16, generation: Option<u32>) -> Result<()> {
        for e in link.events.iter().filter(|e| u16::from_le_bytes([e[1], e[2]]) == fn_) {
            self.event_seqs.push(u16::from_le_bytes([e[3], e[4]]));
        }
        link.events.retain(|e| u16::from_le_bytes([e[1], e[2]]) != fn_);
        let mut rest = std::collections::VecDeque::new();
        while let Some(f) = link.pushes.pop_front() {
            if u16::from_le_bytes([f[1], f[2]]) != fn_ {
                rest.push_back(f);
                continue;
            }
            let p = capture::parse_push(&f)?;
            if let Some(mut want) = self.seq {
                while want != p.seq {
                    if let Some(i) = self.event_seqs.iter().position(|&s| s == want) {
                        self.event_seqs.remove(i);
                    } else {
                        self.seq_lost += 1;
                    }
                    want = want.wrapping_add(1);
                }
            }
            self.seq = Some(p.seq.wrapping_add(1));
            if let (Some(g), Some(mine)) = (p.generation, generation)
                && g != mine
            {
                self.stale += 1;
                continue;
            }
            if let Some(info) = p.info {
                self.segments.insert(info.position, info);
            }
            match self.start {
                None => self.start = Some(p.position),
                Some(_) => {
                    let skipped = p.position as i64 - self.reached() as i64;
                    if skipped != 0 {
                        self.gaps.push((self.data.len(), skipped));
                    }
                }
            }
            self.data.extend_from_slice(&p.data);
            self.frames += 1;
        }
        link.pushes = rest;
        Ok(())
    }

    /// The stream position just past what arrived.
    fn reached(&self) -> u64 {
        (self.start.unwrap_or(0) as i64 + self.data.len() as i64 + self.gaps.iter().map(|g| g.1).sum::<i64>()) as u64
    }

    fn lost(&self) -> bool {
        !self.gaps.is_empty() || self.start.is_some_and(|s| s > 0)
    }

    /// Every byte at stream position `position` or later dropped (§2.2: after an error stop, status's write_pos).
    fn drop_from(&mut self, position: u64) {
        let Some(start) = self.start else { return };
        let mut gaps = self.gaps.clone();
        gaps.sort();
        let (mut keep, mut skipped) = (self.data.len() as i64, 0i64);
        let mut all = gaps.clone();
        all.push((self.data.len(), 0));
        for (k, (index, n)) in all.iter().enumerate() {
            let seg_from = if k > 0 { gaps[k - 1].0 as i64 } else { 0 };
            if (position as i64) < start as i64 + *index as i64 + skipped {
                keep = seg_from.max(position as i64 - start as i64 - skipped);
                break;
            }
            skipped += n;
        }
        let keep = keep.clamp(0, self.data.len() as i64) as usize;
        self.data.truncate(keep);
        self.gaps.retain(|(i, _)| *i < keep);
    }
}

/// Streaming, after the stop: the pushes still to come, up to the last byte captured (status's write position), or
/// for 5 s; in state 6 the bytes at or past write_pos are dropped (LogicCapture.finish).
fn finish_received(hst: &mut Host, track: &mut Logic, got: &mut Received) -> Result<()> {
    let st = track.status(hst)?;
    let error = st.state == capture::STATE_ERROR;
    let deadline = Instant::now()
        + if error {
            Duration::from_millis(100)
        } else {
            Duration::from_secs(5)
        };
    let mut kept = Instant::now();
    while Instant::now() < deadline {
        got.collect(&mut hst.link, track.fn_, track.generation)?;
        if !error && got.start.is_some() && got.reached() == st.write_pos {
            return Ok(());
        }
        if kept.elapsed() >= Duration::from_secs(1) && hst.session.is_some() {
            hst.keepalive()?;
            kept = Instant::now();
        }
        hst.pump(Duration::from_millis(20), true)?;
    }
    got.collect(&mut hst.link, track.fn_, track.generation)?;
    if error {
        got.drop_from(st.write_pos);
    }
    Ok(())
}

/// One gapless stretch of an analog stream: start_ns, its uncertainty, the bytes, the samples.
type Run_ = (u64, u64, Vec<u8>, u64);

/// An analog track's stream -> its gapless runs and the positions it skipped (each a loss: the index of the run
/// after it, or None for the stream's start) (acquire's `_analog_runs`).
fn analog_runs(acfg: &Config, got: &Received) -> (Vec<Run_>, Vec<Option<usize>>) {
    let frame = acfg.frame_bytes().max(1) as i64;
    let segs: Vec<&capture::SegmentInfo> = got.segments.values().collect();
    let (mut runs, mut skips) = (vec![], vec![]);
    let (mut pos, mut at) = (got.start.unwrap_or(0) as i64, 0i64);
    if got.start.is_some_and(|s| s > 0) {
        skips.push(None);
    }
    let mut gaps = got.gaps.clone();
    gaps.sort();
    gaps.push((got.data.len(), 0));
    for (index, skipped) in gaps {
        let n = index as i64 - at;
        let inside = segs
            .iter()
            .find(|x| pos <= x.position as i64 && (x.position as i64) < pos + n);
        let samples = n / frame;
        if samples > 0
            && let Some(x) = inside
        {
            let b = &got.data[at as usize..(at + samples * frame) as usize];
            runs.push((x.start_ns, x.start_uncertainty_ns, b.to_vec(), samples as u64));
        }
        if skipped != 0 {
            skips.push(Some(runs.len()));
        }
        pos += n + skipped;
        at = index as i64;
    }
    (runs, skips)
}

/// A group stream's analog track given to the logic parts: each part the analog samples of its time (the run that
/// covers most of it, placed by the segments' start_ns), and the analog's losses (acquire's `_GroupStreamed`).
fn place_analog(
    ctx: &AnalogCtx,
    tick: Ratio,
    ag: &Received,
    ast: &capture::Status,
    parts: &mut [Part],
    lost: &mut Vec<Loss>,
) -> Result<()> {
    let arate: Ratio = ctx.acfg.rate.into();
    let (runs, skips) = analog_runs(ctx.acfg, ag);
    let frame = ctx.acfg.frame_bytes() as i128;
    let g = Ratio::int(1_000_000_000);
    let start_of = |p: &Part| p.meta.get("start_ns").and_then(|v| v.as_u64());
    let first_ns = parts.iter().filter_map(start_of).min();
    for part in parts.iter_mut() {
        let s_ns = start_of(part);
        let span = Ratio::int(part.channels.iter().map(|c| c.end()).max().unwrap_or(0) as i128) / tick;
        let mut best: Option<(Ratio, usize, Ratio, Ratio)> = None;
        if let Some(s) = s_ns {
            let s = Ratio::int(s as i128) / g;
            for (i, (r0, _, _, n)) in runs.iter().enumerate() {
                let r = Ratio::int(*r0 as i128) / g;
                let a = s.max(r);
                let b = (s + span).min(r + Ratio::int(*n as i128) / arate);
                if b > a && best.as_ref().is_none_or(|x| b - a > x.0) {
                    best = Some((b - a, i, a, b));
                }
            }
        }
        let Some((_, i, a, b)) = best else {
            let empty = analog_chans(ctx, &[], 0, Ratio::int(0), tick, None, None)?;
            part.channels.extend(empty);
            continue;
        };
        let (r0, unc, data, n) = &runs[i];
        let r = Ratio::int(*r0 as i128) / g;
        let k0 = ((a - r) * arate).ceil().max(0);
        let k1 = (((b - r) * arate).floor()).min(*n as i128);
        let s = Ratio::int(s_ns.unwrap_or(0) as i128) / g;
        let t0 = (r + Ratio::int(k0) / arate - s) * tick;
        let cnt = (k1 - k0).max(0);
        let slice = &data[(k0 * frame) as usize..((k0 + cnt) * frame) as usize];
        let chans = analog_chans(ctx, slice, cnt as u64, t0, tick, Some(*unc), None)?;
        part.channels.extend(chans);
    }
    let last = parts.len() as i64 - 1;
    for k in skips {
        let mut at = last;
        if let (Some(k), Some(_)) = (k, first_ns)
            && k < runs.len()
        {
            let r0 = runs[k].0;
            at = parts
                .iter()
                .enumerate()
                .filter(|(_, p)| start_of(p).unwrap_or(0) <= r0)
                .map(|(i, _)| i as i64)
                .max()
                .unwrap_or(0);
        }
        lost.push(Loss::new(
            if k.is_none() { -1 } else { at },
            "analog: the probe dropped a segment (no room to send)",
            false,
        ));
    }
    if ast.state == capture::STATE_ERROR {
        lost.push(Loss::new(
            last,
            format!("analog: the probe stopped in error ({})", ast.error_name()),
            true,
        ));
    }
    let aend = ag.reached();
    if ast.state != capture::STATE_ERROR && ast.write_pos > aend {
        lost.push(Loss::new(
            last,
            format!(
                "analog: the stream's last {} bytes did not arrive after the stop",
                ast.write_pos - aend
            ),
            true,
        ));
    }
    Ok(())
}

impl Run<'_> {
    /// The analog track's setting: its rate (`analog_rate_hz`, else the logic's), samples, frontends; `linked`: the
    /// group's linked trigger with this pretrigger (0: none).
    fn analog_setting(&self, mode: u8, samples: Option<u64>, linked: Option<u64>) -> Setting {
        let req = self.req;
        Setting {
            mode,
            rate: req.analog_rate_hz.unwrap_or(req.rate_hz),
            samples,
            trigger: linked.map(|_| (capture::TRIGGER_LINKED, 0, 0)),
            pretrigger: linked.filter(|&p| p > 0),
            frontends: req
                .analog
                .iter()
                .enumerate()
                .filter_map(|(k, (_, _, fe))| fe.map(|f| (k as u8, f)))
                .collect(),
            ..Setting::default()
        }
    }

    fn analog_ctx<'b>(&'b self, acfg: &'b Config, calib: &'b Calibration) -> AnalogCtx<'b> {
        AnalogCtx {
            an: self.an.as_ref().expect("analog"),
            acfg,
            req: self.req,
            aids: &self.aids,
            frontends: &self.frontends,
            calib,
        }
    }

    /// --trigger as the group's trigger source (capture §4.4): a logic channel's edge or level, or an analog
    /// channel crossing / staying beyond a voltage (in its ADC values by the answer's scale).
    fn trigger_source(&self, acfg: Option<&Config>) -> Result<(capture::Cond, Vec<u8>)> {
        let req = self.req;
        let (name, kind) = req.trigger.as_ref().expect("a trigger");
        let cond = if let Some(role) = self.names.iter().position(|n| n == name) {
            let role = role as u8;
            match kind.as_str() {
                "rise" => capture::Cond::edge(self.logic.fn_, role, 0),
                "fall" => capture::Cond::edge(self.logic.fn_, role, 1),
                "both" => capture::Cond::edge(self.logic.fn_, role, 2),
                k => capture::Cond::level(self.logic.fn_, role, (k == "high") as u8),
            }
        } else {
            let role = self.anames.iter().position(|n| n == name).unwrap_or(0);
            let acfg = acfg.expect("the analog answer");
            let (zero, scale) = (acfg.zero.get(&role).copied(), acfg.scale_nv.get(&role).copied());
            let (Some(zero), Some(scale)) = (zero, scale.filter(|&s| s != 0)) else {
                return Err(Error::Value(format!(
                    "trigger {name}: the probe gives no volt conversion for it"
                )));
            };
            let volts = req.trigger_volts.unwrap_or(0.0);
            let value = (volts * 1e9 / scale as f64 + zero as f64).round_ties_even();
            let top = (acfg.bits > 0).then(|| ((1u64 << acfg.bits) - 1) as f64);
            if value < 0.0 || top.is_some_and(|t| value > t) {
                return Err(Error::Value(format!(
                    "trigger {name}:{kind}:{}: outside the input's range",
                    wireskein_io::pyfmt::repr_f64(volts)
                )));
            }
            let (fn_, role, value) = (self.an.as_ref().expect("analog").fn_, role as u8, value as u32);
            let inverted = scale < 0; // an inverting frontend: up in volts is down in values
            match (kind.as_str(), inverted) {
                ("rise", false) | ("fall", true) => capture::Cond::cross_up(fn_, role, value),
                ("fall", false) | ("rise", true) => capture::Cond::cross_down(fn_, role, value),
                ("high", false) | ("low", true) => capture::Cond::above(fn_, role, value),
                _ => capture::Cond::below(fn_, role, value),
            }
        };
        let tlvs = capture::trigger_source_tlvs(&cond, if req.arm_now { 0 } else { 1 });
        Ok((cond, tlvs))
    }

    /// One-shot with analog lines (alone, or with logic in a group; a trigger with analog is the group's trigger
    /// source): acquire's `_capture` for those.
    fn oneshot_analog(&mut self) -> Result<Acquired> {
        let req = self.req;
        let force = self.ctl.force_flag();
        let has_cap = !self.names.is_empty();
        let grouped = req.trigger.is_some();
        let target = self.target.clone();
        let mut cfg: Option<Config> = None;
        let mut lq: Option<Asked> = None;
        let (mut lrate, mut lsamples): (Ratio, u64) = (Ratio::int(req.rate_hz as i128), req.samples);
        let mut lset = Setting::default();
        if has_cap {
            lset = self.setting(capture::ONE_SHOT);
            if grouped {
                lset.trigger = Some((capture::TRIGGER_LINKED, 0, 0));
                lset.trigger_opts = None;
                let mut q = lset.clone();
                q.glitch_filter_ns = None;
                q.input_hysteresis = None;
                let a = query_on(&mut self.hst, &mut self.logic, &q)?;
                if let Asked::Took(c) = &a {
                    if c.rate.0 > 0 {
                        lrate = c.rate.into();
                    }
                    if c.samples > 0 {
                        lsamples = c.samples;
                    }
                }
                lq = Some(a);
            } else {
                let c = self.configure(&lset, "logic")?;
                self.note_used(&c);
                lrate = c.rate.into();
                lsamples = if c.samples > 0 { c.samples } else { req.samples };
                cfg = Some(c);
            }
        }
        // the analog track: as long as the logic capture the probe answered, at the rate it will really use
        let arate = req.analog_rate_hz.unwrap_or(req.rate_hz);
        let probe_rate = |run: &mut Self| -> Result<Option<Ratio>> {
            let q = run.analog_setting(capture::ONE_SHOT, Some(1), None);
            let an = run.an.as_mut().expect("analog");
            match an.configure(&mut run.hst, &q, true) {
                Ok(c) => Ok(Some(c.rate.into()).filter(|r: &Ratio| r.is_positive())),
                Err(e) => Err(e),
            }
        };
        let asamples = match req.analog_samples {
            Some(n) => n,
            None if has_cap => {
                let real = match probe_rate(self) {
                    Ok(r) => r.unwrap_or(Ratio::int(arate as i128)),
                    Err(e) if e.is_rejected(msg::UNKNOWN_OPERATION) => Ratio::int(arate as i128),
                    Err(e) => return Err(e),
                };
                (Ratio::int(lsamples as i128) / lrate * real).round().max(1) as u64
            }
            None => req.samples,
        };
        let mut linked = None;
        if grouped {
            let mut pre = req.pretrigger.unwrap_or(0);
            if has_cap && pre > 0 {
                let real = match probe_rate(self)? {
                    Some(r) => r,
                    None => Ratio::int(0),
                };
                pre = (Ratio::int(pre as i128) * real / lrate).round() as u64;
            }
            linked = Some(pre);
        }
        let mut what_ = "analog".to_string();
        if has_cap && linked.is_some_and(|p| p > 0) {
            what_ = format!(
                "analog (its pretrigger {} of {asamples} samples is the logic's {} at {} Hz, counted at the analog \
                 rate; a longer capture or a lower logic rate gives it more)",
                linked.unwrap_or(0),
                req.pretrigger.unwrap_or(0),
                crate::fmt_g(lrate.to_f64())
            );
        }
        let aset = self.analog_setting(capture::ONE_SHOT, Some(asamples), linked);
        if grouped {
            let aq = {
                let an = self.an.as_mut().expect("analog");
                query_on(&mut self.hst, an, &aset)?
            };
            let mut refused = vec![];
            if let Some(Asked::Refused(e)) = &lq {
                refused.push(("logic".to_string(), e.clone(), false));
            }
            if let Asked::Refused(e) = &aq {
                refused.push((what_.clone(), e.clone(), true));
            }
            if !refused.is_empty() {
                let mut said = vec![];
                for (w, e, is_analog) in refused {
                    if e.is_rejected(msg::UNSUPPORTED) {
                        let most = if is_analog {
                            let an = self.an.as_mut().expect("analog");
                            said_most(&mut self.hst, an, &aset, &e)
                        } else {
                            said_most(&mut self.hst, &mut self.logic, &lset, &e)
                        };
                        said.push(format!("{w} with {}{most}", what(e.unsupported_tag())));
                    } else {
                        said.push(format!("{w}: {e}"));
                    }
                }
                return Err(Error::Runtime(format!(
                    "probe {target} cannot capture these together (each track asked before either was set): {}",
                    said.join("; ")
                )));
            }
            if has_cap {
                let c = self.configure(&lset, "logic")?;
                self.note_used(&c);
                cfg = Some(c);
            }
        }
        let acfg = {
            let an = self.an.as_mut().expect("analog");
            configure_on(&mut self.hst, an, &aset, &target, &what_, true)?
        };
        // started together (a group), or the analog track alone
        let (seg, aseg);
        if has_cap || grouped {
            let mut group = Group::new(&mut self.hst)?;
            let group_force = capture::offers_force(&mut self.hst, group.fn_);
            let afn = self.an.as_ref().expect("analog").fn_;
            let fns: Vec<u16> = if has_cap { vec![self.logic.fn_, afn] } else { vec![afn] };
            let mut source = vec![];
            let mut latency = None;
            let judge_logic = req.trigger.as_ref().is_some_and(|(n, _)| self.names.contains(n));
            if grouped {
                let (cond, tlvs) = self.trigger_source(Some(&acfg))?;
                source = tlvs;
                latency = if judge_logic {
                    cfg.as_ref().and_then(|c| c.judge_latency_ns)
                } else {
                    acfg.judge_latency_ns
                };
                if let Some(l) = latency {
                    self.probe.insert("judge_latency_ns".into(), json!(l));
                }
                if let Ok(Some(caps)) = group.trigger_caps(&mut self.hst) {
                    self.probe.insert(
                        "trigger_caps".into(),
                        json!({"stages": caps.max_stages, "terms": caps.max_terms, "conds": caps.max_conds,
                               "cross_track": caps.cross_track, "kinds": caps.kinds()}),
                    );
                    if !caps.takes(cond.kind) {
                        let (n, k) = req.trigger.as_ref().expect("a trigger");
                        let v = req
                            .trigger_volts
                            .map(|v| format!(":{}V", wireskein_io::pyfmt::repr_f64(v)))
                            .unwrap_or_default();
                        let kinds = caps.kinds();
                        return Err(Error::Runtime(format!(
                            "probe {target} cannot start its tracks on {n}:{k}{v} together: its capture group \
                             triggers on {} (trigger_caps, capture §4.4)",
                            if kinds.is_empty() {
                                "nothing".to_string()
                            } else {
                                kinds.join(", ")
                            }
                        )));
                    }
                }
            }
            if let Err(e) = group.bind(&mut self.hst, &fns, &source) {
                if source.is_empty() || !matches!(e, Error::Rejected(..)) {
                    return Err(e);
                }
                let mut why = String::new();
                if let Some(l) = latency {
                    let (judge, other, other_rate) = if judge_logic {
                        ("logic", "analog", acfg.rate)
                    } else {
                        ("analog", "logic", cfg.as_ref().map(|c| c.rate).unwrap_or((0, 1)))
                    };
                    let others = if judge_logic || has_cap {
                        format!(
                            "{other} {} Hz",
                            crate::fmt_g(other_rate.0 as f64 / other_rate.1.max(1) as f64)
                        )
                    } else {
                        String::new()
                    };
                    why = format!(
                        "; the {judge} track takes up to {} ms to know the event, and the others ({others}) must hold \
                         that long besides their pretrigger - a lower rate or fewer channels on them, or the trigger \
                         on the other track",
                        wireskein_io::pyfmt::g(l as f64 / 1e6, 3)
                    );
                }
                return Err(Error::Runtime(format!(
                    "probe {target} cannot start its tracks on a trigger together (capture-group trigger source, \
                     capture §4.4: {e}){why}"
                )));
            }
            let started: Result<(u64, capture::GroupStatus, Option<capture::Segment>, capture::Segment)> = (|| {
                let start = {
                    let an = self.an.as_mut().expect("analog");
                    if has_cap {
                        group.start(&mut self.hst, &mut [&mut self.logic, an])?
                    } else {
                        group.start(&mut self.hst, &mut [an])?
                    }
                };
                let st = match group.wait(
                    &mut self.hst,
                    Duration::from_secs_f64(req.timeout_s),
                    group_force.then_some(&*force),
                ) {
                    Ok((st, _)) => st,
                    Err(Error::Timeout(m)) => {
                        if let Some((n, k)) = &req.trigger
                            && group
                                .status(&mut self.hst)
                                .is_ok_and(|s| s.state == capture::STATE_WAITING)
                        {
                            return Err(Error::Timeout(format!(
                                "no trigger ({n}:{k}) within {} s (--timeout)",
                                crate::fmt_g(req.timeout_s)
                            )));
                        }
                        return Err(Error::Timeout(m));
                    }
                    Err(e) => return Err(e),
                };
                let seg = if has_cap {
                    Some(first_segment(&mut self.hst, &mut self.logic)?)
                } else {
                    None
                };
                let an = self.an.as_mut().expect("analog");
                let aseg = first_segment(&mut self.hst, an)?;
                Ok((start, st, seg, aseg))
            })(
            );
            let unbound = group.bind(&mut self.hst, &[], &[]);
            let (start, st, s1, s2) = started?;
            unbound?;
            self.probe.insert("group_start_ns".into(), json!(start));
            if let Some((_, ns, unc)) = st.trigger {
                self.probe.insert("trigger_ns".into(), json!(ns));
                self.probe.insert("trigger_uncertainty_ns".into(), json!(unc));
            }
            (seg, aseg) = (s1, s2);
        } else {
            let an = self.an.as_mut().expect("analog");
            let an_force = capture::offers_force(&mut self.hst, an.fn_);
            an.start(&mut self.hst)?;
            let segs = an.wait(
                &mut self.hst,
                Duration::from_secs_f64(req.timeout_s),
                None,
                an_force.then_some(&*force),
            )?;
            aseg = *segs
                .first()
                .ok_or_else(|| Error::Runtime("the probe finished without a segment".into()))?;
            seg = None;
        }
        let t_read = Instant::now();
        let data = match (&seg, &cfg) {
            (Some(s), Some(c)) => {
                let g = if s.generation != 0 {
                    s.generation
                } else {
                    self.logic.generation.unwrap_or(0)
                };
                Some(
                    self.logic
                        .read(&mut self.hst, s.position, c.segment_bytes(s.samples), g)?,
                )
            }
            _ => None,
        };
        let adata = {
            let an = self.an.as_mut().expect("analog");
            let g = if aseg.generation != 0 {
                aseg.generation
            } else {
                an.generation.unwrap_or(0)
            };
            an.read(&mut self.hst, aseg.position, acfg.segment_bytes(aseg.samples), g)?
        };
        let read_s = t_read.elapsed().as_secs_f64();
        let nbytes = data.as_ref().map(|d| d.len()).unwrap_or(0) + adata.len();
        self.probe.insert(
            "link".into(),
            Value::Object(link_info(&self.hst, self.open_s, nbytes as u64, read_s, true)),
        );
        let calib = {
            let an = self.an.as_mut().expect("analog");
            an.calibration(&mut self.hst)?
        };
        self.clock_after();
        let mut meta = Map::new();
        let (tick, mut chans, t_ref): (Ratio, Vec<Chan>, u64);
        match (&seg, &cfg, &data) {
            (Some(seg), Some(cfg), Some(data)) => {
                meta = self.base_meta();
                meta.insert("start_ns".into(), json!(seg.start_ns));
                meta.insert("start_uncertainty_ns".into(), json!(seg.start_uncertainty_ns));
                if seg.flags & capture::SEGMENT_SLIPPED != 0 {
                    meta.insert("time_base_slipped".into(), json!(true));
                }
                if let Some(t) = seg.trigger_index {
                    meta.insert("trigger_tick".into(), json!(t));
                }
                tick = cfg.rate.into();
                let fmt = Self::format(cfg);
                chans = assemble::segment_channels(&fmt, data, seg.samples, &self.names, &self.ids)?;
                if let Some(b) = cfg.blocks() {
                    self.probe.insert(
                        "data".into(),
                        json!({"format": cfg.format, "block": cfg.block, "bytes": data.len(),
                               "expected_bytes": b.segment_bytes(seg.samples as usize),
                               "format0_bytes": (seg.samples * self.names.len() as u64).div_ceil(8)}),
                    );
                }
                t_ref = seg.start_ns;
            }
            _ => {
                tick = acfg.rate.into();
                chans = vec![];
                meta.insert("start_ns".into(), json!(aseg.start_ns));
                meta.insert("start_uncertainty_ns".into(), json!(aseg.start_uncertainty_ns));
                t_ref = aseg.start_ns;
            }
        }
        self.generation();
        if !calib.factory.is_empty() || calib.vrefint.is_some() {
            self.probe.insert("calibration".into(), calibration_json(&calib));
        }
        let t0 = Ratio::int(aseg.start_ns as i128 - t_ref as i128) * tick / Ratio::int(1_000_000_000);
        let ctx = self.analog_ctx(&acfg, &calib);
        chans.extend(analog_chans(
            &ctx,
            &adata,
            aseg.samples,
            t0,
            tick,
            Some(aseg.start_uncertainty_ns),
            aseg.trigger_index,
        )?);
        meta.insert("probe".into(), Value::Object(std::mem::take(&mut self.probe)));
        Ok(Acquired {
            tick_hz: (tick.num as u64, tick.den as u64),
            channels: chans,
            meta,
            parts: None,
            lost: vec![],
            layout: "timeline".into(),
            temp_dir: None,
            samples: seg.map(|s| s.samples),
        })
    }

    /// An analog track alone, streamed (capture §2.1 mode 3): its frames joined per gapless stretch, a part each on
    /// one timeline (tick: the analog rate), placed by the segments' start_ns; a skipped position is a loss.
    fn analog_stream(&mut self) -> Result<Acquired> {
        let req = self.req;
        let target = self.target.clone();
        let aset = self.analog_setting(capture::STREAMING, None, None);
        let acfg = {
            let an = self.an.as_mut().expect("analog");
            configure_on(&mut self.hst, an, &aset, &target, "analog", false)?
        };
        if let Some(b) = acfg.stream_buffer {
            self.probe.insert(
                "stream_buffer".into(),
                json!({"bytes": b, "tolerable_delay_s": acfg.tolerable_delay_s()}),
            );
        }
        // read before the stream starts, as acquire does (its Vrefint is the last start's, so none here)
        let calib = self.an.as_mut().expect("analog").calibration(&mut self.hst)?;
        let afn = self.an.as_ref().expect("analog").fn_;
        let mut got = Received::default();
        self.hst.subscribe(afn, STREAM_MIN_BYTES, STREAM_MAX_DELAY_MS)?;
        self.an.as_mut().expect("analog").start(&mut self.hst)?;
        self.hst.link.t.stats.stream_begins();
        let t_read = Instant::now();
        let deadline = t_read + Duration::from_secs_f64(req.duration_s.unwrap_or(0.0));
        let mut kept = Instant::now();
        let collected: Result<()> = (|| {
            while Instant::now() < deadline {
                let end = Instant::now() + STREAM_POLL.min(deadline.saturating_duration_since(Instant::now()));
                while Instant::now() < end {
                    let g = self.an.as_ref().and_then(|a| a.generation);
                    got.collect(&mut self.hst.link, afn, g)?;
                    if kept.elapsed() >= Duration::from_secs(1) {
                        self.hst.keepalive()?;
                        kept = Instant::now();
                    }
                    self.hst.pump(Duration::from_millis(20), true)?;
                }
                let g = self.an.as_ref().and_then(|a| a.generation);
                got.collect(&mut self.hst.link, afn, g)?;
                if req.on_loss_stop && got.lost() {
                    break;
                }
            }
            Ok(())
        })();
        let stopped = self.an.as_mut().expect("analog").stop(&mut self.hst);
        collected?;
        stopped?;
        {
            let an = self.an.as_mut().expect("analog");
            finish_received(&mut self.hst, an, &mut got)?;
        }
        self.hst.link.t.stats.stream_ends();
        let read_s = t_read.elapsed().as_secs_f64();
        let st = self.an.as_mut().expect("analog").status(&mut self.hst)?;
        let drops_line = self.note_status(&st);
        let error = st.state == capture::STATE_ERROR;
        let end = got.reached();
        let tail = (!error && st.write_pos > end).then(|| st.write_pos - end);
        self.probe.insert(
            "link".into(),
            Value::Object(link_info(&self.hst, self.open_s, got.data.len() as u64, read_s, false)),
        );
        self.clock_after();
        self.generation();
        if !calib.factory.is_empty() {
            self.probe.insert("calibration".into(), calibration_json(&calib));
        }
        let mut meta = Map::new();
        let pc: Map<String, Value> = self
            .anames
            .iter()
            .zip(&self.aids)
            .map(|(n, i)| (n.clone(), json!(i)))
            .collect();
        meta.insert("probe_channels".into(), Value::Object(pc));
        meta.insert("probe".into(), Value::Object(std::mem::take(&mut self.probe)));
        meta.insert(
            "stream".into(),
            json!({"duration_s": req.duration(), "on_loss": if req.on_loss_stop { "stop" } else { "continue" },
                   "frames": got.frames, "bytes": got.data.len(), "read_s": round3(read_s)}),
        );
        // the parts: each gapless stretch
        if got.data.is_empty() || got.segments.is_empty() {
            return Err(Error::Runtime(format!(
                "the stream brought no data{}",
                if got.gaps.is_empty() {
                    ""
                } else {
                    " (the probe dropped it all)"
                }
            )));
        }
        let frame = acfg.frame_bytes().max(1) as i64;
        let rate: Ratio = acfg.rate.into();
        let segs: Vec<capture::SegmentInfo> = got.segments.values().copied().collect();
        let first_ns = segs[0].start_ns;
        let (mut parts, mut lost): (Vec<Part>, Vec<Loss>) = (vec![], vec![]);
        let start = got.start.unwrap_or(0);
        if start != 0 {
            if req.on_loss_stop {
                return Err(Error::Runtime(format!(
                    "the probe dropped the stream's first {start} bytes before any arrived"
                )));
            }
            lost.push(Loss::new(
                -1,
                format!("the probe dropped the first {start} bytes (no room to send)"),
                false,
            ));
        }
        let calib2 = calib.clone();
        let ctx = self.analog_ctx(&acfg, &calib2);
        let mut gaps = got.gaps.clone();
        gaps.sort();
        gaps.push((got.data.len(), 0));
        let (mut pos, mut at) = (start as i64, 0i64);
        for (r, (index, skipped)) in gaps.into_iter().enumerate() {
            let n = index as i64 - at;
            if r > 0 && req.on_loss_stop {
                if let Some(l) = lost.last_mut() {
                    l.stopped = true;
                }
                break;
            }
            let x = segs
                .iter()
                .find(|x| pos <= x.position as i64 && (x.position as i64) < pos + n);
            let samples = n / frame;
            if samples > 0 {
                let b = &got.data[at as usize..(at + samples * frame) as usize];
                let chans = analog_chans(
                    &ctx,
                    b,
                    samples as u64,
                    Ratio::int(0),
                    rate,
                    x.map(|x| x.start_uncertainty_ns),
                    None,
                )?;
                let tick0 = match x {
                    Some(x) => (Ratio::int(x.start_ns as i128 - first_ns as i128) / Ratio::int(1_000_000_000) * rate)
                        .round() as i64,
                    None => parts
                        .last()
                        .map(|p: &Part| {
                            p.tick0.unwrap_or(0)
                                + match &p.channels[0] {
                                    Chan::Analog(a) => a.n as i64,
                                    c => c.end() as i64,
                                }
                        })
                        .unwrap_or(0),
                };
                let mut m = Map::new();
                if let Some(x) = x {
                    m.insert("start_ns".into(), json!(x.start_ns));
                    m.insert("start_uncertainty_ns".into(), json!(x.start_uncertainty_ns));
                }
                parts.push(Part {
                    channels: chans,
                    meta: m,
                    tick0: Some(tick0),
                    samples: Some(samples as u64),
                });
            }
            if skipped != 0 {
                lost.push(Loss::new(
                    parts.len() as i64 - 1,
                    "the probe dropped a segment (no room to send)",
                    false,
                ));
            }
            pos += n + skipped;
            at = index as i64;
        }
        if parts.is_empty() {
            return Err(Error::Runtime("the stream brought no whole sample".into()));
        }
        let last = parts.len() as i64 - 1;
        if error {
            lost.push(Loss::new(
                last,
                format!("the probe stopped in error ({})", st.error_name()),
                true,
            ));
        } else if st.dropped() && lost.is_empty() {
            lost.push(Loss::new(last, "the probe dropped data (status flags bit 0)", false));
        }
        if let Some(t) = tail {
            lost.push(Loss::new(
                last,
                format!("the stream's last {t} bytes did not arrive after the stop"),
                true,
            ));
        }
        if !drops_line.is_empty()
            && let Some(l) = lost.last_mut()
        {
            l.reason += &format!(" - the probe's counts since start: {drops_line}");
        }
        Ok(Acquired {
            tick_hz: acfg.rate,
            channels: parts[0].channels.clone(),
            meta,
            parts: Some(parts),
            lost,
            layout: "timeline".into(),
            temp_dir: None,
            samples: None,
        })
    }

    /// status's named extensions into meta.probe (drops, spill) -> the drops in one line.
    fn note_status(&mut self, st: &capture::Status) -> String {
        let mut drops_line = String::new();
        for (name, v) in &st.named {
            if name == capture::CAPTURE_DROPS {
                if let Some(d) = drops(v) {
                    drops_line = ["no_stage_bytes", "unqueued_bytes", "dma_overruns", "queue_overflows"]
                        .iter()
                        .filter_map(|k| {
                            d.get(*k)
                                .and_then(|x| x.as_u64())
                                .filter(|&x| x > 0)
                                .map(|x| format!("{k} {x}"))
                        })
                        .collect::<Vec<_>>()
                        .join(", ");
                    self.probe.insert("drops".into(), Value::Object(d));
                }
            } else if name == capture::CAPTURE_SPILL && v.len() == 44 {
                let q = |i: usize| u64::from_le_bytes(v[i..i + 8].try_into().expect("8"));
                let d = |i: usize| u32::from_le_bytes(v[i..i + 4].try_into().expect("4")) as u64;
                let (gap, hz) = (d(36), d(40));
                self.probe.insert(
                    "spill".into(),
                    json!({"in_bytes": q(0), "in_cycles": q(8), "out_bytes": q(16), "out_cycles": q(24),
                           "overruns_with_room": d(32), "harvest_gap_max_cycles": gap, "cpu_hz": hz,
                           "harvest_gap_max_us": if hz > 0 { Some(gap as f64 / hz as f64 * 1e6) } else { None }}),
                );
            }
        }
        drops_line
    }
}

/// A track's first segment record (acquire's `_segment`).
fn first_segment(hst: &mut Host, track: &mut Logic) -> Result<capture::Segment> {
    track
        .segments(hst, 0)?
        .first()
        .copied()
        .ok_or_else(|| Error::Runtime("the probe finished without a segment".into()))
}

/// The reference firmware's capture-drops counters (a named extension of status, not an OEP definition; its forms
/// of 50, 42, 34 and 30 bytes as oep-client-python's capture.CaptureDrops reads them).
fn drops(v: &[u8]) -> Option<Map<String, Value>> {
    let n = v.len();
    if ![30, 34, 42, 50].contains(&n) {
        return None;
    }
    let u32at = |i: usize| u32::from_le_bytes(v[i..i + 4].try_into().expect("4")) as u64;
    let mut m = Map::new();
    for (k, name) in ["no_stage_bytes", "unqueued_bytes", "dma_overruns", "queue_overflows"]
        .iter()
        .enumerate()
    {
        m.insert((*name).into(), json!(u32at(4 * k)));
    }
    m.insert("zero_copy".into(), json!(v[16] != 0));
    m.insert("stages".into(), json!(v[17]));
    for (k, name) in [
        "internal_largest",
        "dma_largest",
        "psram_total",
        "buffer_peak",
        "spill_peak",
        "spill_bytes",
    ]
    .iter()
    .enumerate()
    {
        let at = 18 + 4 * k;
        m.insert((*name).into(), if at + 4 <= n { json!(u32at(at)) } else { Value::Null });
    }
    m.insert(
        "dropped_bytes".into(),
        if n == 50 {
            json!(u64::from_le_bytes(v[42..50].try_into().expect("8")))
        } else {
            Value::Null
        },
    );
    Some(m)
}

/// The data pushes of the logic track, taken off the link into the spool: seq, generation, segment_info.
#[derive(Default)]
struct Collector {
    seq: Option<u16>,
    pub frames: u64,
    pub bytes: u64,
    pub seq_lost: u64,
    pub stale: u64,
    /// the stream position just past what arrived
    pub end: Option<u64>,
}

impl Collector {
    fn take(&mut self, link: &mut Link, fn_: u16, generation: Option<u32>, spool: &mut dyn Feed) -> Result<()> {
        let mut event_seqs: Vec<u16> = link
            .events
            .iter()
            .filter(|e| u16::from_le_bytes([e[1], e[2]]) == fn_)
            .map(|e| u16::from_le_bytes([e[3], e[4]]))
            .collect();
        // this track's events are not used here
        link.events.retain(|e| u16::from_le_bytes([e[1], e[2]]) != fn_);
        let mut rest = std::collections::VecDeque::new();
        while let Some(f) = link.pushes.pop_front() {
            if u16::from_le_bytes([f[1], f[2]]) != fn_ {
                rest.push_back(f);
                continue;
            }
            let (p, range) = capture::parse_push_at(&f)?;
            if let Some(mut want) = self.seq {
                while want != p.seq {
                    if let Some(i) = event_seqs.iter().position(|&s| s == want) {
                        event_seqs.remove(i);
                    } else {
                        self.seq_lost += 1;
                    }
                    want = want.wrapping_add(1);
                }
            }
            self.seq = Some(p.seq.wrapping_add(1));
            if let (Some(g), Some(mine)) = (p.generation, generation)
                && g != mine
            {
                self.stale += 1;
                continue;
            }
            if let Some(info) = p.info {
                spool.segment(info);
            }
            self.frames += 1;
            self.bytes += range.len() as u64;
            self.end = Some(p.position + range.len() as u64);
            spool.run_in(p.position, f, range)?;
        }
        link.pushes = rest;
        Ok(())
    }
}

/// A new directory of its own under `base` (tempfile.mkdtemp's).
fn make_temp_dir(base: &std::path::Path, prefix: &str) -> Result<PathBuf> {
    for k in 0..100u32 {
        let p = base.join(format!(
            "{prefix}{}{k}",
            std::process::id() as u64 * 7919 + host::monotonic_ns() as u64 % 1_000_000
        ));
        match std::fs::create_dir(&p) {
            Ok(()) => return Ok(p),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(Error::Io(format!("{}: {e}", p.display()))),
        }
    }
    Err(Error::Io(format!("{}: no new directory", base.display())))
}

/// `address` as this client opens it (Error::Value naming the forms when it does not).
pub fn address_of(address: &str) -> Result<Address> {
    parse_address(address)?.ok_or_else(|| {
        Error::Value(format!(
            "{address}: not an address this client opens (oep://UNIT_ID[?via=usb|bulk|hid|cdc|net|tcp:HOST:PORT|\
             tty:PATH], tcp://HOST[:PORT], usb or a serial port's path; brokers are oep-client-python's)"
        ))
    })
}

/// The probe's refusals and failures as the caller sees them: the probe at `address` named.
pub fn probe_error(address: &str, e: Error) -> Error {
    match e {
        Error::Rejected(..) | Error::Failed(_) | Error::Protocol(_) => {
            let s = e.to_string();
            let hint = if s.contains("(storage)") {
                " - the probe lost data inside a segment: try a lower rate or fewer channels"
            } else {
                ""
            };
            Error::Runtime(format!("probe {address}: {s}{hint}"))
        }
        e => e,
    }
}

/// Open the probe at `address`, take its lease, run one capture and let it all go (acquire.capture_at).
pub fn capture_at(address: &str, req: &Request, owner: &str) -> Result<Acquired> {
    req.check()?;
    let addr = address_of(address)?;
    capture_on(&addr, address, req, owner).map_err(|e| probe_error(address, e))
}

fn capture_on(addr: &Address, target: &str, req: &Request, owner: &str) -> Result<Acquired> {
    let mut held = Held::open(addr, target, owner)?;
    let res = held.capture(req, &wireskein_capture::Ctl::new());
    held.end();
    res
}

/// What a probe declares for capturing (`Held::lines`).
#[derive(Debug, Clone, Default)]
pub struct Lines {
    pub logic: Vec<String>,
    pub analog: Vec<String>,
    /// what its logic functions take: the modes, the rates by how many lines, what it keeps (`learn`)
    pub takes: crate::learn::Takes,
    pub analog_max_hz: Option<u64>,
    /// the logic capture offers force (capture §3.2: "trigger now" while it waits for its trigger)
    pub force: bool,
}

/// A probe opened and its lease taken (the driver's open device): captures run on it until it is let go.
pub struct Held {
    hst: Option<Host>,
    pub addr: Address,
    pub target: String,
    pub owner: String,
    pub boot_id: u32,
    pub open_s: f64,
}

impl Held {
    #[cfg(test)]
    pub(crate) fn on(hst: Host) -> Held {
        Held {
            hst: Some(hst),
            addr: Address::UsbAny,
            target: "test".into(),
            owner: "test".into(),
            boot_id: 1,
            open_s: 0.0,
        }
    }

    /// The probe at `addr` opened, the session a run before left ended, its lease taken for `owner` (waiting up to
    /// 5 s for one who holds it).
    pub fn open(addr: &Address, target: &str, owner: &str) -> Result<Held> {
        let t_open = Instant::now();
        let mut hst = open(addr)?;
        // the session kept per probe: a run killed half way does not leave its lock to the next (host guide §5)
        hst.kept = Some(crate::kept::KeptSession::new(None));
        let taken = hst
            .take(LEASE_MS, Some(owner), Duration::from_secs(5))
            .map_err(|e| match e {
                Error::Runtime(s) => Error::Failed(s),
                e => e,
            });
        match taken {
            Ok((_, boot_id)) => Ok(Held {
                hst: Some(hst),
                addr: addr.clone(),
                target: target.into(),
                owner: owner.into(),
                boot_id,
                open_s: t_open.elapsed().as_secs_f64(),
            }),
            Err(e) => {
                let _ = hst.end();
                Err(e)
            }
        }
    }

    /// One capture: its plan applied and released. The first on the session raises a UART link's speed as `req.fast`
    /// asks (acquire's: the record decides by default).
    pub fn capture(&mut self, req: &Request, ctl: &wireskein_capture::Ctl) -> Result<Acquired> {
        let mut hst = self
            .hst
            .take()
            .ok_or_else(|| Error::Runtime("the probe was let go".into()))?;
        let t = Instant::now();
        let raised = hst.raise_for_capture(req.fast.as_deref());
        self.open_s += t.elapsed().as_secs_f64();
        if let Err(e) = raised {
            self.hst = Some(hst);
            return Err(e);
        }
        let (hst, res) = session(hst, self.open_s, self.boot_id, &self.addr, &self.target, req, ctl);
        self.hst = Some(hst);
        res
    }

    /// The probe's facts as a capture's meta.probe has them (asks it).
    pub fn facts(&mut self) -> Map<String, Value> {
        match self.hst.as_mut() {
            Some(h) => probe_info(h, Some(self.boot_id), &self.addr),
            None => Map::new(),
        }
    }

    /// What the probe takes for capturing: the logic and the analog lines by their channel names (role_channels), and
    /// what its logic functions declare and answer to a query (`learn`).
    pub fn lines(&mut self) -> Lines {
        use crate::learn;
        let mut out = Lines::default();
        let Some(h) = self.hst.as_mut() else { return out };
        let names = learn::channel_names(h);
        let named = |ds: &[learn::Declared]| -> Vec<String> {
            let mut chans: Vec<u16> = ds.iter().flat_map(|d| d.channels()).collect();
            chans.sort_unstable();
            chans.dedup();
            chans.iter().filter_map(|c| names.get(c).cloned()).collect()
        };
        let logic = learn::functions(h, capture::NAME);
        let analog = learn::functions(h, capture::ANALOG_NAME);
        out.logic = named(&logic);
        out.analog = named(&analog);
        out.analog_max_hz = analog.iter().filter_map(|d| d.max_hz).max();
        out.takes = learn::takes(h, &logic);
        // the lines of each way of taking, where it is not all of them (a CH32H417 streams sixteen of its ninety-six)
        let of = |streams: bool| -> Vec<String> {
            let ds: Vec<learn::Declared> = logic
                .iter()
                .filter(|d| d.modes.iter().any(|(m, _)| (*m == Mode::Stream) == streams))
                .cloned()
                .collect();
            let l = named(&ds);
            if l.len() < out.logic.len() { l } else { vec![] }
        };
        let (streamed, kept) = (of(true), of(false));
        if let Some(s) = &mut out.takes.stream {
            s.lines = streamed;
        }
        if let Some(m) = &mut out.takes.memory {
            m.lines = kept;
        }
        // the lines that go together, of a way of taking that one function does (over a slow link not asked: a capture
        // refused says it)
        if h.link.baud.is_none() {
            let mut asked: BTreeMap<u16, Vec<Vec<String>>> = BTreeMap::new();
            for streams in [true, false] {
                let mut ds = logic
                    .iter()
                    .filter(|d| d.modes.iter().any(|(m, _)| (*m == Mode::Stream) == streams));
                let (Some(d), None) = (ds.next(), ds.next()) else {
                    continue;
                };
                let sets = asked.entry(d.fn_).or_insert_with(|| {
                    let sets = learn::together(h, d).unwrap_or_default();
                    let ids = |s: &Vec<u16>| s.iter().filter_map(|c| names.get(c).cloned()).collect();
                    sets.iter().map(ids).collect()
                });
                match (&mut out.takes.stream, &mut out.takes.memory) {
                    (Some(s), _) if streams => s.together = sets.clone(),
                    (_, Some(m)) if !streams => m.together = sets.clone(),
                    _ => {}
                }
            }
        }
        for (m, _) in analog.iter().flat_map(|d| &d.modes) {
            if !out.takes.modes.contains(m) {
                out.takes.modes.push(*m);
            }
        }
        out.force = logic.iter().any(|d| capture::offers_force(h, d.fn_));
        out
    }

    /// Let the session go (its lease, plan and subscriptions with it); the link closes when the host is dropped.
    pub fn end(mut self) {
        if let Some(mut h) = self.hst.take() {
            let _ = h.end();
        }
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        if let Some(mut h) = self.hst.take() {
            let _ = h.end();
        }
    }
}

/// The capture on an open link whose lease is taken: the plan applied and released. -> the host back, and the
/// capture.
fn session(
    mut hst: Host,
    open_s: f64,
    boot_id: u32,
    addr: &Address,
    target: &str,
    req: &Request,
    ctl: &wireskein_capture::Ctl,
) -> (Host, Result<Acquired>) {
    macro_rules! tri {
        ($e:expr) => {
            match $e {
                Ok(v) => v,
                Err(e) => return (hst, Err(e)),
            }
        };
    }
    let clock_before = hst.clock_best(4).ok();
    let probe = probe_info(&mut hst, Some(boot_id), addr);
    let lines: Vec<String> = req.channels.iter().map(|(_, c)| c.clone()).collect();
    let alines: Vec<String> = req.analog.iter().map(|(_, c, _)| c.clone()).collect();
    let ids = if lines.is_empty() {
        vec![]
    } else {
        tri!(channel_ids(&mut hst, &lines))
    };
    let aids = if alines.is_empty() {
        vec![]
    } else {
        tri!(channel_ids(&mut hst, &alines))
    };
    let logic = if ids.is_empty() {
        Logic {
            fn_: 0,
            analog: false,
            config: Config::default(),
            generation: None,
        }
    } else {
        let mode = match req.mode {
            Mode::OneShot => capture::ONE_SHOT,
            Mode::Repeat => capture::REPEAT,
            Mode::Stream => capture::STREAMING,
        };
        tri!(Logic::for_request(&mut hst, mode, req.rate_hz, &ids))
    };
    let an = if aids.is_empty() {
        None
    } else {
        Some(tri!(Logic::analog(&mut hst)))
    };
    let mut plan: Vec<(u16, u8, u16)> = ids
        .iter()
        .enumerate()
        .map(|(k, &ch)| (logic.fn_, k as u8, ch))
        .collect();
    if let Some(a) = &an {
        plan.extend(aids.iter().enumerate().map(|(k, &ch)| (a.fn_, k as u8, ch)));
    }
    let frontends = an.as_ref().map(|a| frontends_of(&mut hst, a.fn_)).unwrap_or_default();
    if let Err(e) = hst.plan_apply(&plan) {
        let e = match &e {
            // which lines go together is the function's own rule (oep-if-plan §2.1), not always in its describe
            Error::Rejected(msg::UNSUPPORTED, p) => Error::Runtime(format!(
                "probe {target} does not take this set of lines in mode {} ({}): {e}{}; try other or fewer lines (a \
                 CH32's general logic function, for one, takes the lines of one port only)",
                req.mode.name(),
                lines.iter().chain(&alines).cloned().collect::<Vec<_>>().join(", "),
                p.iter().map(|b| format!(" {b:02x}")).collect::<String>(),
            )),
            _ => e,
        };
        return (hst, Err(e));
    }
    let mut fns: Vec<u16> = plan.iter().map(|p| p.0).collect();
    fns.sort();
    fns.dedup();
    let mut run = Run {
        hst,
        logic,
        an,
        anames: req.analog.iter().map(|(n, _, _)| n.clone()).collect(),
        aids,
        frontends,
        req,
        target: target.to_string(),
        names: req.channels.iter().map(|(n, _)| n.clone()).collect(),
        ids,
        probe,
        open_s,
        clock_before,
        ctl: ctl.clone(),
    };
    let out = match (req.mode, run.an.is_some(), run.names.is_empty()) {
        (Mode::OneShot, false, _) => run.oneshot(),
        (Mode::OneShot, true, _) => run.oneshot_analog(),
        (Mode::Repeat, _, _) => run.repeat(),
        (Mode::Stream, true, true) => run.analog_stream(),
        (Mode::Stream, _, _) => run.stream(),
    };
    let released = run.hst.plan_release(&fns);
    // a release refused after every byte was taken (a lease that ran out, the link gone at the end) leaves the
    // capture whole: it is kept, the refusal said beside it (`end_errors`), and its files are never left behind
    let res = match (out, released) {
        (Ok(mut a), Err(e)) => {
            wireskein_capture::parts::end_error(&mut a.meta, format!("the probe's plan was not released: {e}"));
            Ok(a)
        }
        (out, _) => out,
    };
    (run.hst, res)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each clock reading carries the host's wall clock at it (unix_ns), as far from now as its host_ns is.
    #[test]
    fn a_clock_reading_has_the_wall_clock_at_it() {
        let now = crate::host::monotonic_ns();
        let r = |back: i128| ClockReading {
            before_ns: now - back - 10,
            after_ns: now - back + 10,
            uptime_ns: 5,
            boot_id: 1,
        };
        let m = clock_info(Some(r(2_000_000_000)), Some(r(0)));
        let wall = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos() as i64;
        let (b, a) = (
            m["before"]["unix_ns"].as_i64().unwrap(),
            m["after"]["unix_ns"].as_i64().unwrap(),
        );
        assert!((a - b - 2_000_000_000).abs() < 1_000, "{a} {b}");
        assert!((wall - a).abs() < 1_000_000_000, "{wall} {a}");
    }

    /// The short forms as oep-client-python's open_host reads them: tcp://HOST with or without a port ([v6]:PORT, an
    /// IPv6 address without brackets has none), a bare usb, anything else a serial port by its path; tcp:/usb:
    /// refused.
    #[test]
    fn short_forms_read_as_open_host_reads_them() {
        let a = |t: &str| parse_address(t).unwrap().unwrap();
        let tcp = |h: &str, p| Address::Tcp {
            host: h.into(),
            port: p,
            unit: None,
        };
        let find = |h: &str, t: &str| Address::TcpFind {
            host: h.into(),
            text: t.into(),
        };
        let serial = |p: &str| Address::Serial {
            path: p.into(),
            unit: None,
        };
        assert_eq!(a("tcp://10.0.0.2:7450"), tcp("10.0.0.2", 7450));
        assert_eq!(a("tcp://:7450/"), tcp("127.0.0.1", 7450));
        assert_eq!(a("tcp://[fe80::1]:7450"), tcp("fe80::1", 7450));
        assert_eq!(a("tcp://probe.local"), find("probe.local", "tcp://probe.local"));
        assert_eq!(a("tcp://probe/"), find("probe", "tcp://probe/"));
        assert_eq!(a("tcp://[fe80::1]"), find("fe80::1", "tcp://[fe80::1]"));
        assert_eq!(a("tcp://fe80::1"), find("fe80::1", "tcp://fe80::1"));
        assert_eq!(a("tcp://"), find("127.0.0.1", "tcp://"));
        assert_eq!(a("usb"), Address::UsbAny);
        assert_eq!(a("/dev/ttyACM0"), serial("/dev/ttyACM0"));
        assert_eq!(a("COM3"), serial("COM3"));
        assert_eq!(a("ttyV0"), serial("ttyV0"));
        assert!(a("usb").unit().is_none() && a("tcp://probe").unit().is_none());
        for t in ["tcp:10.0.0.2:7450", "usb:1209:4f45"] {
            let e = parse_address(t).unwrap_err().to_string();
            assert_eq!(
                e,
                format!("{t}: name the probe as oep://<unit_id>[?via=net|usb|tcp:<host>:<port>] (host guide §5.3)")
            );
        }
        assert!(
            parse_address("tcp://h:x")
                .unwrap_err()
                .to_string()
                .contains("is not a port")
        );
    }

    /// A bare usb: none (said by the opener), one by vendor bulk / HID, one with only a CDC port by that port (none
    /// or several of them said), several refused with the list (`link._open_host`'s words).
    #[test]
    fn a_bare_usb_chooses_as_open_host_does() {
        let p = |u: Option<&str>, ways: &[&'static str], ports: &[&str]| UsbProbe {
            unit_id: u.map(Into::into),
            ways: ways.to_vec(),
            ports: ports.iter().map(|s| s.to_string()).collect(),
            location: Some("1-2".into()),
        };
        assert_eq!(choose_usb(&[]).unwrap(), Ok(None));
        assert_eq!(
            choose_usb(&[p(Some("ab"), &["vendor", "hid", "cdc"], &["/dev/ttyACM0"])]).unwrap(),
            Ok(Some(0))
        );
        assert_eq!(choose_usb(&[p(Some("ab"), &["hid"], &[])]).unwrap(), Ok(Some(0)));
        assert_eq!(
            choose_usb(&[p(Some("ab"), &["cdc"], &["/dev/ttyACM1"])]).unwrap(),
            Err("/dev/ttyACM1".to_string())
        );
        let e = choose_usb(&[p(Some("ab"), &["cdc"], &["/dev/ttyACM1", "/dev/ttyACM2"])]).unwrap_err();
        assert_eq!(
            e.to_string(),
            "the probe on 1209:4f45 (ab: cdc /dev/ttyACM1 /dev/ttyACM2) has 2 serial ports: name one"
        );
        let e = choose_usb(&[p(None, &["cdc"], &[])]).unwrap_err();
        assert!(matches!(e, Error::NotFound(_)));
        assert_eq!(
            e.to_string(),
            "the probe on 1209:4f45 (no USB serial (at 1-2): cdc) has no serial port this host can open"
        );
        let e = choose_usb(&[p(Some("ab"), &["vendor"], &[]), p(Some("cd"), &[], &[])]).unwrap_err();
        assert_eq!(
            e.to_string(),
            "2 probes on 1209:4f45 (ab: vendor; cd: no way in); not choosing one: name one as oep://<unit_id>"
        );
    }

    /// What the reading side takes a second: frames of a 7-line format 0 stream through the link, the collector and
    /// the spool on disk (cargo test --release -p wireskein-oep -- --ignored --nocapture).
    #[test]
    #[ignore]
    fn the_reading_side_keeps_up() {
        let (tx, rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(transport::BACKLOG);
        let frame = 19_456usize;
        let total = 400usize << 20;
        let producer = std::thread::spawn(move || {
            let mut pos = 0u64;
            let mut seq = 0u16;
            while (pos as usize) < total {
                let mut f = vec![msg::ROLE_DATA];
                f.extend(5u16.to_le_bytes());
                f.extend(seq.to_le_bytes());
                f.extend(pos.to_le_bytes());
                f.extend((frame as u16).to_le_bytes());
                f.extend((0..frame).map(|i| (i * 7) as u8));
                let mut info = (pos / 65536 * 65536).to_le_bytes().to_vec();
                info.extend(65536u32.to_le_bytes());
                info.extend(0u64.to_le_bytes());
                info.extend(5u32.to_le_bytes());
                f.extend(msg::tlv(0x02, &info));
                let mut w = (f.len() as u16).to_le_bytes().to_vec();
                w.extend(f);
                if tx.send(w).is_err() {
                    return;
                }
                pos += frame as u64;
                seq = seq.wrapping_add(1);
            }
        });
        let mut link = Link::new(transport::Transport::from_rx(rx));
        let dir = make_temp_dir(&std::env::temp_dir(), ".oep-bench-").unwrap();
        let names: Vec<String> = (0..7).map(|k| format!("D{k}")).collect();
        let mut spool = SpoolWorker::start(Spool::new(
            names,
            (0..7).collect(),
            (40_000_000, 1),
            Format::Packed {
                width: 8,
                positions: (0..7).collect(),
            },
            true,
            Some(&dir),
        ));
        let mut col = Collector::default();
        let t0 = Instant::now();
        let mut last = Instant::now();
        let (mut tp, mut tt, mut tw) = (0f64, 0f64, 0f64);
        while col.bytes < total as u64 {
            let a = Instant::now();
            link.pump(Duration::from_millis(20), true).unwrap();
            let b = Instant::now();
            col.take(&mut link, 5, None, &mut spool).unwrap();
            let c = Instant::now();
            if last.elapsed() >= STREAM_POLL {
                Feed::work(&mut spool).unwrap();
                last = Instant::now();
            }
            tp += (b - a).as_secs_f64();
            tt += (c - b).as_secs_f64();
            tw += c.elapsed().as_secs_f64();
        }
        println!("reading: pump {tp:.2} s, take {tt:.2} s, handing work {tw:.2} s");
        let (parts, _) = spool.finish(None).unwrap();
        assert_eq!(parts.len(), 1);
        let s = t0.elapsed().as_secs_f64();
        producer.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        println!("{:.1} MB/s", total as f64 / s / 1e6);
    }

    /// What a paced stream through a stand-in probe came to (`paced`).
    #[derive(Debug)]
    struct Paced {
        /// bytes the stand-in probe dropped (its buffer and the kernel's transfers full)
        dropped: u64,
        parts: usize,
        lost: usize,
        received: u64,
        held: u64,
        gap_max_ms: f64,
        probe_gap_max_ms: f64,
        flow: Value,
        /// the process's peak resident memory, kB
        peak_kb: u64,
        /// each thread's CPU seconds, and of them in the system
        cpu: Value,
        sys: Value,
        /// bits of the first part not as the stand-in made them
        wrong: u64,
        /// seconds the stream took to arrive and be handed on, and the spool's end after it (its split included)
        stream_s: f64,
        finish_s: f64,
        /// the most the transport's queue, what was handed to the spool, and its pending run came to (bytes)
        most: [u64; 3],
        /// the room it took on disk and in memory as it went (`Room`), with `room`
        room: Value,
        /// the longest one round of the reader's loop took (where a stream's keepalive goes: it never waits on the
        /// spool), ms
        loop_gap_max_ms: f64,
        /// the losses' reasons
        reasons: Vec<String>,
    }

    /// The stages of a stream `Room` tells apart: the stream arriving, the spool's end (its split), the check of
    /// its bits (not counted), its record's lines' changes (`to_capture`), the record's file written, done.
    const STAGES: [&str; 6] = ["stream", "split", "check", "capture", "write", "done"];

    /// The room a stream takes as it goes (bench/notes/2026-11-24-rust-plan.ja.md §85): every 5 ms the blocks of the
    /// spool's directory's files and of the record's file, and the process's anonymous resident memory (both count
    /// in a cgroup's memory on tmpfs), the most of each and of their sum in each stage of `STAGES`.
    struct Room {
        stage: std::sync::Arc<std::sync::atomic::AtomicUsize>,
        stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
        got: std::thread::JoinHandle<Value>,
    }

    impl Room {
        fn start(dir: &std::path::Path, out: &std::path::Path) -> Room {
            use std::sync::atomic::Ordering;
            let stage = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let (st, sp) = (stage.clone(), stop.clone());
            let (dir, out) = (dir.to_path_buf(), out.to_path_buf());
            let got = std::thread::spawn(move || {
                // the blocks a file takes (on Unix; its length elsewhere, where /proc is not either)
                let blocks = |p: &std::path::Path| {
                    std::fs::metadata(p)
                        .map(|m| {
                            #[cfg(unix)]
                            {
                                use std::os::unix::fs::MetadataExt;
                                m.blocks() * 512
                            }
                            #[cfg(not(unix))]
                            {
                                m.len()
                            }
                        })
                        .unwrap_or(0)
                };
                let anon = || {
                    std::fs::read_to_string("/proc/self/status")
                        .ok()
                        .and_then(|s| {
                            s.lines()
                                .find(|l| l.starts_with("RssAnon:"))
                                .and_then(|l| l.split_whitespace().nth(1).and_then(|v| v.parse::<u64>().ok()))
                        })
                        .unwrap_or(0)
                        * 1024
                };
                let t0 = Instant::now();
                // per stage: the most of the files, the memory and their sum; its first and last sample (s); the
                // files at its last
                let mut most = vec![[0u64; 3]; STAGES.len()];
                let mut span = vec![[f64::NAN; 2]; STAGES.len()];
                let mut left = vec![0u64; STAGES.len()];
                let mut series = vec![];
                let mut last_note = -1.0f64;
                loop {
                    let k = st.load(Ordering::SeqCst);
                    let files: u64 = std::fs::read_dir(&dir)
                        .map(|rd| rd.filter_map(|e| e.ok()).map(|e| blocks(&e.path())).sum())
                        .unwrap_or(0)
                        + blocks(&out);
                    let mem = anon();
                    let t = t0.elapsed().as_secs_f64();
                    let m = &mut most[k];
                    m[0] = m[0].max(files);
                    m[1] = m[1].max(mem);
                    m[2] = m[2].max(files + mem);
                    if span[k][0].is_nan() {
                        span[k][0] = t;
                    }
                    span[k][1] = t;
                    left[k] = files;
                    if t - last_note >= 0.25 {
                        series.push(json!([(t * 100.0).round() / 100.0, STAGES[k], files >> 20, mem >> 20]));
                        last_note = t;
                    }
                    if sp.load(Ordering::SeqCst) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                let mut v = Map::new();
                for (k, name) in STAGES.iter().enumerate() {
                    if span[k][0].is_nan() {
                        continue;
                    }
                    v.insert(
                        name.to_string(),
                        json!({"files_mb": most[k][0] >> 20, "mem_mb": most[k][1] >> 20,
                               "sum_mb": most[k][2] >> 20, "left_mb": left[k] >> 20,
                               "s": ((span[k][1] - span[k][0]) * 100.0).round() / 100.0}),
                    );
                }
                let counted = |k: usize| k != 2;
                let peak = (0..STAGES.len())
                    .filter(|&k| counted(k))
                    .map(|k| most[k][2])
                    .max()
                    .unwrap_or(0);
                let files = (0..STAGES.len())
                    .filter(|&k| counted(k))
                    .map(|k| most[k][0])
                    .max()
                    .unwrap_or(0);
                json!({"stages": v, "peak_sum_mb": peak >> 20, "peak_files_mb": files >> 20, "series": series})
            });
            Room { stage, stop, got }
        }

        /// The stage from now on (an index into `STAGES`), sampled once as it begins.
        fn stage(&self, k: usize) {
            std::thread::sleep(Duration::from_millis(6));
            self.stage.store(k, std::sync::atomic::Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(6));
        }

        fn end(self) -> Value {
            self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
            self.got.join().unwrap()
        }
    }

    /// Each thread's CPU seconds (user + system) by its name, from /proc (ticks of 1/100 s).
    fn thread_cpu() -> Value {
        thread_cpu_of(&[11, 12])
    }

    /// Each thread's CPU seconds in the system (the kernel's work for it: writes, page faults).
    fn thread_sys() -> Value {
        thread_cpu_of(&[12])
    }

    /// Each thread's CPU seconds of these fields of its stat (after its name).
    fn thread_cpu_of(fields: &[usize]) -> Value {
        let mut out = Map::new();
        for e in std::fs::read_dir("/proc/self/task").into_iter().flatten().flatten() {
            let Ok(st) = std::fs::read_to_string(e.path().join("stat")) else {
                continue;
            };
            let (Some(a), Some(b)) = (st.find('('), st.rfind(')')) else {
                continue;
            };
            let f: Vec<&str> = st[b + 2..].split(' ').collect();
            let t = |i: usize| f.get(i).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
            let name = st[a + 1..b].to_string();
            let prev = out.get(&name).and_then(|v| v.as_f64()).unwrap_or(0.0);
            out.insert(name, json!(prev + fields.iter().map(|&i| t(i)).sum::<f64>() / 100.0));
        }
        Value::Object(out)
    }

    fn peak_kb() -> u64 {
        std::fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|s| {
                s.lines()
                    .find(|l| l.starts_with("VmHWM:"))
                    .and_then(|l| l.split_whitespace().nth(1).and_then(|v| v.parse().ok()))
            })
            .unwrap_or(0)
    }

    /// The stand-in probe's stream (`paced`): its lines and sample width, each frame's payload, how the kernel's
    /// transfers hold the frames and how many are queued. `urb` 0: a transfer a frame (a High Speed probe ends each
    /// frame with a short packet); else transfers of `urb` bytes filled with the frames end to end, a frame split
    /// across two (a SuperSpeed probe's, the CH32H417's).
    #[derive(Debug, Clone, Copy)]
    struct Stand {
        lines: usize,
        width: usize,
        frame: usize,
        urb: usize,
        depth: usize,
        /// the stand-in's bytes a slow ramp (each line's level held for thousands of samples, as a DUT's lines are:
        /// a record of a few edges, which `paced`'s `room` writes out), not q / 3 (a change every few samples)
        slow: bool,
    }

    impl Stand {
        /// Byte q of the stand-in's stream, and the period its bytes repeat over.
        fn byte(&self, q: u64) -> u8 {
            if self.slow {
                ((q % (1 << 20)) >> 12) as u8
            } else {
                (q / 3) as u8
            }
        }
        fn period(&self) -> usize {
            if self.slow { 1 << 20 } else { 768 }
        }
    }

    impl Stand {
        /// A P4's 7-line stream of one byte a sample, a transfer a frame.
        fn p4(frame: usize) -> Stand {
            Stand {
                lines: 7,
                width: 8,
                frame,
                urb: 0,
                depth: transport::DEPTH,
                slow: false,
            }
        }

        /// A WeAct LA V2's (CH32H417) lines in SuperSpeed transfers: 9-16 of two bytes a sample, up to 8 of one.
        fn la_v2(lines: usize, frame: usize) -> Stand {
            Stand {
                lines,
                width: if lines > 8 { 16 } else { 8 },
                frame,
                urb: transport::URB_SIZE_SS,
                depth: transport::DEPTH_SS,
                slow: false,
            }
        }
    }

    /// A format 0 stream of `rate` bytes a second for `secs` from a stand-in probe (`stand`): frames made as time
    /// goes, kept in its buffer of `ring` bytes until the kernel's queue of transfers has room (past it the probe
    /// drops whole frames, a skipped position), taken back by the transport's IN side (`Transport::in_side_of`) and
    /// read, collected and spooled to disk as `stream_into` does, counted in `flow`. `rate` 0: as fast as the host
    /// takes it (the probe waits for room and never drops: what the stages after USB take a second), `secs` x 400 MB
    /// of it. `after_drop`: a test of a loss - the spool stalls from its first job until the probe has dropped a
    /// frame (and the IN side held back), and the probe goes on past `secs` until it has made this many bytes since
    /// its last drop, so the loss always has data after it whatever the host's pace (`secs` + 30 s at most).
    fn paced(
        flow: std::sync::Arc<crate::flow::Flow>,
        stand: Stand,
        rate: f64,
        secs: f64,
        ring: usize,
        after_drop: Option<u64>,
        room: bool,
    ) -> Paced {
        use std::collections::VecDeque;
        use std::sync::Arc;
        use std::sync::atomic::{AtomicU64, Ordering};
        use std::sync::mpsc::TrySendError;
        let frame = stand.frame;
        let (ktx, krx) = std::sync::mpsc::sync_channel::<Vec<u8>>(stand.depth);
        let dropped = Arc::new(AtomicU64::new(0));
        let made = Arc::new(AtomicU64::new(0));
        // the longest the stand-in's own thread slept between two rounds (a host so busy that the stand-in itself
        // lagged: what the IN side's gap shows then is partly the stand-in's)
        let late = Arc::new(AtomicU64::new(0));
        let (dr, md, lt) = (dropped.clone(), made.clone(), late.clone());
        // the host's drops (its reader's, the spool behind it, §91) count as drops for `after_drop` too
        let fl = flow.clone();
        let mut host_seen = 0u64;
        let unpaced = rate <= 0.0;
        let total = (secs * 400e6) as u64;
        // byte q of the stream is `Stand::byte` (q / 3, a period of 768): a frame's payload is a slice of this
        let period = stand.period();
        let pattern: Vec<u8> = (0..(period + frame) as u64).map(|q| stand.byte(q)).collect();
        let probe = std::thread::Builder::new()
            .name("bench-probe".into())
            .spawn(move || {
                let t0 = Instant::now();
                let (mut pos, mut seq) = (0u64, 0u16);
                let mut buf: VecDeque<Vec<u8>> = Default::default();
                // the transfer being filled (`Stand::urb`)
                let mut cur: Vec<u8> = Vec::with_capacity(stand.urb);
                let mut held = 0usize;
                let mut last = 0f64;
                // the stream position just past the last frame dropped (None: none yet)
                let mut drop_end: Option<u64> = None;
                let last_t = secs + if after_drop.is_some() { 30.0 } else { 0.0 };
                // whether the stream is long enough: `secs` of it, and with `after_drop` that many bytes since a drop
                let enough = |pos: u64, t: f64, drop_end: Option<u64>| {
                    if unpaced {
                        return pos + frame as u64 > total;
                    }
                    t >= last_t || (t >= secs && after_drop.is_none_or(|n| drop_end.is_some_and(|d| pos >= d + n)))
                };
                // the transfers made into the kernel's queue as it has room (waiting for it when `wait`); false: the
                // reader is gone
                let send = |buf: &mut VecDeque<Vec<u8>>, held: &mut usize, wait: bool| -> bool {
                    while let Some(f) = buf.pop_front() {
                        let n = f.len();
                        let r = if wait {
                            ktx.send(f).map_err(|e| TrySendError::Disconnected(e.0))
                        } else {
                            ktx.try_send(f)
                        };
                        match r {
                            Ok(()) => *held = held.saturating_sub(n),
                            Err(TrySendError::Full(f)) => {
                                buf.push_front(f);
                                break;
                            }
                            Err(_) => return false,
                        }
                    }
                    true
                };
                loop {
                    let t = t0.elapsed().as_secs_f64();
                    lt.fetch_max(((t - last) * 1e6) as u64, Ordering::Relaxed);
                    let host = fl.dropped_bytes.load(Ordering::Relaxed);
                    if host > host_seen {
                        host_seen = host;
                        drop_end = Some(pos);
                    }
                    last = t;
                    let due = if unpaced {
                        total.min(pos + 64 * frame as u64)
                    } else if after_drop.is_some() {
                        if enough(pos, t, drop_end) {
                            pos
                        } else {
                            (t * rate) as u64
                        }
                    } else {
                        (t.min(secs) * rate) as u64
                    };
                    while pos + frame as u64 <= due {
                        if !unpaced && held + frame > ring {
                            dr.fetch_add(frame as u64, Ordering::Relaxed);
                            drop_end = Some(pos + frame as u64);
                        } else {
                            let mut f = Vec::with_capacity(17 + frame);
                            f.extend(((15 + frame) as u16).to_le_bytes());
                            f.push(msg::ROLE_DATA);
                            f.extend(5u16.to_le_bytes());
                            f.extend(seq.to_le_bytes());
                            f.extend(pos.to_le_bytes());
                            f.extend((frame as u16).to_le_bytes());
                            let at = (pos % period as u64) as usize;
                            f.extend_from_slice(&pattern[at..at + frame]);
                            held += frame;
                            if stand.urb == 0 {
                                buf.push_back(f);
                            } else {
                                // the frame's bytes into the transfers, end to end
                                let mut rest = &f[..];
                                while !rest.is_empty() {
                                    let k = rest.len().min(stand.urb - cur.len());
                                    cur.extend_from_slice(&rest[..k]);
                                    rest = &rest[k..];
                                    if cur.len() == stand.urb {
                                        buf.push_back(std::mem::replace(&mut cur, Vec::with_capacity(stand.urb)));
                                    }
                                }
                            }
                        }
                        // each transfer into a free one of the kernel's as it is made (the stand-in's thread may
                        // have slept: the probe's frames went on meanwhile)
                        if !send(&mut buf, &mut held, unpaced) {
                            return;
                        }
                        seq = seq.wrapping_add(1);
                        pos += frame as u64;
                    }
                    if !send(&mut buf, &mut held, unpaced) {
                        return;
                    }
                    if enough(pos, t, drop_end) && buf.is_empty() {
                        // the last transfer short (the probe's stream ended)
                        if !cur.is_empty() {
                            buf.push_back(std::mem::take(&mut cur));
                            if !send(&mut buf, &mut held, true) {
                                return;
                            }
                        }
                        md.store(pos, Ordering::SeqCst);
                        // the kernel's queue stays open until the reader is done
                        std::thread::sleep(Duration::from_secs(600));
                        return;
                    }
                    if !unpaced {
                        std::thread::sleep(Duration::from_micros(250));
                    }
                }
            })
            .unwrap();
        let t = transport::Transport::in_side_of(krx, flow.clone());
        let stats = t.stats.clone();
        if after_drop.is_some() {
            let (dr, st) = (dropped.clone(), stats.clone());
            *flow.stall.lock().unwrap() = Some(crate::flow::Stall::until(move |f| {
                (dr.load(Ordering::SeqCst) > 0 && st.held.load(Ordering::Relaxed) > 0)
                    || f.dropped_bytes.load(Ordering::Relaxed) > 0
            }));
        }
        let mut link = Link::new(t);
        let base = std::env::var_os("WIRESKEIN_BENCH_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let dir = make_temp_dir(&base, ".oep-bench-").unwrap();
        let out = base.join(format!(".oep-bench-{}.wireskein", std::process::id()));
        let watch = room.then(|| Room::start(&dir, &out));
        let lines = stand.lines;
        let names: Vec<String> = (0..lines).map(|k| format!("D{k}")).collect();
        let fmt = Format::Packed {
            width: stand.width,
            positions: (0..lines).collect(),
        };
        let b = stand.width / 8;
        let mut spool = SpoolWorker::start_with(
            Spool::new(
                names,
                (0..lines as u16).collect(),
                (40_000_000, 1),
                fmt,
                false,
                Some(&dir),
            ),
            flow.clone(),
        );
        let mut col = Collector::default();
        let t0 = Instant::now();
        let mut last = Instant::now();
        // the most each part of the backlog came to: the transport's queue, handed to the spool, its pending run
        let mut most = [0u64; 3];
        let mut round = Instant::now();
        let mut loop_gap = Duration::ZERO;
        loop {
            loop_gap = loop_gap.max(round.elapsed());
            round = Instant::now();
            let m = made.load(Ordering::SeqCst);
            if m > 0 && col.end.unwrap_or(0) + dropped.load(Ordering::SeqCst).min(m) >= m {
                break;
            }
            if m > 0 && col.end.is_some_and(|e| e >= m) {
                break;
            }
            if t0.elapsed().as_secs_f64() > secs + 90.0 {
                break;
            }
            link.pump(Duration::from_millis(20), true).unwrap();
            col.take(&mut link, 5, None, &mut spool).unwrap();
            for (k, a) in [&flow.queued, &flow.behind, &flow.pending].iter().enumerate() {
                most[k] = most[k].max(a.load(Ordering::Relaxed));
            }
            if last.elapsed() >= STREAM_POLL {
                Feed::work(&mut spool).unwrap();
                last = Instant::now();
            }
        }
        let stream_s = t0.elapsed().as_secs_f64();
        let cpu = thread_cpu();
        let sys = thread_sys();
        let t1 = Instant::now();
        if let Some(w) = &watch {
            w.stage(1);
        }
        let (parts, lost) = spool.finish(None).unwrap();
        let finish_s = t1.elapsed().as_secs_f64();
        if let Some(w) = &watch {
            w.stage(2);
        }
        // the first part's lines as the stand-in made them (byte q of the stream: `Stand::byte`), its first 2M
        // samples
        let mut wrong = 0u64;
        if let Some(p) = parts.first() {
            let q0 = p.tick0.unwrap_or(0) as u64;
            for (k, c) in p.channels.iter().enumerate() {
                if let Chan::Bits { data, n, .. } = c {
                    let bits = data.bytes().unwrap();
                    for i in 0..(*n).min(2_000_000) {
                        let q = (q0 + i) * b as u64 + (k / 8) as u64;
                        let want = (stand.byte(q) >> (k % 8)) & 1;
                        if (bits[(i / 8) as usize] >> (i % 8)) & 1 != want {
                            wrong += 1;
                        }
                    }
                }
            }
        }
        // the record written out as `wireskein-rs capture` writes it (`write_spending`: its lines on disk made into
        // the file a piece at a time, §86; BENCH_WRITE=memory as before: its lines' changes in memory, then the file)
        let mut room_v = Value::Null;
        if let Some(w) = watch {
            let (n_parts, n_lost) = (parts.len(), lost.len());
            let a = wireskein_capture::Acquired {
                tick_hz: (40_000_000, 1),
                channels: parts.first().map(|p| p.channels.clone()).unwrap_or_default(),
                meta: Map::new(),
                parts: Some(parts.clone()),
                lost: vec![],
                layout: "timeline".into(),
                temp_dir: Some(dir.clone()),
                samples: None,
            };
            let (capture_s, write_s);
            if std::env::var("BENCH_WRITE").is_ok_and(|v| v == "memory") {
                w.stage(3);
                let t = Instant::now();
                let cap = wireskein_capture::to_capture_spending(&a, &Map::new()).unwrap();
                capture_s = t.elapsed().as_secs_f64();
                w.stage(4);
                let t = Instant::now();
                wireskein_io::write::write(&out, &cap, &[]).unwrap();
                write_s = t.elapsed().as_secs_f64();
                drop(cap);
            } else {
                w.stage(4);
                let t = Instant::now();
                wireskein_capture::write_spending(&a, &out, &Map::new(), &[]).unwrap();
                (capture_s, write_s) = (0.0, t.elapsed().as_secs_f64());
            }
            w.stage(5);
            let out_len = std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
            room_v = w.end();
            room_v["capture_s"] = json!(capture_s);
            room_v["write_s"] = json!(write_s);
            room_v["out_bytes"] = json!(out_len);
            room_v["parts"] = json!(n_parts);
            room_v["lost"] = json!(n_lost);
        }
        let _ = std::fs::remove_file(&out);
        let _ = std::fs::remove_dir_all(&dir);
        drop(link);
        drop(probe); // detached: it sleeps until the test process ends
        Paced {
            loop_gap_max_ms: loop_gap.as_secs_f64() * 1000.0,
            reasons: lost.iter().map(|l| l.reason.clone()).collect(),
            room: room_v,
            dropped: dropped.load(Ordering::SeqCst),
            parts: parts.len(),
            lost: lost.len(),
            received: col.bytes,
            held: stats.held.load(Ordering::Relaxed),
            gap_max_ms: stats.gap_max_us.load(Ordering::Relaxed) as f64 / 1000.0,
            probe_gap_max_ms: late.load(Ordering::Relaxed) as f64 / 1000.0,
            flow: flow.report(),
            peak_kb: peak_kb(),
            cpu,
            sys,
            wrong,
            stream_s,
            finish_s,
            most,
        }
    }

    /// A spool held back (the disk's write-back) leaves the IN side taking transfers: the stream's bytes wait in the
    /// backlog and the spool catches up, nothing dropped.
    #[test]
    fn a_stalled_spool_does_not_stop_the_in_side() {
        stalled_spool(false);
    }

    /// The same with the spool's files written on a thread of their own (`Shape::writer`).
    #[test]
    fn a_stalled_spool_with_its_own_writer_does_not_stop_the_in_side() {
        stalled_spool(true);
    }

    fn stalled_spool(writer: bool) {
        use crate::flow::{Flow, Shape};
        let shape = Shape {
            budget: 64 << 20,
            writer,
            ..Shape::default()
        };
        let flow = std::sync::Arc::new(Flow::new(shape));
        // the spool held from its first job until 4 MB wait behind it (not a time: on a busy host a time's stall
        // may have held little of the stream)
        *flow.stall.lock().unwrap() = Some(crate::flow::Stall::until(|f| f.backlog() >= 4_000_000));
        // the stand-in's own buffer holds the whole stream: a host too busy to run the IN side for a while does not
        // make it drop (what is tried is the IN side's holding back, `held`, which only the budget decides)
        let got = paced(flow, Stand::p4(16_384), 8e6, 1.5, 64 << 20, None, false);
        assert_eq!(got.dropped, 0, "{got:?}");
        assert_eq!((got.parts, got.lost, got.held), (1, 0, 0), "{got:?}");
        assert_eq!(got.wrong, 0, "{got:?}");
        assert_eq!(got.received, 12_000_000 / 16_384 * 16_384, "{got:?}");
        let most = got.flow["backlog_max"].as_u64().unwrap();
        assert!(most >= 4_000_000, "the stall's bytes waited in the backlog: {got:?}");
    }

    /// The same stall past the budget: the reader drops what the stalled spool cannot take (§91: before, the IN side
    /// held back and the probe dropped whole frames), the positions show it as a loss said to be the host's, the IN
    /// side never holds back, and memory stays bounded.
    #[test]
    fn a_stall_past_the_budget_is_a_loss() {
        use crate::flow::{Flow, Shape};
        let shape = Shape {
            budget: 2 << 20,
            ..Shape::default()
        };
        let flow = std::sync::Arc::new(Flow::new(shape));
        // the spool held from its first job until the reader dropped a run, and 1 MB made after the last drop: the
        // loss is always followed by data (a time's stall that began late let only the stream's tail be dropped,
        // which no later position shows)
        let got = paced(flow, Stand::p4(16_384), 8e6, 2.0, 256 << 10, Some(1 << 20), false);
        assert!(got.flow["dropped_bytes"].as_u64().unwrap_or(0) > 0, "{got:?}");
        assert!(got.lost > 0 && got.parts > 1, "{got:?}");
        assert!(got.reasons.iter().any(|r| r.contains("host dropped")), "{got:?}");
        // the budget, and what the reader took into its own buffer at most (Link::recv: 8 MiB)
        assert!(
            got.flow["backlog_max"].as_u64().unwrap() <= (10 << 20) + 16_384 + 64,
            "{got:?}"
        );
    }

    /// A disk slower than the stream (`Shape::disk_mbps`: the spool's writes paced at 3 MB/s, a stream of 8 MB/s):
    /// the reader drops what the spool cannot take (a loss on the host, said so) and goes on - the IN side never
    /// holds back, the probe drops nothing, a round of the reader's loop (where the keepalive goes) stays short
    /// (§91: a slow disk had stopped the reading and the probe's session ran out).
    #[test]
    fn a_slow_disk_is_a_loss_on_the_host_and_the_reading_goes_on() {
        use crate::flow::{Flow, Shape};
        let shape = Shape {
            budget: 8 << 20,
            disk_mbps: 3.0,
            ..Shape::default()
        };
        let flow = std::sync::Arc::new(Flow::new(shape));
        let got = paced(flow, Stand::p4(16_384), 8e6, 2.0, 64 << 20, None, false);
        assert_eq!((got.dropped, got.held), (0, 0), "{got:?}");
        assert!(got.flow["dropped_bytes"].as_u64().unwrap_or(0) > 0, "{got:?}");
        assert!(
            got.lost > 0 && got.reasons.iter().all(|r| r.contains("host dropped")),
            "{got:?}"
        );
        assert_eq!(got.received, 16_000_000 / 16_384 * 16_384, "{got:?}");
        assert_eq!(got.wrong, 0, "{got:?}");
        assert!(
            got.flow["backlog_max"].as_u64().unwrap() <= (8 << 20) + 16_384 + 64,
            "{got:?}"
        );
        assert!(got.loop_gap_max_ms < 500.0, "{got:?}");
    }

    /// The ops a test's probe was asked and when.
    type AskedLog = std::sync::Arc<std::sync::Mutex<Vec<(u8, Instant)>>>;

    /// A probe of this test's own on a scripted link: every request answered (`refuse`: keepalives rejected, no
    /// session), the ops it was asked and when.
    fn keeping_probe(refuse: bool) -> (Host, AskedLog) {
        let log: AskedLog = Default::default();
        let l2 = log.clone();
        let t = transport::Transport::scripted(
            move |data: &[u8]| {
                let mut out = vec![];
                let mut at = 0;
                while at + 2 <= data.len() {
                    let len = u16::from_le_bytes([data[at], data[at + 1]]) as usize;
                    let m = &data[at + 2..at + 2 + len];
                    at += 2 + len;
                    let (corr, op) = (u16::from_le_bytes([m[1], m[2]]), m[5]);
                    l2.lock().unwrap().push((op, Instant::now()));
                    let mut r = vec![msg::ROLE_RESULT];
                    r.extend(corr.to_le_bytes());
                    if refuse && op == host::OP_KEEPALIVE {
                        r.extend([msg::REJECTED, msg::NO_SESSION]);
                    } else {
                        r.extend([msg::COMPLETED, msg::SUCCESS]);
                    }
                    let mut chunk = (r.len() as u16).to_le_bytes().to_vec();
                    chunk.extend(r);
                    out.push(chunk);
                }
                out
            },
            true,
        );
        (Host::new(Link::new(t)), log)
    }

    /// A stream put together after it ends (a long stream's split on a slow disk: tens of seconds) keeps the session
    /// alive a second at a time (`kept_while`): the lease never runs out under it (§91: it did, and the plan's
    /// release after it was refused - no session - and the stream's files were left behind).
    #[test]
    fn a_stream_put_together_after_it_ends_keeps_the_session_alive() {
        let (mut h, log) = keeping_probe(false);
        let mut k = Keeper::new();
        let t0 = Instant::now();
        let v = kept_while(&mut h, &mut k, || {
            std::thread::sleep(Duration::from_millis(3300));
            7
        });
        assert_eq!(v, 7);
        let kept: Vec<Instant> = log
            .lock()
            .unwrap()
            .iter()
            .filter(|x| x.0 == host::OP_KEEPALIVE)
            .map(|x| x.1)
            .collect();
        assert!(kept.len() >= 3, "{} keepalives in {:?}", kept.len(), t0.elapsed());
        let r = k.report();
        assert!(r["gap_max_ms"].as_f64().unwrap() < 2500.0, "{r}");
        assert!(r.get("failed").is_none(), "{r}");
    }

    /// A keepalive refused (the session gone) is said, not retried, and the job goes on to its end.
    #[test]
    fn a_refused_keepalive_is_said_and_the_job_goes_on() {
        let (mut h, log) = keeping_probe(true);
        let mut k = Keeper::new();
        let v = kept_while(&mut h, &mut k, || {
            std::thread::sleep(Duration::from_millis(2300));
            "done"
        });
        assert_eq!(v, "done");
        let n = log.lock().unwrap().iter().filter(|x| x.0 == host::OP_KEEPALIVE).count();
        assert_eq!(n, 1);
        let r = k.report();
        assert!(r["failed"].as_str().unwrap().contains("no session"), "{r}");
    }

    /// meta.probe.link.usb says how the transfers were chosen within usbfs's limit, the longest gaps with the host's
    /// clock and what was queued, and the refusals for room tried again (§92).
    #[test]
    fn the_usb_meta_says_the_plan_the_gaps_and_the_refusals() {
        use std::sync::atomic::Ordering::Relaxed;
        let (_tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
        let mut t = transport::Transport::from_rx(rx);
        let plan = transport::urbs_within(Some(nusb::Speed::Super), Some(16));
        (t.urb_size, t.depth, t.plan) = (plan.urb, plan.depth, Some(plan));
        let v = usb_report(&t);
        assert_eq!(v["depth"], 47);
        assert_eq!(v["usbfs_limit_mb"], 16);
        assert_eq!(v["plan"], "fitted to usbfs's limit");
        assert!(v.get("gaps").is_none() && v.get("no_room").is_none(), "{v}");
        let mut g = transport::Gaps::default();
        let t0 = Instant::now();
        t.stats.stream_begins();
        for (ms, unix) in [(0, 1_000), (2, 1_002), (315, 1_315), (317, 1_317)] {
            g.came(&t.stats, t0 + Duration::from_millis(ms), unix, 40);
            g.sent(47);
        }
        t.stats.no_room_out.fetch_add(2, Relaxed);
        t.stats.no_room_wait_us.fetch_add(10_000, Relaxed);
        let v = usb_report(&t);
        assert_eq!(v["gap_max_ms"], 313.0);
        assert_eq!(
            v["gaps"][0],
            json!({"ms": 313.0, "at_ms": 315.0, "unix_ms": 1_315, "after": 2,
                                        "inflight_before": 47, "inflight_after": 40})
        );
        assert_eq!(
            v["no_room"],
            json!({"in_again": 0, "out_again": 2, "given_up": 0, "wait_ms": 10.0})
        );
    }

    /// The flow under a busy host: a paced 7-line stream through the stand-in probe, the shape from
    /// WIRESKEIN_OEP_FLOW, BENCH_SECS (30) at BENCH_MBPS (40); one JSON line (bench/notes §42:
    /// cargo test --release -p wireskein-oep -- --ignored --nocapture paced_bench).
    #[test]
    #[ignore]
    fn paced_bench() {
        let num = |k: &str, d: f64| std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d);
        let flow = std::sync::Arc::new(crate::flow::Flow::default());
        let shape = format!("{:?}", flow.shape);
        let secs = num("BENCH_SECS", 30.0);
        // the P4's ring at 40 MB/s holds about 26 ms (oep-client-python's usb_stream)
        let got = paced(
            flow,
            Stand::p4(19_456),
            num("BENCH_MBPS", 40.0) * 1e6,
            secs,
            1 << 20,
            None,
            false,
        );
        println!(
            "{}",
            json!({"shape": shape, "secs": secs, "dropped": got.dropped, "parts": got.parts, "lost": got.lost,
                   "received": got.received, "held": got.held, "gap_max_ms": got.gap_max_ms,
                   "probe_gap_max_ms": got.probe_gap_max_ms, "flow": got.flow,
                   "peak_kb": got.peak_kb, "cpu": got.cpu, "wrong": got.wrong})
        );
    }

    /// The stages after USB under a WeAct LA V2's stream (bench/notes/2026-11-24-rust-plan.ja.md §84): BENCH_LINES
    /// (16: two bytes a sample; 8 or fewer: one) in 256 KiB transfers, BENCH_MBPS (400: 16 x 200 MS/s; 320: 16 x 160;
    /// 200: 8 x 200; 0: as fast as the host takes it) for
    /// BENCH_SECS (2), frames of BENCH_FRAME bytes (16384), the stand-in's buffer BENCH_RING MiB (64), the shape
    /// from WIRESKEIN_CAPTURE_FLOW, BENCH_SLOW=1 a slow ramp of bytes, BENCH_ROOM=1 the room it takes on disk and in
    /// memory until its record is written (§85, `Room`; the ramp unless BENCH_SLOW=0, q / 3's fast changes, §86;
    /// BENCH_WRITE=memory the record's changes made in memory first, as before §86); one JSON line, with each
    /// thread's MB a CPU second (cargo test --release -p wireskein-oep -- --ignored --nocapture la_v2_bench;
    /// WIRESKEIN_BENCH_DIR=/dev/shm for tmpfs).
    #[test]
    #[ignore]
    fn la_v2_bench() {
        let num = |k: &str, d: f64| std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d);
        let flow = std::sync::Arc::new(crate::flow::Flow::default());
        let shape = format!("{:?}", flow.shape);
        let secs = num("BENCH_SECS", 2.0);
        let mut stand = Stand::la_v2(num("BENCH_LINES", 16.0) as usize, num("BENCH_FRAME", 16384.0) as usize);
        // the IN transfers as usbfs's limit of BENCH_USBFS_MB would choose them (§92; unset: 60 x 256 KiB)
        if let Some(mb) = std::env::var("BENCH_USBFS_MB").ok().and_then(|v| v.parse().ok()) {
            let p = transport::urbs_within(Some(nusb::Speed::Super), Some(mb));
            (stand.urb, stand.depth) = (p.urb, p.depth);
        }
        let room = num("BENCH_ROOM", 0.0) != 0.0;
        stand.slow = num("BENCH_SLOW", if room { 1.0 } else { 0.0 }) != 0.0;
        let ring = (num("BENCH_RING", 64.0) as usize) << 20;
        let got = paced(flow, stand, num("BENCH_MBPS", 400.0) * 1e6, secs, ring, None, room);
        let mb = got.received as f64 / 1e6;
        let per_cpu: Map<String, Value> = got
            .cpu
            .as_object()
            .unwrap()
            .iter()
            .filter_map(|(k, v)| {
                v.as_f64()
                    .filter(|&s| s > 0.0)
                    .map(|s| (k.clone(), json!((mb / s).round())))
            })
            .collect();
        println!(
            "{}",
            json!({"shape": shape, "stand": format!("{stand:?}"), "secs": secs, "dropped": got.dropped,
                   "parts": got.parts, "lost": got.lost, "received": got.received, "held": got.held,
                   "mb_s": (mb / got.stream_s).round(), "stream_s": got.stream_s, "finish_s": got.finish_s,
                   "most": {"queued": got.most[0], "behind": got.most[1], "pending": got.most[2]},
                   "gap_max_ms": got.gap_max_ms, "probe_gap_max_ms": got.probe_gap_max_ms, "flow": got.flow,
                   "peak_kb": got.peak_kb, "cpu": got.cpu, "sys": got.sys, "mb_per_cpu_s": per_cpu, "wrong": got.wrong,
                   "room": got.room, "loop_gap_max_ms": got.loop_gap_max_ms,
                   "host_losses": got.reasons.iter().filter(|r| r.contains("host dropped")).count()})
        );
    }
}
