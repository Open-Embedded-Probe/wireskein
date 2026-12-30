//! The web's half of a frontend in plain Rust (tested natively): a [`Session`] driven by commands as JSON, its wave
//! panels' frames as display lists ([`crate::paint`]), their pointer as commands ([`crate::input`]), its state, lists,
//! palette, keys and texts as JSON. The wasm-bindgen layer ([`crate::web`]) only passes these through.
//!
//! Jobs: summaries are stepped here (`step`), a block a step, between frames. Analyze and decode run apart (the
//! web: a worker of their own, [`Engine`]): `take_remote` hands one out with what it needs, `finish_remote` gives
//! its document back.

use crate::input::{PointerEvent, WaveInput};
use crate::paint::{self, Areas};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use wireskein_view::capture::CaptureTask;
use wireskein_view::command::{Command, KeyChord, ViewId};
use wireskein_view::digital::Block;
use wireskein_view::document::{Document, Source};
use wireskein_view::events::Watch;
use wireskein_view::job::{Job, JobKind};
use wireskein_view::list::ListId;
use wireskein_view::remote::{Reply, Request};
use wireskein_view::session::{Delivery, Outcome};
use wireskein_view::{MemSize, Session, Viewport};

/// The result of a command as JSON: `{"ok": true}` with `"text": {name, mime, text}` for an export, `"file": {name,
/// mime, origin, overwrite}` for a file to keep (its bytes apart: `Core::take_file`; `origin`: where to write it
/// back, else null: a download; `overwrite`: even when it changed there since it was fetched) or `"ui": name` for what only the frontend does;
/// `{"ok": false, "error": message}`.
pub fn outcome_json(r: Result<Outcome, String>) -> Value {
    match r {
        Ok(Outcome::None) => json!({"ok": true}),
        Ok(Outcome::Copy { text, said }) => json!({"ok": true, "copy": {"text": text, "said": said}}),
        Ok(Outcome::Text { name, mime, text }) => {
            json!({"ok": true, "text": {"name": name, "mime": mime, "text": text}})
        }
        Ok(Outcome::File {
            name,
            mime,
            origin,
            overwrite,
            ..
        }) => {
            json!({"ok": true, "file": {"name": name, "mime": mime, "origin": origin, "overwrite": overwrite}})
        }
        Ok(Outcome::Ui(a)) => json!({"ok": true, "ui": a}),
        Err(e) => json!({"ok": false, "error": e}),
    }
}

/// What the engine's worker is to hold since it was last asked (`Core::engine_change`).
#[derive(Clone, Debug, PartialEq)]
pub enum EngineChange {
    /// as it was
    Same,
    /// the bytes of the recording open now (a recording opened from bytes, or its markers written into them)
    Bytes(String, Arc<Vec<u8>>),
    /// none: the recording open has no bytes (a made-up one) or none is open
    None,
}

/// A job handed out to run apart.
struct Remote {
    job: Job,
    request: Value,
}

/// A frame's numbers.
#[derive(Clone, Copy, Debug, Default)]
pub struct FrameStats {
    pub shapes: usize,
    pub texts: usize,
}

pub struct Core {
    pub s: Session,
    waves: HashMap<u32, WaveInput>,
    remote: Vec<Remote>,
    /// summaries handed out too (`set_summaries_apart`)
    summaries_apart: bool,
    /// the last `Outcome::File`'s bytes, for the frontend to take
    file: Option<Arc<Vec<u8>>>,
    /// the bytes the engine was last told of: the recording's generation and their address (a new recording may
    /// get the address of bytes let go)
    engine_bytes: Option<(u64, usize)>,
    /// the last frame's texts and areas (JSON)
    pub frame_json: String,
    pub stats: FrameStats,
    /// what changed, told as events (`events`)
    watch: Watch,
    /// an automation request waiting for the jobs (`api`), and what they delivered meanwhile (its own: not the
    /// screen's)
    api_wait: Option<Reply>,
    api_deliveries: Vec<Delivery>,
    /// a capture taken (the session says it runs) and not run yet: the frontend shows that it captures, then has it
    /// run (`run_capture`)
    capture: Option<CaptureTask>,
    /// the page's USB is there (`give_usb`): a listing and an OEP probe's tasks wait on the browser
    usb: bool,
    /// such a task taken and not given back yet (`take_held`), as it was: none other is taken meanwhile
    out: Option<CaptureTask>,
}

/// A source whose tasks wait on the browser (its promises: the call suspended, never in place).
fn on_usb(source: Option<&str>) -> bool {
    source.is_none_or(|s| s.starts_with("oep:"))
}

impl Default for Core {
    fn default() -> Self {
        Core::new()
    }
}

impl Core {
    pub fn new() -> Self {
        let mut s = Session::new();
        // the web's device: the demo taken at once (wireskein_capture::demo_now), its recordings as a file's bytes
        // (the engine reads bytes); the native app's drivers do not run in a browser
        s.set_capture_registry(wireskein_capture::Registry::new().with(Box::new(wireskein_capture::demo_now::DemoNow)));
        s.capture.as_bytes = true;
        // the page holds its recordings as tabs, a core each: a capture started while one is open here is taken in
        // a new tab (`take_capture_handoff`)
        s.capture_in_tab = true;
        // its devices listed (the demo's: they never change)
        let _ = s.apply(Command::Capture(wireskein_view::capture::CaptureCmd::Refresh));
        s.step_capture_tasks();
        Core {
            s,
            waves: HashMap::new(),
            remote: vec![],
            summaries_apart: false,
            file: None,
            engine_bytes: None,
            frame_json: String::new(),
            stats: FrameStats::default(),
            watch: Watch::new(),
            api_wait: None,
            api_deliveries: vec![],
            capture: None,
            usb: false,
            out: None,
        }
    }

    /// The OEP probes the user gives the page (`page`: its WebUSB) are devices here from now on, beside the demo;
    /// listed again. Their tasks, and every listing, are to be run apart (`capture_apart`).
    pub fn give_usb(&mut self, page: std::sync::Arc<dyn wireskein_oep::browser::Page>) {
        let r = wireskein_capture::Registry::new()
            .with(Box::new(wireskein_oep::browser::WebOep::new(page)))
            .with(Box::new(wireskein_capture::demo_now::DemoNow));
        self.s.set_capture_registry(r);
        self.usb = true;
        let _ = self.apply(Command::Capture(wireskein_view::capture::CaptureCmd::Refresh));
    }

    /// Whether a capture waits to be run (`run_capture`), or a task that waits on the browser (`capture_apart`).
    /// What a device does at once (a listing, the demo opened) is done here in place; a capture is only taken: the
    /// web has no thread for it, and a capture run inside the command that started it left the screen as it was
    /// until the recording was there (it looked hung).
    pub fn capture_held(&mut self) -> bool {
        if self.capture.is_none() && self.out.is_none() {
            let usb = self.usb;
            self.capture = self.s.step_device_tasks(|_, source| usb && on_usb(source));
        }
        self.capture.is_some()
    }

    /// Whether the task held waits on the browser: it is run apart from this core (`take_held`, `CaptureTask::run`
    /// in a call that can be suspended), which answers the screen meanwhile, and given back (`finish_held`).
    pub fn capture_apart(&self) -> bool {
        self.usb && self.capture.as_ref().is_some_and(|t| on_usb(t.source()))
    }

    /// The task held, to be run apart.
    pub fn take_held(&mut self) -> Option<CaptureTask> {
        let t = self.capture.take()?;
        self.out = Some(t.twin());
        Some(t)
    }

    /// A task run apart given back (true: its recording was opened).
    pub fn finish_held(&mut self, t: CaptureTask) -> bool {
        self.out = None;
        let opened = self.s.finish_capture_task(t);
        self.capture_held();
        opened
    }

    /// The task run apart never came back (its call threw `why`: the module stopped where it panicked): ended as
    /// failed, what it had taken kept.
    pub fn lost_held(&mut self, why: &str) {
        if let Some(mut t) = self.out.take() {
            t.fail(wireskein_view::text::tr("cap.broke", self.s.lang).replace("{why}", why));
            self.s.finish_capture_task(t);
        }
    }

    /// What the capture running apart has taken since the last call put into its growing recording (true: something
    /// came).
    pub fn pump_live(&mut self) -> bool {
        self.s.pump_live()
    }

    /// The capture held run to its end and given back to the session (true: its recording was opened). The
    /// frontend calls it once the state that says "capturing" has gone to the screen.
    pub fn run_capture(&mut self) -> bool {
        let Some(mut t) = self.capture.take() else {
            return false;
        };
        t.run();
        let opened = self.s.finish_capture_task(t);
        self.capture_held();
        opened
    }

    /// A command applied. An undo or redo that changed the keys bound gives them (`"keymap"`): the frontend hands
    /// them to its other tabs, as it does a key bound.
    pub fn apply(&mut self, cmd: Command) -> Value {
        let keys = matches!(cmd, Command::Undo | Command::Redo).then(|| self.s.keymap.clone());
        let r = self.s.apply(cmd);
        // a device's work at once (a listing, the demo opened) done in place; a capture is taken and held for
        // `run_capture`
        self.capture_held();
        let mut v = self.outcome(r);
        if keys.is_some_and(|k| k != self.s.keymap) {
            v["keymap"] = serde_json::to_value(&self.s.keymap).unwrap_or_default();
        }
        v
    }

    /// An outcome as JSON, a file's bytes kept for `take_file`.
    fn outcome(&mut self, r: Result<Outcome, String>) -> Value {
        if let Ok(Outcome::File { bytes, .. }) = &r {
            self.file = Some(bytes.clone());
        }
        outcome_json(r)
    }

    /// The bytes of the last outcome's file (`"file"` in its JSON), once.
    pub fn take_file(&mut self) -> Option<Arc<Vec<u8>>> {
        self.file.take()
    }

    /// The recording open (its `generation`), to see that another was opened since.
    pub fn generation(&self) -> Option<u64> {
        self.s.doc.as_ref().map(|d| d.generation)
    }

    /// What the engine's worker is to hold since the last call: the bytes of the recording open when they are new
    /// to it (opened now, or once a question about the one before was answered; its markers written in); those of
    /// one held in memory (a cut) written for it; none when the recording open can have none (a made-up one).
    pub fn engine_change(&mut self) -> EngineChange {
        let source = self.s.doc.as_ref().map(|d| &d.source);
        let at = match source {
            Some(Source::Bytes { bytes, .. }) => Some(Arc::as_ptr(bytes) as usize),
            Some(Source::Memory(cap)) => Some(Arc::as_ptr(cap) as usize),
            _ => None,
        };
        let g = self.generation().unwrap_or(0);
        let key = at.map(|at| (g, at));
        if key == self.engine_bytes {
            return EngineChange::Same;
        }
        let now = match source {
            Some(Source::Bytes { name, bytes }) => Some((name.clone(), bytes.clone())),
            Some(Source::Memory(_)) => (self.s.doc.as_ref())
                .and_then(|d| d.memory_bytes())
                .map(|b| ("cut.wireskein".to_string(), Arc::new(b))),
            _ => None,
        };
        self.engine_bytes = key.filter(|_| now.is_some());
        match now {
            Some((n, b)) => EngineChange::Bytes(n, b),
            None => EngineChange::None,
        }
    }

    /// Whether the engine's worker can have the recording open (`engine_change`): its jobs go there.
    fn engine_can(&self) -> bool {
        matches!(
            self.s.doc.as_ref().map(|d| &d.source),
            Some(Source::Bytes { .. } | Source::Memory(_))
        )
    }

    /// A command given as JSON (serde's form of `Command`: `"Fit"`, `{"ZoomAt": {"x": 10, "factor": 2}}`).
    pub fn apply_json(&mut self, cmd: &str) -> Value {
        match serde_json::from_str::<Command>(cmd) {
            Ok(c) => self.apply(c),
            Err(e) => json!({"ok": false, "error": format!("not a command: {e}")}),
        }
    }

    /// A recording's bytes opened (a file chosen or dropped); asked about first when the one open has something
    /// unsaved (`Session::confirm`: opened once answered).
    pub fn open_bytes(&mut self, name: &str, bytes: Vec<u8>, part: usize) -> Value {
        self.apply(Command::OpenBytes {
            name: name.into(),
            bytes,
            part,
        })
    }

    /// A recording's bytes fetched from `origin` (its URL: a save goes back there), opened as `open_bytes` opens.
    pub fn open_bytes_from(&mut self, name: &str, bytes: Vec<u8>, part: usize, origin: &str) -> Value {
        self.apply(Command::OpenBytesFrom {
            name: name.into(),
            bytes,
            part,
            origin: origin.into(),
        })
    }

    /// Capture `capture` of the run open from its bytes (fetched from `origin`, when not empty): its part numbered
    /// `part` in the file (None: the first).
    pub fn open_run_capture_bytes(
        &mut self,
        capture: usize,
        bytes: Vec<u8>,
        part: Option<usize>,
        origin: &str,
    ) -> Value {
        self.apply(Command::OpenRunCaptureBytes {
            capture,
            bytes,
            part,
            origin: (!origin.is_empty()).then(|| origin.to_string()),
        })
    }

    /// A recording's bytes opened as the reference beside the one open (`compare`), aligned as both allow.
    pub fn open_reference_bytes(&mut self, name: &str, bytes: Vec<u8>) -> Value {
        self.apply(Command::OpenReferenceBytes {
            name: name.into(),
            bytes,
        })
    }

    /// A recording's bytes shown under the one open, which it was captured with (`Command::OpenBesideBytes`).
    /// `origin`: where its file is, as `open_bytes_from`'s ("": not known).
    pub fn open_beside_bytes(&mut self, name: &str, bytes: Vec<u8>, origin: &str) -> Value {
        self.apply(Command::OpenBesideBytes {
            name: name.into(),
            bytes,
            origin: (!origin.is_empty()).then(|| origin.into()),
        })
    }

    /// The command of a catalogue id (a palette entry, a menu), in the session's context, applied.
    pub fn run_id(&mut self, id: &str) -> Value {
        match self.s.command_for(id) {
            Some(c) => self.apply(c),
            None => json!({"ok": false, "error": format!("{id}: not here")}),
        }
    }

    /// A text typed into a field of the ribbon (`fields::Typed::edit`), sent as the command it makes
    /// (`Session::typed_command`); nothing to send (no number where one is wanted): said, nothing applied.
    pub fn typed(&mut self, edit: &str, text: &str) -> Value {
        match self.s.typed_command(edit, text) {
            Some(c) => self.apply(c),
            None => json!({"ok": false, "error": format!("{edit}: {text}")}),
        }
    }

    /// How what was measured fits its room, as the core decides it for every frontend (JSON):
    /// `{"band": {"groups": [{"open", "folded", "keep"}], "room", "gap", "more"}}` gives how each group of a band
    /// is shown (`ribbon::folds`: `["open", "folded", "over"]`), with `"narrow": true` every group folded
    /// (`ribbon::folds_narrow`); `{"line": {"total", "head", "fixed", "facts", "problems", "buses"}}` what the line
    /// of results shows (`results::fit_line`); `{"chips": {"room", "chips", "more", "on"}}` the buses' chips a
    /// results list shows in its row and how many go under "N more" (`listpick::fit_chips`: `{"shown", "more"}`).
    pub fn fit(&self, asked: &str) -> Value {
        use wireskein_view::ribbon::{GroupRoom, folds, folds_narrow};
        #[derive(serde::Deserialize)]
        struct BandRoom {
            groups: Vec<GroupRoom>,
            #[serde(default)]
            room: f32,
            #[serde(default)]
            gap: f32,
            #[serde(default)]
            more: f32,
            #[serde(default)]
            narrow: bool,
        }
        #[derive(serde::Deserialize)]
        struct ChipsRoom {
            #[serde(default)]
            room: f32,
            #[serde(default)]
            chips: Vec<f32>,
            #[serde(default)]
            more: f32,
            #[serde(default)]
            on: Option<usize>,
        }
        #[derive(serde::Deserialize)]
        struct Asked {
            band: Option<BandRoom>,
            line: Option<wireskein_view::results::LineRoom>,
            chips: Option<ChipsRoom>,
        }
        let a: Asked = match serde_json::from_str(asked) {
            Ok(a) => a,
            Err(e) => return json!({"ok": false, "error": e.to_string()}),
        };
        let band = a.band.map(|b| {
            if b.narrow {
                folds_narrow(b.groups.len())
            } else {
                folds(&b.groups, b.room, b.gap, b.more)
            }
        });
        let chips = a.chips.map(|c| {
            let (shown, more) = wireskein_view::listpick::fit_chips(c.room, &c.chips, c.more, c.on);
            json!({"shown": shown, "more": more})
        });
        json!({
            "ok": true,
            "band": band,
            "line": a.line.map(|l| wireskein_view::results::fit_line(&l)),
            "chips": chips,
        })
    }

    /// A key: the command bound to it applied (`"bound": false` when none is).
    pub fn key(&mut self, ctrl: bool, shift: bool, alt: bool, key: &str) -> Value {
        let mut k = KeyChord::new(key);
        k.ctrl = ctrl;
        k.shift = shift;
        k.alt = alt;
        match self.s.command_for_key(&k) {
            Some(c) => {
                let mut v = self.apply(c);
                v["bound"] = json!(true);
                v
            }
            None => json!({"ok": true, "bound": false, "chord": k.to_string()}),
        }
    }

    /// Up to `n` steps of the jobs queued here; true while some are left.
    pub fn step(&mut self, n: usize) -> bool {
        self.s.step_jobs(n)
    }

    /// The next job to run apart: `{"id", "part", "request", "ref"}` (the part an index of the recording's parts as
    /// opened, the request `Document::job_document`'s; `ref`: null for the main recording's, else the reference's
    /// generation: its analysis runs on its own bytes, `other_bytes`, in an engine of its own).
    pub fn take_remote(&mut self) -> Option<Value> {
        self.s.doc.as_ref()?;
        let (apart, there) = (self.summaries_apart, self.engine_can());
        let main = self.generation();
        // (one of a recording the engine cannot have is done here, a step at a time as the rest)
        let (job, request) = self.s.take_remote_job_if(|j| match j.kind {
            JobKind::Summary => apart,
            _ => there || Some(j.generation) != main,
        })?;
        let rf = self.s.others().find(|(_, r)| r.doc.generation == job.generation);
        let (part, ref_gen) = match rf {
            Some((_, r)) => (r.doc.part, Some(r.doc.generation)),
            None => (self.s.doc.as_ref().map(|d| d.part).unwrap_or(0), None),
        };
        let v = json!({"id": job.id.0, "part": part, "request": request, "ref": ref_gen});
        self.remote.push(Remote { job, request });
        Some(v)
    }

    /// The recordings shown under the one open (the compared one, those captured with it), by their generations.
    pub fn other_generations(&self) -> Vec<u64> {
        self.s.others().map(|(_, r)| r.doc.generation).collect()
    }

    /// The name and bytes of the one of generation `g` (the engine that runs its analysis opens them), when it has
    /// bytes.
    pub fn other_bytes(&self, g: u64) -> Option<(String, Arc<Vec<u8>>)> {
        match &self.s.others().find(|(_, r)| r.doc.generation == g)?.1.doc.source {
            Source::Bytes { name, bytes } => Some((name.clone(), bytes.clone())),
            _ => None,
        }
    }

    /// A job run apart given back: `result` is `{"doc": its document}` or `{"error": message}`.
    pub fn finish_remote(&mut self, id: u64, result: &str) {
        let Some(i) = self.remote.iter().position(|r| r.job.id.0 == id) else {
            return;
        };
        let Remote { job, request } = self.remote.remove(i);
        let parsed: Result<Value, String> = serde_json::from_str::<Value>(result)
            .map_err(|e| e.to_string())
            .and_then(|mut v| match v.get("error").and_then(|e| e.as_str()) {
                Some(e) => Err(e.to_string()),
                // (taken out, not copied: a long recording's is hundreds of megabytes)
                None => Ok(v.get_mut("doc").map(Value::take).unwrap_or_default()),
            });
        // the recording it was for: the reference's analysis read with the reference's lines
        let of = self
            .s
            .reference
            .as_ref()
            .map(|r| &r.doc)
            .filter(|d| d.generation == job.generation)
            .or(self.s.doc.as_ref());
        let (part, names) = match of {
            Some(d) => (
                d.part_number(),
                d.lines.iter().map(|l| l.name.clone()).collect::<Vec<_>>(),
            ),
            None => (0, vec![]),
        };
        // (an export: its text; else the analysis of the document)
        let out = wireskein_view::job::output_for(&request, parsed, part, &names);
        self.s.finish_job_with(job, Some(out));
    }

    /// Whether the summaries a line can be described for (a made-up line: `EdgeSource::describe`) are handed out by
    /// `take_remote` too (`{"summary": ...}`, built by `job::RemoteSummary` elsewhere and given back a block at a
    /// time with `feed_remote`); off: every summary is stepped here (`step`).
    pub fn set_summaries_apart(&mut self, on: bool) {
        self.summaries_apart = on;
    }

    /// A block of a summary handed out (level-0 buckets: their changes and ends, `Block::from_parts`) appended to
    /// the summary the views read; `progress` how far its build is, 0 to 1. The last block finishes the job.
    pub fn feed_remote(&mut self, id: u64, counts: Vec<u32>, ends: Vec<u8>, last: bool, progress: f64) {
        let Some(i) = self.remote.iter().position(|r| r.job.id.0 == id) else {
            return;
        };
        let more = Block::from_parts(counts, ends, last).and_then(|b| self.remote[i].job.feed_block(b, progress));
        match more {
            Ok(true) => {}
            Ok(false) => {
                let r = self.remote.remove(i);
                self.s.finish_job(r.job);
            }
            Err(e) => self.fail_remote(id, &e),
        }
    }

    /// A job handed out that could not be done elsewhere: finished without its output (the error shown as the
    /// job's).
    pub fn fail_remote(&mut self, id: u64, error: &str) {
        let Some(i) = self.remote.iter().position(|r| r.job.id.0 == id) else {
            return;
        };
        let r = self.remote.remove(i);
        self.s.fail_job(r.job, error);
    }

    /// The jobs handed out that were cancelled since (finished here as cancelled): the frontend stops their worker.
    pub fn take_cancelled_remote(&mut self) -> Vec<u64> {
        let mut out = vec![];
        let mut keep = vec![];
        for r in std::mem::take(&mut self.remote) {
            if r.job.ctl.is_cancelled() {
                out.push(r.job.id.0);
                self.s.finish_job_with(r.job, None);
            } else {
                keep.push(r);
            }
        }
        self.remote = keep;
        out
    }

    /// Jobs queued or out.
    pub fn busy(&self) -> bool {
        self.s.busy() || self.capture.is_some() || self.out.is_some()
    }

    /// The frame of wave view `view` over a panel `w` x `h` CSS px (`char_px`: a character's width in the
    /// annotations' font; `dt`: seconds since its last frame, for the inertia): the GPU's instances; the texts and
    /// the panel's areas are in `frame_json`.
    pub fn frame(&mut self, view: u32, w: f32, h: f32, char_px: f32, dt: f32) -> Vec<f32> {
        let id = ViewId(view);
        let has_run = !self.s.run_sections().is_empty();
        let a = Areas::new(w, h, has_run, self.s.has_bands());
        let wi = self.waves.entry(view).or_default();
        wi.areas = Some(a);
        let coast = wi.coast(dt);
        if self
            .s
            .view_by(id)
            .is_some_and(|v| (v.vp.width - a.plot_w()).abs() > 0.5)
        {
            let _ = self.s.apply(Command::ResizeView {
                view: id,
                width: a.plot_w(),
            });
        }
        if let Some(c) = coast {
            if self.s.focus != id {
                let _ = self.s.apply(Command::FocusView(id));
            }
            let _ = self.s.apply(c);
        }
        // the lanes as tall as the view leaves room for, while their height is not set by hand
        self.s.fit_lanes(id, h - a.lanes_top);
        let Some(scene) = self.s.scene(id, char_px) else {
            self.frame_json = json!({"areas": a, "texts": [], "open": false}).to_string();
            self.stats = FrameStats::default();
            return vec![];
        };
        // the lanes' scroll as the core keeps it (`Command::ScrollLanes`), inside them as drawn
        let scroll = self.s.lanes_scroll(id, h - a.lanes_top);
        let wi = self.waves.entry(view).or_default();
        wi.ptr.scroll_y = scroll;
        wi.callouts = scene.callouts.clone();
        let ptr = wi.ptr;
        let p = paint::wave(&self.s, &scene, &a, &ptr);
        self.stats = FrameStats {
            shapes: p.shapes(),
            texts: p.texts.len(),
        };
        // each callout's box as drawn, on the canvas (what the pointer takes: `Wave::callouts`)
        let boxes: Vec<_> = scene
            .callouts
            .iter()
            .map(|c| {
                let (ox, oy) = (a.plot_l, a.lanes_top - ptr.scroll_y);
                json!({"id": c.id, "box": [c.bx[0] + ox, c.bx[1] + oy, c.bx[2] + ox, c.bx[3] + oy]})
            })
            .collect();
        let card_at = (self.s.screen.card && self.s.focus == id)
            .then(|| self.s.chan_targets().into_iter().next())
            .flatten()
            .and_then(|k| {
                let l = scene
                    .lanes
                    .iter()
                    .find(|l| crate::paint::channel_key(&self.s, &l.lane.kind) == Some(&k))?;
                Some([a.plot_l, a.lanes_top - ptr.scroll_y + l.y, l.lane.height])
            });
        // where the readings took their bits, as drawn (`reads`): each clock's marks, on the canvas (the first one's
        // x, the lane's middle), with what the first says under the pointer
        let reads: Vec<_> = scene
            .reads
            .iter()
            .map(|m| {
                let l = &scene.lanes[m.lane];
                json!({
                    "claim": m.claim,
                    "rise": m.rise,
                    "n": m.marks.len(),
                    "x": m.marks.first().map(|k| a.plot_l + k.x),
                    "y": a.lanes_top - ptr.scroll_y + l.y + l.lane.height / 2.0,
                    "said": m.marks.first().map(|k| k.said.clone()),
                })
            })
            .collect();
        // what was read there, as drawn: each data line's bits as a word, the first one's place on the canvas
        let bits: Vec<_> = scene
            .bits
            .iter()
            .map(|m| {
                let l = &scene.lanes[m.lane];
                json!({
                    "claim": m.claim,
                    "line": l.lane.label,
                    "bits": m.bits.iter().map(|b| b.letter).collect::<String>(),
                    "x": m.bits.first().map(|b| a.plot_l + b.x),
                    "y": a.lanes_top - ptr.scroll_y + l.y + l.lane.height / 2.0,
                    "said": m.bits.first().map(|b| b.said.clone()),
                    "cells": m.cells.len(),
                })
            })
            .collect();
        self.frame_json = json!({
            "areas": a,
            "reads": reads,
            "bits": bits,
            "texts": p.texts,
            "callouts": boxes,
            "open": true,
            "scroll": ptr.scroll_y,
            "height": scene.height,
            // what of the lanes is out of sight, and where the view is among them (`Session::lanes_more`)
            "more": self.s.lanes_more(id, h - a.lanes_top),
            "room": h - a.lanes_top,
            // where the card of the channels chosen stands: the top of the first one's lane, where the plot begins
            // (null: no card open, or its lane is not among this view's)
            "card": card_at,
            "moving": self.waves.get(&view).is_some_and(|w| w.vel != 0.0),
        })
        .to_string();
        p.inst
    }

    /// A pointer event of wave view `view` (JSON, `input::PointerEvent`): its commands applied; what it asks of the
    /// frontend (`{"menu": [x, y], "at": {"t", "line"}, "items": [{"id", "label", "keys", "cmd"}]}`; `{"tip": "..."}`: what is under the pointer, said).
    pub fn pointer(&mut self, view: u32, ev: &str) -> Value {
        let ev: PointerEvent = match serde_json::from_str(ev) {
            Ok(e) => e,
            Err(e) => return json!({"ok": false, "error": e.to_string()}),
        };
        let wi = self.waves.entry(view).or_default();
        let (cmds, asked) = wi.event(&self.s, ViewId(view), &ev);
        for c in cmds {
            let _ = self.s.apply(c);
        }
        if let Some((id, b, text)) = asked.edit_callout {
            return json!({"ok": true, "edit_callout": {"id": id.0, "box": b, "text": text}});
        }
        if let Some((key, x, y)) = asked.trigger {
            // the marks the line's trigger can be given, each with what choosing it sends
            let table = self.s.chan_table();
            let now = table.rows.iter().find(|r| r.key == key).map(|r| r.trigger);
            let marks: Vec<Value> = table
                .marks
                .iter()
                .map(|m| {
                    json!({
                        "label": format!("{}  {}", m.glyph(), wireskein_view::text::tr(m.text_key(), self.s.lang)),
                        "on": now == Some(*m),
                        "cmd": Command::EditChannels {
                            keys: vec![key.clone()],
                            edit: wireskein_view::chantable::ChanEdit::Trigger(*m),
                        },
                    })
                })
                .collect();
            return json!({"ok": true, "trigger": {"at": [x, y], "line": key, "marks": marks}});
        }
        match asked.menu {
            Some((x, y)) => {
                // the claim of the band under it, with its title (the menu's acts on it)
                let claim = asked
                    .menu_claim
                    .and_then(|i| Some(json!({"index": i, "title": self.s.analysis()?.claims.get(i)?.title()})));
                // its entries, made for the place it was opened at (`wavemenu`): the frontend sends an entry's `cmd`
                let menu = self.s.wave_menu(asked.menu_at);
                json!({"ok": true, "menu": [x, y], "claim": claim, "at": menu.at, "items": menu.items})
            }
            None => match asked.tip {
                Some(tip) => json!({"ok": true, "tip": tip, "across": asked.across}),
                None if asked.across => json!({"ok": true, "across": true}),
                None if asked.press => json!({"ok": true, "press": true}),
                None => json!({"ok": true}),
            },
        }
    }

    /// Rows [first, first + count) of a terminal: `{"len", "rows": [[row, time, text, side, error, complete,
    /// selected]], "scroll"}` (`scroll`: the row to bring into view, once, or null).
    pub fn terminal(&mut self, id: u32, first: usize, count: usize) -> Value {
        let term = wireskein_view::terminal::TermId(id);
        let len = self.s.terminal_len(term);
        let rows: Vec<Value> = self
            .s
            .terminal_rows(term, first, count)
            .into_iter()
            .map(|r| json!([r.row, r.time, r.text, r.side, r.error, r.complete, r.selected]))
            .collect();
        let scroll = self.s.take_terminal_scroll(term);
        json!({"len": len, "first": first, "rows": rows, "scroll": scroll})
    }

    /// A terminal's rows as text to copy.
    pub fn terminal_text(&mut self, id: u32) -> String {
        self.s.terminal_text(wireskein_view::terminal::TermId(id))
    }

    /// What a job made for the frontend, as a command's outcome (`outcome_json`; a file's bytes kept for
    /// `take_file`), `{"ok": true, "notice": text}` or `{"ok": false, "error": ...}`; None when nothing waits.
    pub fn take_delivery(&mut self) -> Option<Value> {
        // an automation request waiting for the jobs takes what they make
        if self.api_wait.is_some() {
            while let Some(d) = self.s.take_delivery() {
                self.api_deliveries.push(d);
            }
            return None;
        }
        Some(match self.s.take_delivery()? {
            Delivery::Outcome(o) => self.outcome(Ok(o)),
            Delivery::Notice(k) => json!({"ok": true, "notice": wireskein_view::text::tr(k, self.s.lang)}),
            // a rule's notice (`note`: the browser's notification too, when on) and its sound
            Delivery::Note(t) => json!({"ok": true, "notice": t, "note": true}),
            Delivery::Sound => json!({"ok": true, "sound": true}),
            Delivery::Failed(e) => json!({"ok": false, "error": e}),
        })
    }

    /// The bench's view of the focused wave view (the desktop app's `--bench`): zoom `zoom` of the whole about
    /// 0.37 of the width, moved 7 px a frame for `frame` frames; or the sweep's frame `frame` (6 % a frame).
    pub fn bench_view(&mut self, zoom: f64, frame: u32, sweep: bool) {
        if self.s.doc.is_none() {
            return;
        }
        let (lo, hi) = self.s.bounds();
        let w = self.s.view().vp.width.max(100.0);
        let fit = Viewport::fit_in(lo, hi, w);
        let vp = if sweep {
            fit.zoomed(1.06f64.powi(frame as i32), w * 0.37)
        } else {
            let mut vp = fit.zoomed(zoom, w * 0.37);
            vp.t0 += frame as f64 * 7.0 * vp.tpp;
            vp
        };
        let _ = self.s.apply(Command::SetViewport(vp.clamped_in(lo, hi)));
    }

    /// The rules of automated actions on what happened (`Session::automate`; `now`: Unix seconds): how many acted.
    pub fn automate(&mut self, now: f64) -> u32 {
        self.s.automate(now) as u32
    }

    /// What changed since the last call, as events (`wireskein_view::events`; `now`: seconds of the frontend's
    /// clock): `{"events": [...], "pending": bool}` (`pending`: some held back by the throttle; ask again in a while).
    pub fn events(&mut self, now: f64) -> Value {
        let ev = self.watch.poll(&self.s, now);
        json!({"events": ev, "pending": self.watch.pending(&self.s)})
    }

    /// An automation request answered by the core as the desktop app's API answers it (`wireskein_view::remote`:
    /// `/api/state`, `/api/claims`, `/api/rows`, `/api/measure`, `/api/command`, ...): `{"status", "body", "wait",
    /// "ui"}`. With `wait` the answer is held (`api_waiting`) until the jobs are done; one at a time.
    pub fn api(&mut self, method: &str, path: &str, query: &str, body: &[u8]) -> Value {
        if self.api_wait.is_some() {
            return json!({"status": 409, "body": {"ok": false, "error": "a command already waits for its jobs"},
                          "wait": false, "ui": []});
        }
        let r = wireskein_view::remote::handle(
            &mut self.s,
            &Request {
                method,
                path,
                query,
                body,
            },
        );
        let out = json!({"status": r.status, "body": r.body, "wait": r.wait, "ui": r.ui});
        if r.wait {
            self.api_deliveries.clear();
            self.api_wait = Some(r);
        }
        out
    }

    /// The request waiting for the jobs answered once they are done (or `now`: at its time): `{"status", "body"}`
    /// with what they delivered; None while it still waits (or none waits).
    pub fn api_waiting(&mut self, busy: bool, now: bool) -> Option<Value> {
        self.api_wait.as_ref()?;
        while let Some(d) = self.s.take_delivery() {
            self.api_deliveries.push(d);
        }
        if (busy || self.busy()) && !now {
            return None;
        }
        let mut r = self.api_wait.take()?;
        wireskein_view::remote::finish_wait(&self.s, &mut r, std::mem::take(&mut self.api_deliveries));
        if now && self.busy() {
            r.body["timeout"] = json!(true);
        }
        Some(json!({"status": r.status, "body": r.body}))
    }

    /// A wave view drawn apart for a picture (the automation's screenshot, as the desktop app's
    /// `GET /api/screenshot`): a view of its own made from `view` (the focused one when None), unlinked, showing
    /// `range` (ticks; None: what `view` shows) across a panel `w` x `h` CSS px, drawn once and closed again, so the
    /// user's views stay as they are. The instances; its texts and areas in `frame_json`.
    pub fn shot(
        &mut self,
        view: Option<u32>,
        range: Option<(f64, f64)>,
        w: f32,
        h: f32,
        char_px: f32,
    ) -> Result<Vec<f32>, String> {
        if self.s.doc.is_none() {
            return Err("no recording open".into());
        }
        let view = ViewId(view.unwrap_or(self.s.focus.0));
        let vp = self.s.view_by(view).ok_or(format!("no view {}", view.0))?.vp;
        let (t0, t1) = range.unwrap_or((vp.t0, vp.t1()));
        let focus = self.s.focus;
        self.s.apply(Command::FocusView(view))?;
        self.s.apply(Command::AddView)?;
        let tmp = self.s.focus;
        let a = Areas::new(w, h, !self.s.run_sections().is_empty(), self.s.has_bands());
        let _ = self.s.apply(Command::ResizeView {
            view: tmp,
            width: a.plot_w(),
        });
        let _ = self
            .s
            .apply(Command::SetViewport(Viewport::showing(t0, t1, a.plot_w())));
        let _ = self.s.apply(Command::FocusView(focus));
        let inst = self.frame(tmp.0, w, h, char_px, 0.0);
        self.waves.remove(&tmp.0);
        let _ = self.s.apply(Command::CloseView(tmp));
        let _ = self.s.apply(Command::FocusView(focus));
        Ok(inst)
    }

    /// A time range of an automation query (`t0` / `t1` ticks, or `from` / `to` times typed on the time base), as
    /// the desktop's API reads one.
    pub fn query_range(&self, query: &str) -> Result<Option<(f64, f64)>, String> {
        Ok(wireskein_view::remote::query_range(&self.s, query)?.map(|(a, b)| (a as f64, b as f64)))
    }

    /// The state the panels show (JSON).
    pub fn state(&self) -> Value {
        let mut v = crate::state::state(&self.s);
        v["tools"] = crate::tools::state(&self.s);
        v
    }

    /// The delay table's rows `first..first + count`, as text (`Session::delay_rows`).
    pub fn delay_rows(&self, first: usize, count: usize) -> Value {
        serde_json::json!(self.s.delay_rows(first, count))
    }

    /// Every period's rows `first..first + count`, as text (`tools::period_rows`).
    pub fn period_rows(&self, first: usize, count: usize) -> Value {
        crate::tools::period_rows(&self.s, first, count)
    }

    /// Rows `first..first + count` of list `list`: `{"len", "columns", "rows": [[row, status, hit, selected,
    /// cells...]], "scroll"}` (`scroll`: a row to bring into view, once).
    pub fn list(&mut self, list: u32, first: usize, count: usize) -> Value {
        let id = ListId(list);
        let len = self.s.list_len(id);
        let rows: Vec<Value> = self
            .s
            .list_rows(id, first, count)
            .into_iter()
            .map(|r| {
                let mut v = vec![json!(r.row), json!(r.status as u8), json!(r.hit), json!(r.selected)];
                v.extend(r.cells.iter().cloned().map(Value::String));
                Value::Array(v)
            })
            .collect();
        json!({
            "len": len,
            "columns": self.s.list_columns(id),
            "first": first,
            "rows": rows,
            "scroll": self.s.take_scroll(id),
        })
    }

    /// The palette's entries for a query, best first.
    pub fn palette(&self, q: &str) -> Value {
        self.s
            .palette(q)
            .into_iter()
            .map(|e| json!({"id": e.id, "label": e.label, "keys": e.keys}))
            .collect()
    }

    /// Every command with its label and keys.
    pub fn keys(&self) -> Value {
        self.s
            .keys()
            .into_iter()
            .map(|(id, label, keys)| json!({"id": id.0, "label": label, "keys": keys}))
            .collect()
    }

    /// The UI's strings in the session's language: {key: text}, the commands' labels under their ids.
    pub fn texts(&self) -> Value {
        let mut m = serde_json::Map::new();
        for (k, _, _) in wireskein_view::text::all() {
            m.insert((*k).into(), json!(wireskein_view::text::tr(k, self.s.lang)));
        }
        for c in wireskein_view::command::CATALOGUE {
            m.insert(c.id.into(), json!(c.label(self.s.lang)));
        }
        Value::Object(m)
    }

    /// The protocols a bus can be decoded as by hand: name, role sets, settings (with the session's language).
    /// The starting points of a definition written here (`drafts::TEMPLATES`): each one's text key, place and text.
    pub fn draft_templates(&self) -> Value {
        wireskein_view::drafts::TEMPLATES
            .iter()
            .map(|(key, path, text)| json!({"key": key, "path": path, "text": text}))
            .collect()
    }

    /// A definition's text as the editor shows it (`draft_text`): its pieces and what may be written at the cursor,
    /// offsets as UTF-16 code units (the browser's): `{"tokens": [[start, end, kind]], "from", "items": [{"label",
    /// "insert", "detail"}]}`.
    pub fn draft_text(&self, path: &str, text: &str, cursor: usize) -> Value {
        use wireskein_view::draft_text as dt;
        let c = dt::completions(path, text, dt::byte_of_utf16(text, cursor));
        json!({
            "tokens": dt::tokens_utf16(text).iter().map(|t| json!([t.start, t.end, t.kind])).collect::<Vec<_>>(),
            "from": dt::utf16_of(text, c.from),
            "items": c.items,
        })
    }

    pub fn protocols(&self) -> Value {
        use wireskein_view::protocols::SettingKind;
        wireskein_view::protocols::protocols()
            .iter()
            .map(|p| {
                json!({
                    "name": p.name,
                    "title": wireskein_view::lane_info::protocol_name(&p.name),
                    "role_sets": p.role_sets.iter().map(|rs| rs.iter().map(|r| json!({
                        "name": r.name, "many": r.many, "optional": r.optional,
                    })).collect::<Vec<_>>()).collect::<Vec<_>>(),
                    "settings": p.settings.iter().map(|st| {
                        let kind = match &st.kind {
                            SettingKind::Int { min, max } => json!({"int": [min, max]}),
                            SettingKind::Float { min, max } => json!({"float": [min, max]}),
                            SettingKind::Choice(c) => json!({"choice": c}),
                        };
                        json!({"key": st.key, "label": st.label(self.s.lang), "kind": kind})
                    }).collect::<Vec<_>>(),
                })
            })
            .collect()
    }

    /// The selected range as a WireSkein file: its name and bytes.
    pub fn range_bytes(&self, id: Option<String>) -> Result<(String, Vec<u8>), String> {
        self.s.range_bytes(id)
    }

    /// The capture started here while a recording was open (`UiAction::CaptureInTab`), once, as the command the
    /// new tab's core is sent (`{"Capture": {"StartFrom": ...}}`, JSON). None: none was started.
    pub fn take_capture_handoff(&mut self) -> Option<String> {
        let h = self.s.take_capture_handoff()?;
        let c = Command::Capture(wireskein_view::capture::CaptureCmd::StartFrom(Box::new(h)));
        serde_json::to_string(&c).ok()
    }

    /// The range asked to be opened in a tab of its own (`UiAction::OpenRangeTab`), once, as a WireSkein file: its
    /// name and bytes (each tab of the page is a core of its own, so the range crosses as a file). None: none asked.
    pub fn take_tab_bytes(&mut self, id: Option<String>) -> Option<Result<(String, Vec<u8>), String>> {
        self.s.take_tab_bytes(id)
    }

    /// How many files "a file per marker" makes (`Session::marker_files`).
    pub fn marker_files(&self) -> usize {
        self.s.marker_files().len()
    }

    /// The `i`-th of them as a WireSkein file: its name and bytes (`id`: the new capture's id).
    pub fn marker_file_bytes(&self, i: usize, id: Option<String>) -> Result<(String, Vec<u8>), String> {
        let files = self.s.marker_files();
        let (name, (a, b)) = files.get(i).ok_or("no such marker")?;
        let d = self.s.doc.as_ref().ok_or("no recording")?;
        wireskein_view::export::range_bytes(d, *a, *b, id).map(|bytes| (name.clone(), bytes))
    }

    /// The bytes the recording's summaries and analog bands take.
    pub fn summary_bytes(&self) -> usize {
        self.s
            .doc
            .as_ref()
            .map(|d| {
                d.lines.iter().map(|l| l.lod().mem_bytes()).sum::<usize>()
                    + d.analog.iter().map(|a| a.mem_bytes()).sum::<usize>()
            })
            .unwrap_or(0)
    }
}

/// What the worker that runs analyze and decode holds: the recording's bytes, opened as the session opened them.
#[derive(Default)]
pub struct Engine {
    bytes: Option<(String, Arc<Vec<u8>>)>,
    doc: Option<(usize, Document)>,
}

impl Engine {
    pub fn new() -> Self {
        Engine::default()
    }
    /// The recording the jobs to come are about.
    pub fn set_bytes(&mut self, name: &str, bytes: Vec<u8>) {
        self.bytes = Some((name.into(), Arc::new(bytes)));
        self.doc = None;
    }
    /// A job's request run on part `part`: `{"doc": document}` or `{"error": message}` (JSON).
    pub fn run(&mut self, part: usize, request: &str) -> String {
        let r = (|| -> Result<Value, String> {
            let req: Value = serde_json::from_str(request).map_err(|e| e.to_string())?;
            if self.doc.as_ref().map(|d| d.0) != Some(part) {
                let (name, bytes) = self.bytes.as_ref().ok_or("no recording")?;
                self.doc = Some((part, Document::from_bytes(name, bytes.clone(), part)?));
            }
            let d = &self.doc.as_ref().ok_or("no recording")?.1;
            d.job_document(&req)
        })();
        match r {
            Ok(doc) => format!("{{\"doc\":{doc}}}"),
            Err(e) => json!({"error": e}).to_string(),
        }
    }
}
