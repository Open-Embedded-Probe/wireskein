//! WireSkein's GUI core (bench/notes/2026-11-25-gui-study.ja.md §18): everything a screen of WireSkein needs that
//! does not depend on how it is drawn. Plain Rust, no GUI toolkit, builds for wasm32 too. Every frontend (egui
//! native first, a web one later, iced as a prototype) draws what this crate produces and turns its input into
//! [`Command`]s; nothing else changes the state, so a session can be tested without a screen and replayed.
//!
//! The contract a frontend follows (README.md):
//! 1. hold a [`Session`]; send every change as a [`Command`] to [`Session::apply`];
//! 2. each frame, ask for what to draw: [`Session::scene`] (a wave view's lanes as shapes), [`Session::overview`]
//!    (the minimap), [`Session::list_rows`] (a results list), [`Session::cursor_measure`] and the like;
//! 3. run the background work: [`Session::step_jobs`] in the frame (wasm, or anywhere without threads), or
//!    [`Session::take_job`] → [`job::Job::run`] on a thread of its own → [`Session::finish_job`];
//!    [`Session::jobs`] gives each job's progress to show, and [`Command::CancelJob`] stops one.
//!
//! The parts:
//! - drawing: [`digital`] (a line's changes and summary layers), [`analog`] (min / max / mean bands), [`ann`]
//!   (annotation items indexed by time and laid out), [`shapes`] (a line's runs, edges and busy blocks), [`tiles`]
//!   (256 px tiles at a power-of-two zoom), [`scene`] (a wave view's lanes put together), [`time`] (the time base,
//!   the ruler, times as text);
//! - the recording: [`document`] (a capture opened, its parts, gaps and losses, markers and notes), [`analysis`]
//!   (claims and their layers as tracks and rows, with their confidence), [`job`] (summaries, analyze, decode);
//! - the state: [`session`] (all of it, changed by [`command`]s), [`layout`] (the channels' names, colours, order,
//!   groups, buses and radix), [`markers`], [`callouts`] (boxes of text over the waves), [`measure`] (cursors, edges and glitches), [`search`], [`list`] (a
//!   results list's model), [`overview`] (the minimap's model);
//! - capturing: [`capture`] (the capture panel's model: devices, the form from a device's caps, the capture as a
//!   task the frontend runs on a thread, presets);
//! - around it: [`command`] (ids, labels in English and Japanese, keys, the palette), [`text`] (the UI's strings),
//!   [`export`] (tables as CSV / JSON, a range as a recording), [`ext`] (extension points left open);
//! - comparing: [`compare`] (a second recording beside the main one, aligned in time);
//! - [`synth`]: made-up captures, for tests, benches and a demo.
//!
//! Feature `native` (on by default): paths on a disk (a recording opened by its path, markers and notes kept in the
//! file, a range written as a file). Without it, recordings come as bytes (the web) and the rest is the same.

// the capture settings' one `json!` (`start::setup_view`) is deeper than serde_json's macro goes by default
#![recursion_limit = "256"]

#[cfg(feature = "native")]
pub mod ahead;
pub mod analog;
pub mod analysis;
pub mod analysis_export;
pub mod ann;
pub mod automation;
#[cfg(feature = "native")]
pub mod automation_run;
pub mod bands;
pub mod beside;
pub mod brief;
pub mod bustable;
pub mod busval;
pub mod callouts;
pub mod capture;
pub mod chancard;
pub mod chantable;
pub mod command;
pub mod compare;
pub mod custom;
#[cfg(not(target_arch = "wasm32"))]
pub mod custom_process;
pub mod delay;
pub mod derived;
pub mod detail;
pub mod digital;
pub mod document;
pub mod draft_text;
pub mod drafts;
#[cfg(not(target_arch = "wasm32"))]
pub mod drafts_process;
pub mod events;
pub mod export;
pub mod ext;
pub mod fields;
pub mod findings;
mod follow;
pub mod frame_text;
pub mod hints;
pub mod job;
pub mod lane_info;
pub mod layout;
pub mod limits;
pub mod links;
pub mod list;
pub mod listpick;
pub mod live;
pub mod markers;
pub mod mask;
pub mod math;
pub mod measure;
#[cfg(feature = "native")]
pub mod measure_report;
pub mod names;
pub mod overview;
pub mod paint;
pub mod pattern;
pub mod persist;
pub mod picture;
pub mod plan;
pub mod pointed;
pub mod protocols;
pub mod quick;
pub mod range;
pub mod rate;
pub mod reads;
pub mod remote;
pub mod results;
pub mod ribbon;
pub mod rows;
pub mod run;
pub mod scene;
pub mod search;
pub mod session;
pub mod shapes;
pub mod spectrum;
pub mod start;
pub mod stats;
pub mod summary;
pub mod synth;
pub mod tables;
pub mod terminal;
pub mod text;
pub mod text_checks;
pub mod text_errors;
pub mod text_findings;
pub mod text_more;
pub mod text_options;
pub mod text_range;
pub mod text_ribbon;
pub mod text_setup;
pub mod text_shell;
pub mod text_soft;
pub mod text_summary;
pub mod text_tips;
pub mod text_tools;
pub mod text_windows;
pub mod tiles;
pub mod time;
pub mod undo;
pub mod wavemenu;
pub mod xy;

pub use command::{Command, CommandId, KeyChord, Keymap};
pub use document::Document;
pub use session::{Outcome, Session};
pub use text::Lang;

/// A time in ticks of the recording's part.
pub type Tick = i64;

/// What is in view: the tick at the left edge, ticks a pixel, the width in pixels.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Viewport {
    pub t0: f64,
    pub tpp: f64,
    pub width: f32,
}

/// The closest zoom: this many pixels a tick at most.
pub const MAX_PX_PER_TICK: f64 = 64.0;

impl Viewport {
    pub fn new(t0: f64, tpp: f64, width: f32) -> Self {
        Viewport { t0, tpp, width }
    }
    /// The view that shows ticks [0, n) across `width` pixels.
    pub fn fit(n: Tick, width: f32) -> Self {
        Viewport {
            t0: 0.0,
            tpp: (n.max(1) as f64) / width.max(1.0) as f64,
            width,
        }
    }
    /// The tick at the right edge.
    /// The view in a panel of another width: the same ticks a pixel (a wider panel shows more), but one that shows
    /// all of the recording's n ticks goes on showing all.
    pub fn resized(&self, width: f32, n: Tick) -> Self {
        let width = width.max(1.0);
        let all = Self::fit(n, self.width);
        // (within a rounding: `clamped` works its left edge out)
        if (self.t0 - all.t0).abs() <= all.tpp * 1e-3 && (self.tpp - all.tpp).abs() <= all.tpp * 1e-6 {
            return Self::fit(n, width);
        }
        Viewport { width, ..*self }.clamped(n)
    }
    pub fn t1(&self) -> f64 {
        self.t0 + self.span()
    }
    /// The ticks across the view.
    pub fn span(&self) -> f64 {
        self.tpp * self.width as f64
    }
    pub fn x_of(&self, t: f64) -> f32 {
        ((t - self.t0) / self.tpp) as f32
    }
    pub fn t_of(&self, x: f32) -> f64 {
        self.t0 + x as f64 * self.tpp
    }
    /// Zoomed by `factor` (>1: in) about the pixel `x`.
    pub fn zoomed(&self, factor: f64, x: f32) -> Self {
        let t = self.t_of(x);
        let tpp = (self.tpp / factor).max(1.0 / MAX_PX_PER_TICK);
        Viewport {
            t0: t - x as f64 * tpp,
            tpp,
            width: self.width,
        }
    }
    /// The view kept inside [0, n): no wider than the whole (then centred), its left edge inside, no closer than
    /// `MAX_PX_PER_TICK`.
    pub fn clamped(&self, n: Tick) -> Self {
        let n = n.max(1) as f64;
        let w = self.width.max(1.0) as f64;
        let mut v = *self;
        v.tpp = v.tpp.clamp(1.0 / MAX_PX_PER_TICK, (n / w).max(1.0 / MAX_PX_PER_TICK));
        let span = v.tpp * w;
        if span >= n {
            v.t0 = (n - span) / 2.0;
        } else {
            v.t0 = v.t0.clamp(0.0, n - span);
        }
        v
    }
    /// The view showing ticks [a, b) (at least a few ticks).
    pub fn showing(a: f64, b: f64, width: f32) -> Self {
        let (a, b) = if a <= b { (a, b) } else { (b, a) };
        let span = (b - a).max(4.0);
        Viewport {
            t0: a,
            tpp: span / width.max(1.0) as f64,
            width,
        }
    }
}

/// The bytes a value takes in memory (for the bench and a status bar).
pub trait MemSize {
    fn mem_bytes(&self) -> usize;
}
