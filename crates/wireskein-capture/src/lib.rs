//! What every capture device of WireSkein shares (bench/notes/2026-11-24-rust-plan.ja.md §45), in plain Rust:
//!
//! - `driver`: a kind of device's interface - find (`Driver::list`), open and hold (`Driver::open`, `Hold`: an OEP
//!   lease, a lock), ask what it can do (`Device::caps`: lines, rates by how many lines, streaming or into its own
//!   memory and their limits, triggers, thresholds, firmware to send), capture (`Device::capture`: one-shot, repeat,
//!   stream), stop (`Ctl`), close; the firmware a device needs found where its user keeps it (`find_firmware`)
//! - `request`: what to capture, the same for every device (Python's wireskein.sources.Request)
//! - `flow`, `stream`: the received bytes within one budget, the IN side never waiting for the host (§42)
//! - `live`: what a capture has taken so far, handed to a watcher as it runs (`Ctl::watching`), never holding it
//!   back
//! - `soft`: a trigger the host decides for any device that streams (a pattern over lines in stages, a pulse's
//!   width, a decoded value), the samples around each kept from a ring of bounded bytes, its evaluator never holding
//!   the stream back (`Request::soft_trigger`)
//! - `tally`: a stream's losses counted, nothing kept (`Keep::Losses`)
//! - `spool`: the bytes put together in order of their positions, a skipped position a loss (on_loss stop /
//!   continue), each line's bits to disk
//! - `packed`: samples of 1, 2, 4 bytes (or any width) into each line's bits and its changes
//! - `parts`, `save`: the capture put together, and written out (wireskein-io)
//! - `room`: a stream ended before the disk or the memory runs out
//! - `source`: `<kind>:<address>` and the registry of kinds
//! - `when`: when a capture began, on this computer's clock
//! - `together`: several devices at the same time, each into its own recording
//! - `clock`: the clock, the wait and whether there are threads (the web: the page's, in place of threads)
//! - `talk`: what was said to a device and its answers, kept as it is said (bounded); `report`: a file of it, for a
//!   device that could not be used
//! - `demo`: the demo device (`demo:`), a counter as packed samples, streaming or kept in memory

pub mod clock;
pub mod demo;
pub mod demo_buses;
pub mod demo_now;
pub mod demo_volts;
pub mod driver;
pub mod error;
pub mod flow;
pub mod live;
pub mod packed;
pub mod parts;
pub mod ratio;
pub mod report;
pub mod request;
pub mod room;
pub mod said;
pub mod save;
pub mod soft;
pub mod source;
pub mod spool;
pub mod stream;
pub mod talk;
pub mod tally;
pub mod together;
pub mod when;

pub use driver::{Caps, Ctl, Device, Driver, Found, Hold, Open, OptionCap, OptionKind, Progress};
pub use error::{Error, Result};
pub use live::{Live, LiveQueue};
pub use parts::{Acquired, AnalogChan, Chan, Data, Loss, Part};
pub use request::{Keep, Mode, Request};
pub use save::{channels_said, fmt_g, fmt_rate, to_capture, to_capture_spending, to_doc, write_spending};
pub use source::Registry;
