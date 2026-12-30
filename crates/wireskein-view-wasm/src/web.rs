//! The wasm-bindgen layer: [`WebCore`] (the session, in the web's core worker) and [`WebEngine`] (analyze and
//! decode, in a worker of their own). JSON in and out, the frame's shapes as a Float32Array.

use crate::core::{Core, Engine, EngineChange};
use std::sync::Arc;
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = console)]
    fn error(s: &str);
}

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = Math)]
    fn random() -> f64;
}

#[wasm_bindgen]
extern "C" {
    type Date;
    #[wasm_bindgen(constructor)]
    fn new() -> Date;
    #[wasm_bindgen(method, js_name = getFullYear)]
    fn year(this: &Date) -> f64;
    #[wasm_bindgen(method, js_name = getMonth)]
    fn month(this: &Date) -> f64;
    #[wasm_bindgen(method, js_name = getDate)]
    fn day(this: &Date) -> f64;
    #[wasm_bindgen(method, js_name = getHours)]
    fn hours(this: &Date) -> f64;
    #[wasm_bindgen(method, js_name = getMinutes)]
    fn minutes(this: &Date) -> f64;
    #[wasm_bindgen(method, js_name = getSeconds)]
    fn seconds(this: &Date) -> f64;
    #[wasm_bindgen(method, js_name = getTimezoneOffset)]
    fn zone_offset(this: &Date) -> f64;
}

/// The browser's time now as the notes' log writes it ("2026-12-10T10:00:00+09:00"; the session's `clock`: a note's
/// withdrawal, an undo, written at it).
fn local_now() -> String {
    let d = Date::new();
    let off = -(d.zone_offset() as i64);
    let sign = if off >= 0 { '+' } else { '-' };
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{sign}{:02}:{:02}",
        d.year() as i64,
        d.month() as i64 + 1,
        d.day() as i64,
        d.hours() as i64,
        d.minutes() as i64,
        d.seconds() as i64,
        off.abs() / 60,
        off.abs() % 60
    )
}

#[wasm_bindgen(start)]
pub fn start() {
    std::panic::set_hook(Box::new(|p| error(&format!("wireskein-view-wasm: {p}"))));
    crate::usb::clock();
    // (the ids of the captures taken here)
    wireskein_io::write::lend_random(|| random().to_bits());
}

/// The session of the web app.
#[wasm_bindgen]
pub struct WebCore {
    core: Core,
    range_name: String,
    /// the bytes `engine_change` found new, for `engine_bytes`
    engine: Option<(String, Arc<Vec<u8>>)>,
}

#[wasm_bindgen]
impl WebCore {
    #[wasm_bindgen(constructor)]
    pub fn new() -> WebCore {
        let mut core = Core::new();
        core.s.clock = Some(local_now);
        WebCore {
            core,
            range_name: String::new(),
            engine: None,
        }
    }
    /// A command (serde's JSON of `Command`); the outcome as JSON.
    pub fn apply(&mut self, cmd: &str) -> String {
        self.core.apply_json(cmd).to_string()
    }
    /// Files opened together, by the recordings they are (`wireskein_io::joined::together`; `names`: a JSON list,
    /// `bytes`: the files' one after another, `sizes` long): a list of {"files": [places], "name", "text"}, the last
    /// two for a channel a file made one.
    pub fn together(&self, names: &str, bytes: &[u8], sizes: &[u32]) -> String {
        let names: Vec<String> = serde_json::from_str(names).unwrap_or_default();
        let mut rest = bytes;
        let files: Vec<(&str, &[u8])> = (names.iter().zip(sizes))
            .map(|(n, &k)| {
                let (one, after) = rest.split_at((k as usize).min(rest.len()));
                rest = after;
                (n.as_str(), one)
            })
            .collect();
        let all: Vec<serde_json::Value> = (wireskein_io::joined::together(&files).into_iter())
            .map(|(of, one)| match one {
                Some((name, text)) => serde_json::json!({"files": of, "name": name, "text": text}),
                None => serde_json::json!({"files": of}),
            })
            .collect();
        serde_json::Value::Array(all).to_string()
    }
    pub fn open_bytes(&mut self, name: &str, bytes: Vec<u8>, part: usize) -> String {
        self.core.open_bytes(name, bytes, part).to_string()
    }
    pub fn open_bytes_from(&mut self, name: &str, bytes: Vec<u8>, part: usize, origin: &str) -> String {
        self.core.open_bytes_from(name, bytes, part, origin).to_string()
    }
    /// Capture `capture` of the run open (`part`: the part's number in the file, negative for the first).
    pub fn open_run_capture_bytes(&mut self, capture: usize, bytes: Vec<u8>, part: i32, origin: &str) -> String {
        let part = usize::try_from(part).ok();
        self.core
            .open_run_capture_bytes(capture, bytes, part, origin)
            .to_string()
    }
    pub fn open_reference_bytes(&mut self, name: &str, bytes: Vec<u8>) -> String {
        self.core.open_reference_bytes(name, bytes).to_string()
    }
    pub fn open_beside_bytes(&mut self, name: &str, bytes: Vec<u8>, origin: &str) -> String {
        self.core.open_beside_bytes(name, bytes, origin).to_string()
    }
    /// What tells which files opened together were captured together (`wireskein_io::alignment::laid_bytes`): a JSON
    /// object for `sets`, "null" for a file that is no WireSkein one.
    pub fn laid(&self, name: &str, bytes: &[u8]) -> String {
        let l = wireskein_io::alignment::laid_bytes(name, bytes);
        serde_json::json!(l.map(|l| (l.name, l.id, l.to))).to_string()
    }
    /// Those files (a JSON list of what `laid` gave for each) by the captures they are: a list of their places, each
    /// one's first the recording the others are shown under.
    pub fn sets(&self, laid: &str) -> String {
        type Laid = Option<(String, String, Vec<(String, String)>)>;
        let files: Vec<Laid> = serde_json::from_str(laid).unwrap_or_default();
        let files: Vec<_> = files
            .into_iter()
            .map(|f| f.map(|(name, id, to)| wireskein_io::alignment::Laid { name, id, to }))
            .collect();
        serde_json::json!(wireskein_io::alignment::sets(&files)).to_string()
    }
    pub fn run_id(&mut self, id: &str) -> String {
        self.core.run_id(id).to_string()
    }
    /// A text typed into a field of the ribbon (`Core::typed`).
    pub fn typed(&mut self, edit: &str, text: &str) -> String {
        self.core.typed(edit, text).to_string()
    }
    /// Every text made longer by `percent` of its length (0: as written), in this worker: what the screen is tried
    /// with for a language whose words are longer (`text::stretch`; the page's `stretch=50`).
    pub fn stretch(&self, percent: u32) {
        wireskein_view::text::stretch(percent);
    }
    /// How what was measured fits its room (JSON, `Core::fit`).
    pub fn fit(&self, asked: &str) -> String {
        self.core.fit(asked).to_string()
    }
    pub fn key(&mut self, ctrl: bool, shift: bool, alt: bool, key: &str) -> String {
        self.core.key(ctrl, shift, alt, key).to_string()
    }
    pub fn step(&mut self, n: usize) -> bool {
        self.core.step(n)
    }
    /// Whether a capture waits to be run (`run_capture`): the session says it runs already.
    pub fn capture_held(&mut self) -> bool {
        self.core.capture_held()
    }
    /// The capture held run to its end (it blocks) and its recording opened (true then).
    pub fn run_capture(&mut self) -> bool {
        self.core.run_capture()
    }
    /// The page's WebUSB is there (`globalThis.wskUsb`): the probes the user gives it are devices here.
    pub fn give_usb(&mut self) {
        self.core.give_usb(Arc::new(crate::usb::WebUsb));
    }
    /// Whether the task held waits on the browser: run apart (`take_held`), not by `run_capture`.
    pub fn capture_apart(&self) -> bool {
        self.core.capture_apart()
    }
    pub fn take_held(&mut self) -> Option<crate::usb::WebTask> {
        self.core.take_held().map(crate::usb::WebTask::new)
    }
    /// A task run apart given back (true: its recording was opened).
    pub fn finish_held(&mut self, t: crate::usb::WebTask) -> bool {
        match t.task.into_inner().ok().flatten() {
            Some(t) => self.core.finish_held(t),
            None => false,
        }
    }
    /// The task run apart threw `why` and is lost: ended as failed.
    pub fn lost_held(&mut self, why: &str) {
        self.core.lost_held(why)
    }
    /// What the capture running apart has taken put into its growing recording (true: something came).
    pub fn pump_live(&mut self) -> bool {
        self.core.pump_live()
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
    /// Summaries of made-up lines handed out too (to the summary workers).
    pub fn set_summaries_apart(&mut self, on: bool) {
        self.core.set_summaries_apart(on)
    }
    /// A block of a summary built in a summary worker (`WebSummary`).
    pub fn feed_remote(&mut self, id: f64, counts: Vec<u32>, ends: Vec<u8>, last: bool, progress: f64) {
        self.core.feed_remote(id as u64, counts, ends, last, progress)
    }
    pub fn fail_remote(&mut self, id: f64, error: &str) {
        self.core.fail_remote(id as u64, error)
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
    /// A terminal's rows in view (JSON, `Core::terminal`).
    pub fn terminal(&mut self, id: u32, first: usize, count: usize) -> String {
        self.core.terminal(id, first, count).to_string()
    }
    /// A terminal's rows as text to copy.
    pub fn terminal_text(&mut self, id: u32) -> String {
        self.core.terminal_text(id)
    }
    /// What a job made for the frontend (JSON, `Core::take_delivery`), or "".
    pub fn take_delivery(&mut self) -> String {
        self.core.take_delivery().map(|v| v.to_string()).unwrap_or_default()
    }
    pub fn bench_view(&mut self, zoom: f64, frame: u32, sweep: bool) {
        self.core.bench_view(zoom, frame, sweep)
    }
    pub fn events(&mut self, now: f64) -> String {
        self.core.events(now).to_string()
    }
    /// The rules of automated actions on what happened (`now`: Unix seconds): how many acted.
    pub fn automate(&mut self, now: f64) -> u32 {
        self.core.automate(now)
    }
    pub fn api(&mut self, method: &str, path: &str, query: &str, body: &[u8]) -> String {
        self.core.api(method, path, query, body).to_string()
    }
    /// The request waiting for the jobs, answered once they are done (or `now`); "" while it still waits.
    pub fn api_waiting(&mut self, busy: bool, now: bool) -> String {
        self.core
            .api_waiting(busy, now)
            .map(|v| v.to_string())
            .unwrap_or_default()
    }
    /// A wave view drawn apart for a picture (`view` < 0: the focused one; the range from `query`'s `t0` / `t1` or
    /// `from` / `to`, else what the view shows): its instances, its texts in `frame_json`.
    pub fn shot(&mut self, view: i32, query: &str, w: f32, h: f32, char_px: f32) -> Result<Vec<f32>, JsError> {
        let range = self.core.query_range(query).map_err(|e| JsError::new(&e))?;
        self.core
            .shot((view >= 0).then_some(view as u32), range, w, h, char_px)
            .map_err(|e| JsError::new(&e))
    }
    pub fn state(&self) -> String {
        self.core.state().to_string()
    }
    pub fn list(&mut self, list: u32, first: usize, count: usize) -> String {
        self.core.list(list, first, count).to_string()
    }
    pub fn delay_rows(&self, first: usize, count: usize) -> String {
        self.core.delay_rows(first, count).to_string()
    }
    pub fn period_rows(&self, first: usize, count: usize) -> String {
        self.core.period_rows(first, count).to_string()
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
    pub fn draft_templates(&self) -> String {
        self.core.draft_templates().to_string()
    }
    pub fn draft_text(&self, path: &str, text: &str, cursor: usize) -> String {
        self.core.draft_text(path, text, cursor).to_string()
    }
    /// The protocol tables in use, for the verification of a run in a worker of its own (`verify_run`).
    pub fn protocol_tables(&self) -> String {
        serde_json::json!(self.core.s.protocol_tables()).to_string()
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
    /// The capture started while a recording was open, once, as the command for the new tab's core (JSON; empty:
    /// none was started).
    pub fn take_capture_handoff(&mut self) -> String {
        self.core.take_capture_handoff().unwrap_or_default()
    }
    /// `n` captures were started in the page so far, some by its other tabs' cores: the next one here is numbered
    /// after them (its recording's name).
    pub fn captures_seen(&self, n: u32) {
        wireskein_view::capture::captures_seen(n as u64);
    }
    /// The range asked to be opened in a tab of its own, once, as a WireSkein file's bytes (its name in
    /// `range_name`); empty when none was asked; throws its error.
    pub fn take_tab_bytes(&mut self, id: &str) -> Result<Vec<u8>, JsError> {
        match self.core.take_tab_bytes((!id.is_empty()).then(|| id.to_string())) {
            None => Ok(vec![]),
            Some(Err(e)) => Err(JsError::new(&e)),
            Some(Ok((name, bytes))) => {
                self.range_name = name;
                Ok(bytes)
            }
        }
    }
    /// How many files "a file per marker" makes.
    pub fn marker_files(&self) -> u32 {
        self.core.marker_files() as u32
    }
    /// The `i`-th of them as a WireSkein file's bytes (its name in `range_name`); throws its error.
    pub fn marker_file_bytes(&mut self, i: u32, id: &str) -> Result<Vec<u8>, JsError> {
        let (name, bytes) = self
            .core
            .marker_file_bytes(i as usize, (!id.is_empty()).then(|| id.to_string()))
            .map_err(|e| JsError::new(&e))?;
        self.range_name = name;
        Ok(bytes)
    }
    pub fn summary_bytes(&self) -> f64 {
        self.core.summary_bytes() as f64
    }
    /// The bytes of the last outcome's file (its `"file"`: name and type), once; empty when there is none.
    pub fn take_file(&mut self) -> Vec<u8> {
        self.core.take_file().map(|b| b.to_vec()).unwrap_or_default()
    }
    /// The recording open (its generation), -1 for none.
    pub fn generation(&self) -> f64 {
        self.core.generation().map(|g| g as f64).unwrap_or(-1.0)
    }
    /// What the engine's worker is to hold since the last call: 0 as it was, 1 new bytes (`engine_name`,
    /// `engine_bytes`), 2 none.
    pub fn engine_change(&mut self) -> u8 {
        match self.core.engine_change() {
            EngineChange::Same => 0,
            EngineChange::Bytes(n, b) => {
                self.engine = Some((n, b));
                1
            }
            EngineChange::None => {
                self.engine = None;
                2
            }
        }
    }
    /// The name of the bytes `engine_change` gave 1 for.
    pub fn engine_name(&self) -> String {
        self.engine.as_ref().map(|e| e.0.clone()).unwrap_or_default()
    }
    /// The bytes `engine_change` gave 1 for, once: a copy when `copy` (false: the frontend has them already).
    pub fn engine_bytes(&mut self, copy: bool) -> Vec<u8> {
        self.engine
            .take()
            .filter(|_| copy)
            .map(|e| e.1.to_vec())
            .unwrap_or_default()
    }
    /// The recordings shown under the one open, each by the number its jobs carry (`ref`): an engine of its own for
    /// each, let go with it.
    pub fn other_generations(&self) -> Vec<f64> {
        self.core.other_generations().into_iter().map(|g| g as f64).collect()
    }
    /// One's name, for the engine that runs its analysis ("" without one).
    pub fn other_name(&self, g: f64) -> String {
        self.core.other_bytes(g as u64).map(|r| r.0).unwrap_or_default()
    }
    /// One's bytes (a copy), for the engine that runs its analysis; empty without one.
    pub fn other_bytes(&self, g: f64) -> Vec<u8> {
        self.core
            .other_bytes(g as u64)
            .map(|r| r.1.to_vec())
            .unwrap_or_default()
    }
    /// A question about the recording open waits for its answer.
    pub fn asking(&self) -> bool {
        self.core.s.confirm().is_some()
    }
}

impl Default for WebCore {
    fn default() -> Self {
        WebCore::new()
    }
}

/// A line's summary built apart from the session (a summary worker): the blocks it reads gathered until taken.
#[wasm_bindgen]
pub struct WebSummary {
    build: wireskein_view::job::RemoteSummary,
    counts: Vec<u32>,
    ends: Vec<u8>,
    last: bool,
}

#[wasm_bindgen]
impl WebSummary {
    /// The build a summary job's request (`{"summary": ...}`, JSON) asks for; throws when it cannot be made here.
    #[wasm_bindgen(constructor)]
    pub fn new(request: &str) -> Result<WebSummary, JsError> {
        let v: serde_json::Value = serde_json::from_str(request).map_err(|e| JsError::new(&e.to_string()))?;
        let build = wireskein_view::job::RemoteSummary::from_request(&v).map_err(|e| JsError::new(&e))?;
        Ok(WebSummary {
            build,
            counts: vec![],
            ends: vec![],
            last: false,
        })
    }
    /// One block read (gathered); false once the last one is.
    pub fn step(&mut self) -> bool {
        match self.build.read() {
            Some(b) => {
                let last = b.is_last();
                b.append_parts(&mut self.counts, &mut self.ends);
                self.last = last;
                !last
            }
            None => {
                self.last = true;
                false
            }
        }
    }
    /// The buckets gathered since the last take: their changes.
    pub fn take_counts(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.counts)
    }
    /// Their ends (bit 0 the level at the start, bit 1 at the end).
    pub fn take_ends(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.ends)
    }
    /// The last block is among those gathered.
    pub fn last(&self) -> bool {
        self.last
    }
    pub fn fraction(&self) -> f64 {
        self.build.fraction()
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

#[wasm_bindgen]
extern "C" {
    /// A run's files as the page has them, and who is told how far its verification is (`verify.worker.ts`).
    #[wasm_bindgen(
        typescript_type = "{ read(file: string): Uint8Array; step(phase: string, done: number, total: number): boolean }"
    )]
    pub type RunFiles;
    #[wasm_bindgen(method, structural, catch)]
    fn read(this: &RunFiles, file: &str) -> Result<Vec<u8>, JsValue>;
    #[wasm_bindgen(method, structural)]
    fn step(this: &RunFiles, phase: &str, done: u32, total: u32) -> bool;
}

struct PageRun<'a> {
    name: &'a str,
    files: &'a RunFiles,
}

impl wireskein_verify::files::Files for PageRun<'_> {
    fn name(&self) -> String {
        self.name.into()
    }
    fn run_json(&self) -> Result<String, String> {
        let b = self.files.read("run.json").map_err(crate::usb::said)?;
        String::from_utf8(b).map_err(|e| format!("{}/run.json: {e}", self.name))
    }
    fn capture(&self, file: &str) -> Result<wireskein_io::Capture, String> {
        let b = self.files.read(file).map_err(crate::usb::said)?;
        wireskein_io::read_bytes(&b).map_err(|e| format!("{file}: {e}"))
    }
}

/// A test run verified in the page (`verify::run_report`: the report as JSON). `tables`: `WebCore::protocol_tables`.
#[wasm_bindgen]
pub fn verify_run(name: &str, files: &RunFiles, tables: &str) -> String {
    let tables = serde_json::from_str(tables).unwrap_or_default();
    crate::verify::run_report(&PageRun { name, files }, tables, |phase, done, total| {
        files.step(phase, done as u32, total as u32)
    })
    .dumps()
}
