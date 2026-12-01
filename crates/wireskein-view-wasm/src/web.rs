//! The wasm-bindgen layer: [`WebCore`] (the session, in the web's core worker) and [`WebEngine`] (analyze and
//! decode, in a worker of their own). JSON in and out, the frame's shapes as a Float32Array.

use crate::core::{Core, Engine};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = console)]
    fn error(s: &str);
}

#[wasm_bindgen(start)]
pub fn start() {
    std::panic::set_hook(Box::new(|p| error(&format!("wireskein-view-wasm: {p}"))));
}

/// The session of the web app.
#[wasm_bindgen]
pub struct WebCore {
    core: Core,
    range_name: String,
}

#[wasm_bindgen]
impl WebCore {
    #[wasm_bindgen(constructor)]
    pub fn new() -> WebCore {
        WebCore {
            core: Core::new(),
            range_name: String::new(),
        }
    }
    /// A command (serde's JSON of `Command`); the outcome as JSON.
    pub fn apply(&mut self, cmd: &str) -> String {
        self.core.apply_json(cmd).to_string()
    }
    pub fn open_bytes(&mut self, name: &str, bytes: Vec<u8>, part: usize) -> String {
        self.core.open_bytes(name, bytes, part).to_string()
    }
    pub fn run_id(&mut self, id: &str) -> String {
        self.core.run_id(id).to_string()
    }
    pub fn key(&mut self, ctrl: bool, shift: bool, alt: bool, key: &str) -> String {
        self.core.key(ctrl, shift, alt, key).to_string()
    }
    pub fn step(&mut self, n: usize) -> bool {
        self.core.step(n)
    }
    pub fn busy(&self) -> bool {
        self.core.busy()
    }
    /// The next job to run in the engine's worker (JSON), or "".
    pub fn take_remote(&mut self) -> String {
        self.core.take_remote().map(|v| v.to_string()).unwrap_or_default()
    }
    pub fn finish_remote(&mut self, id: f64, result: &str) {
        self.core.finish_remote(id as u64, result)
    }
    /// The jobs out that were cancelled (their ids).
    pub fn take_cancelled_remote(&mut self) -> Vec<f64> {
        self.core
            .take_cancelled_remote()
            .into_iter()
            .map(|i| i as f64)
            .collect()
    }
    pub fn frame(&mut self, view: u32, w: f32, h: f32, char_px: f32, dt: f32) -> Vec<f32> {
        self.core.frame(view, w, h, char_px, dt)
    }
    /// The last frame's texts and areas (JSON).
    pub fn frame_json(&self) -> String {
        self.core.frame_json.clone()
    }
    pub fn pointer(&mut self, view: u32, ev: &str) -> String {
        self.core.pointer(view, ev).to_string()
    }
    pub fn bench_view(&mut self, zoom: f64, frame: u32, sweep: bool) {
        self.core.bench_view(zoom, frame, sweep)
    }
    pub fn state(&self) -> String {
        self.core.state().to_string()
    }
    pub fn list(&mut self, list: u32, first: usize, count: usize) -> String {
        self.core.list(list, first, count).to_string()
    }
    pub fn palette(&self, q: &str) -> String {
        self.core.palette(q).to_string()
    }
    pub fn keys(&self) -> String {
        self.core.keys().to_string()
    }
    pub fn texts(&self) -> String {
        self.core.texts().to_string()
    }
    pub fn protocols(&self) -> String {
        self.core.protocols().to_string()
    }
    /// The selected range as a WireSkein file's bytes (its name in `range_name`); throws its error.
    pub fn range_bytes(&mut self, id: &str) -> Result<Vec<u8>, JsError> {
        let (name, bytes) = self
            .core
            .range_bytes((!id.is_empty()).then(|| id.to_string()))
            .map_err(|e| JsError::new(&e))?;
        self.range_name = name;
        Ok(bytes)
    }
    /// The file name of the last `range_bytes`.
    pub fn range_name(&self) -> String {
        self.range_name.clone()
    }
    pub fn summary_bytes(&self) -> f64 {
        self.core.summary_bytes() as f64
    }
}

impl Default for WebCore {
    fn default() -> Self {
        WebCore::new()
    }
}

/// Analyze and decode, apart from the session.
#[wasm_bindgen]
pub struct WebEngine {
    engine: Engine,
}

#[wasm_bindgen]
impl WebEngine {
    #[wasm_bindgen(constructor)]
    pub fn new() -> WebEngine {
        WebEngine { engine: Engine::new() }
    }
    pub fn set_bytes(&mut self, name: &str, bytes: Vec<u8>) {
        self.engine.set_bytes(name, bytes)
    }
    pub fn run(&mut self, part: usize, request: &str) -> String {
        self.engine.run(part, request)
    }
}

impl Default for WebEngine {
    fn default() -> Self {
        WebEngine::new()
    }
}
