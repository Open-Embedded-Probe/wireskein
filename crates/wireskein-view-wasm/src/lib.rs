//! WireSkein's GUI core for the web (bench/notes/2026-11-25-gui-study.ja.md §18.7): crates/wireskein-view wrapped
//! with wasm-bindgen for web/ (Solid + WebGPU). The session lives in a Web Worker (`web/src/core.worker.ts`), so the
//! first picture never waits on a job; the screen's thread sends it commands and pointer events and draws the frames
//! it gives back. Analyze and decode run in a second worker ([`core::Engine`]) and come back as documents.
//!
//! - [`core`]: the JSON layer over a `Session` (plain Rust, tested natively: tests/core.rs)
//! - [`paint`]: a wave panel's frame as GPU instances and texts
//! - [`input`]: a wave panel's pointer as commands
//! - [`state`]: the state the panels show
//! - [`verify`]: a test run verified in the page (in a worker of its own)
//! - `usb` (wasm32 only): an OEP probe by the page's WebUSB, its tasks run apart (`WebTask`)
//! - `web` (wasm32 only): the wasm-bindgen classes `WebCore` and `WebEngine`

// the state's one `json!` (`state::state`) is deeper than serde_json's macro goes by default
#![recursion_limit = "256"]

pub mod core;
pub mod input;
pub use wireskein_view::paint;
pub mod state;
pub mod tools;
#[cfg(target_arch = "wasm32")]
pub mod usb;
pub mod verify;
#[cfg(target_arch = "wasm32")]
pub mod web;
