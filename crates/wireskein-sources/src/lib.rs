//! WireSkein's built-in kinds of capture device (bench/notes/2026-11-24-rust-plan.ja.md §45): each kind is a driver of
//! wireskein-capture's interface, chosen by a source's `<kind>:` (`oep:oep://30eda0123456`, `demo:counter`, `sigrok:fx2lafw`). The
//! kinds are WireSkein's own: a new one is a driver added here (docs/devices.md).
//!
//! ```no_run
//! use wireskein_capture::{Ctl, Open, Request};
//! let req = Request::new(vec![("A".into(), "D0".into())], 1_000_000, 10_000);
//! let got = wireskein_sources::builtin().capture("demo:counter", &req, &Open::new("me"), &Ctl::new())?;
//! # Ok::<(), wireskein_capture::Error>(())
//! ```

pub mod digilent;
mod grpc;
pub mod ikalogic;
mod library;
pub mod meter;
mod packet;
pub mod picoscope;
pub mod ppk2;
pub mod readings;
pub mod saleae;
pub mod scope;
pub mod sigrok;
mod ws;

pub use wireskein_capture::{Acquired, Ctl, Error, Open, Registry, Request, Result};

/// Every built-in kind: `demo` (no hardware), `oep` (an OEP probe), `sigrok` (a device sigrok supports, through
/// the sigrok-cli programs known now: [`sigrok::tools`]), `saleae` (a Saleae device, through Logic 2's automation), `scope` (an
/// oscilloscope on the network), `picoscope` (a PicoScope, through the maker's library), `digilent`
/// (an Analog Discovery and its kin, through the maker's library), `ikalogic` (an Ikalogic analyzer, through
/// ScanaStudio's server), `ppk2` (a Nordic Power Profiler Kit II), `meter` (a multimeter,
/// supply or load on a serial port, by its definition), `readings`
/// (what another program sends).
pub fn builtin() -> Registry {
    Registry::new()
        .with(Box::new(wireskein_capture::demo::Demo))
        .with(Box::new(wireskein_oep::driver::Oep))
        .with(Box::new(sigrok::Sigrok::from_config()))
        .with(Box::new(saleae::Saleae::default()))
        .with(Box::new(scope::Scope))
        .with(Box::new(picoscope::Pico::default()))
        .with(Box::new(digilent::Digilent::default()))
        .with(Box::new(ikalogic::Ikalogic::default()))
        .with(Box::new(ppk2::Ppk2))
        .with(Box::new(meter::Meters))
        .with(Box::new(readings::Readings))
}

/// One capture from `source` (`<kind>:<address>`), held as `owner`.
pub fn capture(source: &str, req: &Request, owner: &str, ctl: &Ctl) -> Result<Acquired> {
    builtin().capture(source, req, &Open::new(owner), ctl)
}
