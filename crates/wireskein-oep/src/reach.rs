//! How a probe is reached on a system: by its USB serial (vendor bulk, HID, its CDC port), TCP, DNS-SD, a serial
//! port (oep-client-python's `open_host`). In a browser: `crate::browser`.

use crate::acquire::{self, Address, Via, probe_link};
use crate::host::Host;
use crate::link::Reopener;
use crate::msg::{Error, Result};
use crate::transport;
use std::time::Duration;

/// A TCP connection to a probe, confirmed; opened again when its framing breaks (transports §5).
fn over_tcp(host: &str, port: u16) -> Result<Host> {
    let t = transport::open_tcp(host, port)?;
    let h = host.to_string();
    let again: Reopener = Box::new(move || transport::open_tcp(&h, port));
    probe_link(t, false, Some(again))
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
    let hst = match addr {
        Address::UsbAny => open_bare_usb()?,
        Address::TcpFind { host, text } => {
            let port = crate::discovery::port_of(host, Duration::from_secs(2))?.ok_or_else(|| {
                Error::NotFound(format!(
                    "{text}: no port given and no _oep._tcp probe found on {host} by DNS-SD; name it as \
                     tcp://{host}:PORT (the probe's port: a TCP probe need not advertise, transports §3; the reference \
                     probe listens on 7450)"
                ))
            })?;
            over_tcp(host, port)?
        }
        Address::Usb { unit, via: Via::Net } => {
            let (h, p) = crate::discovery::find_unit(unit)?;
            over_tcp(&h, p)?
        }
        Address::Usb { unit, via } => match open_usb_ways(unit, *via) {
            // not on USB: the host's next choice is DNS-SD
            Err(Error::NotFound(_)) if *via == Via::Any && transport::find_usb(unit).is_err() => {
                let (h, p) = crate::discovery::find_unit(unit)?;
                over_tcp(&h, p)?
            }
            r => r?,
        },
        Address::Tcp { host, port, .. } => over_tcp(host, *port)?,
        Address::Serial { path, .. } => probe_link(transport::open_serial(path, transport::BASE_BAUD)?, true, None)?,
    };
    acquire::checked(hst, addr)
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
