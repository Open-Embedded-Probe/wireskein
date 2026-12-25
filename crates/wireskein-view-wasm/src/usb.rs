//! The page's WebUSB for an OEP probe (`wireskein_oep::browser`): what `web/src/usb.ts` puts on `globalThis.wskUsb` of
//! the core's worker, called from here, and what comes in handed back by the exports below.
//!
//! A call that waits on the browser's promises suspends the whole wasm call it is in (JavaScript Promise Integration):
//! `WebTask::run` is the only export it may happen in, and the core's other calls (frames, commands, `usb_came`) go on
//! in between.
// (wasm-bindgen marks both sides of it experimental, as the standard was when it was added)
#![allow(deprecated)]

use std::sync::{Arc, Mutex};
use std::time::Duration;
use wasm_bindgen::prelude::*;
use wireskein_oep::browser::{Inlet, Link, Page, Shape, WebProbe};
use wireskein_oep::kept::Keeps;
use wireskein_oep::{Error, Result};
use wireskein_view::capture::{CaptureTask, TaskKind};

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = wskUsb, js_name = list, suspending, catch)]
    fn js_list() -> std::result::Result<JsValue, JsValue>;
    #[wasm_bindgen(js_namespace = wskUsb, js_name = open, suspending, catch)]
    fn js_open(id: u32, serial: &str) -> std::result::Result<JsValue, JsValue>;
    #[wasm_bindgen(js_namespace = wskUsb, js_name = send, suspending, catch)]
    fn js_send(id: u32, data: Vec<u8>) -> std::result::Result<JsValue, JsValue>;
    #[wasm_bindgen(js_namespace = wskUsb, js_name = wait, suspending, catch)]
    fn js_wait(id: u32, ms: f64) -> std::result::Result<JsValue, JsValue>;
    #[wasm_bindgen(js_namespace = wskUsb, js_name = sleep, suspending, catch)]
    fn js_sleep(ms: f64) -> std::result::Result<JsValue, JsValue>;
    #[wasm_bindgen(js_namespace = wskUsb, js_name = close)]
    fn js_close(id: u32);
    #[wasm_bindgen(js_namespace = wskUsb, js_name = kept)]
    fn js_kept(unit: &str) -> Option<String>;
    #[wasm_bindgen(js_namespace = wskUsb, js_name = keep)]
    fn js_keep(unit: &str, text: &str);
    #[wasm_bindgen(js_namespace = performance, js_name = now)]
    fn now_ms() -> f64;
    #[wasm_bindgen(js_namespace = Date, js_name = now)]
    fn unix_ms() -> f64;
    #[wasm_bindgen(js_namespace = Math, js_name = random)]
    fn random() -> f64;
}

/// The page's clock and wait given to the device code (once, as the module starts).
pub fn clock() {
    wireskein_capture::clock::install(wireskein_capture::clock::Hooks {
        now_ms: || now_ms(),
        unix_ms: || unix_ms(),
        sleep_ms: |ms| {
            let _ = js_sleep(ms);
        },
        // (a session's id: any but the last one's)
        random_u32: || (random() * 4_294_967_296.0) as u32,
    });
}

/// A JavaScript error in its own words.
pub(crate) fn said(e: JsValue) -> String {
    match e.dyn_ref::<js_error::Error>() {
        Some(e) => e.message(),
        None => e.as_string().unwrap_or_else(|| format!("{e:?}")),
    }
}

mod js_error {
    use wasm_bindgen::prelude::*;
    #[wasm_bindgen]
    extern "C" {
        pub type Error;
        #[wasm_bindgen(method, getter)]
        pub fn message(this: &Error) -> String;
    }
}

/// Where what comes in for the probe open goes (one at a time: a core runs one device task at a time).
static INLET: Mutex<Option<(u32, Inlet)>> = Mutex::new(None);

fn inlet<T>(id: u32, f: impl FnOnce(&Inlet) -> T) -> Option<T> {
    let i = INLET
        .lock()
        .ok()?
        .as_ref()
        .filter(|(k, _)| *k == id)
        .map(|(_, i)| i.clone())?;
    Some(f(&i))
}

/// A transfer came back for the probe open as `id`, `inflight` others still queued -> whether to send it out again now
/// (else once `usb_room`).
#[wasm_bindgen]
pub fn usb_came(id: u32, data: Vec<u8>, inflight: u32) -> bool {
    inlet(id, |i| i.came(data, inflight as u64)).unwrap_or(false)
}
#[wasm_bindgen]
pub fn usb_room(id: u32) -> bool {
    inlet(id, |i| i.room()).unwrap_or(false)
}
/// Nothing more comes in for `id`: `why` (unplugged).
#[wasm_bindgen]
pub fn usb_ended(id: u32, why: &str) {
    inlet(id, |i| i.ended(why));
}

pub struct WebUsb;

impl Page for WebUsb {
    fn list(&self) -> Result<Vec<WebProbe>> {
        let v = js_list().map_err(|e| Error::Io(format!("WebUSB: {}", said(e))))?;
        let v: serde_json::Value = serde_json::from_str(&v.as_string().unwrap_or_default()).unwrap_or_default();
        let n = |d: &serde_json::Value, k: &str| d[k].as_u64().unwrap_or(0) as u16;
        Ok(v.as_array()
            .into_iter()
            .flatten()
            .map(|d| WebProbe {
                serial: d["serial"].as_str().unwrap_or_default().to_string(),
                product: d["product"].as_str().filter(|s| !s.is_empty()).map(str::to_string),
                vid: n(d, "vid"),
                pid: n(d, "pid"),
            })
            .collect())
    }
    fn open(&self, serial: &str, inlet: Inlet) -> Result<Box<dyn Link>> {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if let Ok(mut i) = INLET.lock() {
            *i = Some((id, inlet));
        }
        let v = js_open(id, serial).map_err(|e| Error::Io(format!("USB open: {}", said(e))))?;
        let v: serde_json::Value = serde_json::from_str(&v.as_string().unwrap_or_default()).unwrap_or_default();
        let n = |k: &str| v[k].as_u64().unwrap_or(0) as usize;
        Ok(Box::new(Opened {
            id,
            shape: Shape {
                packet: n("packet"),
                transfer: n("transfer"),
                depth: n("depth"),
            },
        }))
    }
    fn keeps(&self) -> Option<Arc<dyn Keeps>> {
        Some(Arc::new(WebUsb))
    }
}

impl Keeps for WebUsb {
    fn get(&self, unit: &str) -> Option<String> {
        js_kept(unit)
    }
    fn set(&self, unit: &str, text: &str) {
        js_keep(unit, text)
    }
}

struct Opened {
    id: u32,
    shape: Shape,
}

impl Link for Opened {
    fn send(&self, data: &[u8]) -> Result<()> {
        js_send(self.id, data.to_vec())
            .map(|_| ())
            .map_err(|e| Error::Io(format!("USB write: {}", said(e))))
    }
    fn wait(&self, d: Duration) {
        let _ = js_wait(self.id, d.as_secs_f64() * 1000.0);
    }
    fn close(&self) {
        js_close(self.id);
        if let Ok(mut i) = INLET.lock()
            && i.as_ref().is_some_and(|(k, _)| *k == self.id)
        {
            *i = None;
        }
    }
    fn shape(&self) -> Shape {
        self.shape
    }
}

/// A device's task run apart from the core (`Core::take_held`): its `run` is suspended while it waits on the browser,
/// the core answering meanwhile.
#[wasm_bindgen]
pub struct WebTask {
    pub(crate) task: Mutex<Option<CaptureTask>>,
    kind: TaskKind,
}

impl WebTask {
    pub(crate) fn new(t: CaptureTask) -> WebTask {
        WebTask {
            kind: t.kind(),
            task: Mutex::new(Some(t)),
        }
    }
}

#[wasm_bindgen]
impl WebTask {
    /// Whether it is a capture (else a listing, or a device opened).
    pub fn captures(&self) -> bool {
        self.kind == TaskKind::Capture
    }
    /// Its work, to the end.
    #[wasm_bindgen(jspi)]
    pub fn run(&self) {
        // (no lock is held while it runs)
        let t = self.task.lock().ok().and_then(|mut t| t.take());
        if let Some(mut t) = t {
            t.run();
            if let Ok(mut to) = self.task.lock() {
                *to = Some(t);
            }
        }
    }
}
