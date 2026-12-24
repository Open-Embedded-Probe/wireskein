//! An OEP probe as one kind of WireSkein's capture devices (wireskein-capture's `Driver`, kind `oep`): found on USB by
//! its vendor bulk interface, opened by an OEP address (`capture_at`'s), held by its lease, captured from as
//! `capture_at` does (the same steps, the same result: §45 moved them behind the interface without a change).

use crate::acquire::{self, Held};
use serde_json::{Map, Value, json};
use wireskein_capture::driver::{Caps, Ctl, Device, Hold, LineCap, Thresholds};
use wireskein_capture::{Acquired, Request, Result};

/// How long a lease lasts unless renewed (the capture renews it while it runs).
const LEASE_MS: u32 = 30_000;

/// A probe as a list of devices names it.
pub(crate) fn label(unit: &str, product: Option<&str>) -> String {
    format!(
        "OEP probe {unit}{}",
        product.map(|p| format!(" ({p})")).unwrap_or_default()
    )
}

#[cfg(not(target_arch = "wasm32"))]
pub use system::Oep;

/// A probe reached by the system (a browser's page: `crate::browser::WebOep`).
#[cfg(not(target_arch = "wasm32"))]
mod system {
    use super::*;
    use crate::transport::{VENDOR_CLASS, VENDOR_PROTOCOL, VENDOR_SUBCLASS};
    use nusb::MaybeFuture;
    use wireskein_capture::driver::{Driver, Found, Open};

    pub struct Oep;

    impl Driver for Oep {
        fn kind(&self) -> &'static str {
            "oep"
        }
        fn about(&self) -> &'static str {
            "an OEP probe: oep:oep://UNIT_ID[?via=usb|bulk|hid|cdc|net|tcp:HOST:PORT|tty:PATH], oep:tcp://HOST[:PORT], oep:usb, \
             oep:/dev/... (a serial port by its path)"
        }
        /// The probes on USB: a device with OEP's vendor bulk interface, or any on the project's VID:PID (HID or CDC
        /// only); the serial number is the unit_id, `ways` its ways in (vendor, hid, cdc). Probes on a network (DNS-SD)
        /// or a UART bridge are not listed.
        fn list(&self) -> Result<Vec<Found>> {
            let list = nusb::list_devices()
                .wait()
                .map_err(|e| wireskein_capture::Error::Io(format!("USB devices: {e}")))?;
            let mut out = vec![];
            for d in list {
                let vendor = d.interfaces().any(|i| {
                    i.class() == VENDOR_CLASS && i.subclass() == VENDOR_SUBCLASS && i.protocol() == VENDOR_PROTOCOL
                });
                let ours = vendor || (d.vendor_id(), d.product_id()) == crate::transport::PROJECT_VID_PID;
                let Some(serial) = d.serial_number().filter(|_| ours) else {
                    continue;
                };
                let unit = serial.to_ascii_lowercase();
                let mut ways = vec![];
                if vendor {
                    ways.push("vendor");
                }
                if d.interfaces().any(|i| i.class() == 3) {
                    ways.push("hid");
                }
                if d.interfaces().any(|i| i.class() == 2 || i.class() == 0x0A) {
                    ways.push("cdc");
                }
                let mut facts = Map::new();
                facts.insert("unit_id".into(), json!(unit));
                facts.insert("ways".into(), json!(ways));
                facts.insert(
                    "vid_pid".into(),
                    json!(format!("{:04x}:{:04x}", d.vendor_id(), d.product_id())),
                );
                if let Some(p) = d.product_string() {
                    facts.insert("product".into(), json!(p));
                }
                out.push(Found {
                    source: format!("oep:oep://{unit}"),
                    label: label(&unit, d.product_string()),
                    facts,
                });
            }
            Ok(out)
        }
        fn open(&self, address: &str, how: &Open) -> Result<Box<dyn Device>> {
            let addr = acquire::address_of(address)?;
            let held = Held::open(&addr, address, &how.owner).map_err(|e| acquire::probe_error(address, e))?;
            Ok(Box::new(OepDevice::holding(held)))
        }
    }
}

pub struct OepDevice {
    held: Option<Held>,
}

impl OepDevice {
    /// A device on a host already open (a test's stand-in probe).
    #[cfg(test)]
    pub(crate) fn on(hst: crate::host::Host) -> OepDevice {
        OepDevice {
            held: Some(Held::on(hst)),
        }
    }
    /// A device on a probe opened, its lease taken.
    pub(crate) fn holding(held: Held) -> OepDevice {
        OepDevice { held: Some(held) }
    }
    fn held(&mut self) -> Result<&mut Held> {
        self.held
            .as_mut()
            .ok_or_else(|| wireskein_capture::Error::Runtime("the probe was let go".into()))
    }
}

impl Device for OepDevice {
    fn facts(&self) -> Map<String, Value> {
        let mut m = Map::new();
        if let Some(h) = &self.held {
            m.insert("address".into(), json!(h.target));
            if let Some(u) = h.addr.unit() {
                m.insert("unit_id".into(), json!(u));
            }
            m.insert("boot_id".into(), json!(h.boot_id));
        }
        m
    }
    fn hold(&self) -> Hold {
        match &self.held {
            Some(h) => Hold::Lease {
                owner: h.owner.clone(),
                ms: LEASE_MS,
            },
            None => Hold::None,
        }
    }
    /// What the probe declares and answers to a query (its lines by channel name from its capture functions'
    /// role_channels; the modes, the rates by how many lines, what it keeps: `learn`); its configure answers the rest (a capture asked beyond the probe is refused
    /// by it, with its reason). A line named by its label (S.N) is the probe's too, though not listed here.
    fn caps(&mut self) -> Result<Caps> {
        let facts = self.held()?.facts();
        let l = self.held()?.lines();
        let mut lines: Vec<LineCap> = l
            .logic
            .iter()
            .map(|id| LineCap {
                id: id.clone(),
                analog: false,
            })
            .collect();
        lines.extend(l.analog.iter().map(|id| LineCap {
            id: id.clone(),
            analog: true,
        }));
        let mut extra: Map<String, Value> = [("probe".to_string(), Value::Object(facts))].into_iter().collect();
        if let Some(hz) = l.analog_max_hz {
            extra.insert("analog_max_hz".into(), json!(hz));
        }
        if l.force {
            // "trigger now" (Ctl::force_trigger): the probe's force, in a one-shot, a repeat's waiting segment
            // and a group's event
            extra.insert("force_trigger".into(), json!(true));
        }
        let options = options(l.analog_max_hz, !l.analog.is_empty());
        Ok(Caps {
            lines,
            stream: l.takes.stream,
            memory: l.takes.memory,
            modes: l.takes.modes,
            triggers: l.takes.triggers,
            thresholds: Thresholds::Fixed,
            reductions: acquire::REDUCTIONS.iter().map(|s| s.to_string()).collect(),
            firmware: vec![],
            options,
            extra,
            ..Caps::default()
        })
    }
    fn capture(&mut self, req: &Request, ctl: &Ctl) -> Result<Acquired> {
        req.check()?;
        if req.threshold_v.is_some() {
            return Err(wireskein_capture::Error::Value(
                "an OEP probe's threshold is its own: no threshold to set".into(),
            ));
        }
        let h = self.held()?;
        let target = h.target.clone();
        Ok(h.capture(req, ctl).map_err(|e| acquire::probe_error(&target, e))?)
    }
    fn close(mut self: Box<Self>) -> Result<()> {
        if let Some(h) = self.held.take() {
            h.end();
        }
        Ok(())
    }
}

/// The settings of a capture an OEP probe takes beyond the shared form (`Caps::options`; acquire's request fields):
/// the trigger's arming and how long it is waited for, the logic inputs' glitch filter and hysteresis, the UART
/// link's speeds for reading back, and with analog lines their rate and length. The probe's configure refuses what
/// it cannot do, with its reason.
pub fn options(analog_max_hz: Option<u64>, analog: bool) -> Vec<wireskein_capture::OptionCap> {
    use wireskein_capture::{OptionCap, OptionKind};
    let mut v = vec![
        OptionCap::new(
            "arm_now",
            "Arm at once",
            OptionKind::Bool,
            json!(false),
            "",
            "Look for the trigger at once (OEP's arm 0), not after the samples kept before it.",
        ),
        OptionCap::new(
            "timeout_s",
            "Trigger timeout",
            OptionKind::Float {
                min: 0.01,
                max: 86_400.0,
            },
            json!(10.0),
            "s",
            "How long the trigger (and each part) is waited for before the capture fails.",
        ),
        OptionCap::new(
            "glitch_filter_ns",
            "Glitch filter",
            OptionKind::Int {
                min: 1,
                max: u32::MAX as i64,
            },
            Value::Null,
            "ns",
            "Pulses shorter than this are filtered out on the probe's logic inputs (none: no filter).",
        ),
        OptionCap::new(
            "input_hysteresis",
            "Input hysteresis",
            OptionKind::Bool,
            Value::Null,
            "",
            "The logic inputs' hysteresis on or off (none: the probe's own).",
        ),
        OptionCap::new(
            "fast",
            "UART link speeds",
            OptionKind::IntList {
                min: 1_200,
                max: 20_000_000,
            },
            Value::Null,
            "baud",
            "A probe on a UART link: the speeds its link is raised to for reading back (none: as the client remembers \
             this port and probe; an empty list: the boot speed).",
        ),
    ];
    if analog {
        v.push(OptionCap::new(
            "analog_rate_hz",
            "Analog rate",
            OptionKind::Int {
                min: 1,
                max: analog_max_hz.unwrap_or(u32::MAX as u64) as i64,
            },
            Value::Null,
            "Hz",
            "Samples a second of the analog lines (none: the logic rate).",
        ));
        v.push(OptionCap::new(
            "analog_samples",
            "Analog samples",
            OptionKind::Int { min: 1, max: i64::MAX },
            Value::Null,
            "",
            "How many analog samples (none: as long as the logic capture).",
        ));
    }
    v
}
