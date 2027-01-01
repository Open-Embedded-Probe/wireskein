//! A source by its kind: `<kind>:<address>` (`oep:oep://30eda0123456`, `demo:counter?lines=8`), the kind choosing the
//! driver, the address what that driver opens.

use crate::driver::{self, Ctl, Device, Driver, Found, Open};
use crate::error::{Error, Result};
use crate::parts::Acquired;
use crate::request::Request;
use crate::talk;

/// `<kind>:<address>` -> (kind, address).
pub fn split(source: &str) -> Result<(&str, &str)> {
    match source.split_once(':') {
        Some((k, a)) if !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') => {
            Ok((k, a))
        }
        _ => Err(Error::Value(format!(
            "{source}: a source is KIND:ADDRESS (oep:oep://UNIT_ID, demo:counter; capture --list names those found)"
        ))),
    }
}

/// The devices found, and each kind that could not look with why.
pub type Listed = (Vec<Found>, Vec<(String, Error)>);

/// The kinds of device a program knows, each by its driver.
#[derive(Default)]
pub struct Registry {
    drivers: Vec<Box<dyn Driver>>,
}

impl Registry {
    pub fn new() -> Registry {
        Registry::default()
    }
    pub fn with(mut self, d: Box<dyn Driver>) -> Registry {
        self.drivers.push(d);
        self
    }
    pub fn kinds(&self) -> Vec<&'static str> {
        let mut k: Vec<&'static str> = self.drivers.iter().map(|d| d.kind()).collect();
        k.sort();
        k
    }
    pub fn drivers(&self) -> &[Box<dyn Driver>] {
        &self.drivers
    }
    /// The driver of `kind`; Error::Value naming the kinds known when there is none.
    pub fn driver(&self, kind: &str) -> Result<&dyn Driver> {
        self.drivers
            .iter()
            .find(|d| d.kind() == kind)
            .map(|d| d.as_ref())
            .ok_or_else(|| Error::Value(format!("unknown source '{kind}' (known: {})", self.kinds().join(", "))))
    }
    /// The devices that can be seen, of every kind (or of `kind`); a kind that could not look says why in
    /// the second list, and `kind` why it may be that there is none.
    pub fn list(&self, kind: Option<&str>) -> Result<Listed> {
        let (mut found, mut failed) = (vec![], vec![]);
        let ds: Vec<&dyn Driver> = match kind {
            Some(k) => vec![self.driver(k)?],
            None => self.drivers.iter().map(|d| d.as_ref()).collect(),
        };
        for d in ds {
            talk::note(d.kind(), "looking for devices");
            let got = d.list();
            match &got {
                Ok(f) => {
                    f.iter().for_each(|f| talk::secrets_of(&f.facts));
                    let all: Vec<_> = f.iter().map(|f| f.to_json().to_string()).collect();
                    talk::note(d.kind(), &format!("{} found: {}", f.len(), all.join(" ")));
                }
                Err(e) => talk::failed(d.kind(), e),
            }
            match got {
                Ok(f) if f.is_empty() && kind.is_some() => {
                    let why = d.none().map(|w| (d.kind().to_string(), Error::NotFound(w)));
                    if let Some((k, e)) = &why {
                        talk::note(k, &e.to_string());
                    }
                    failed.extend(why);
                }
                Ok(f) => found.extend(f),
                Err(e) => failed.push((d.kind().to_string(), e)),
            }
        }
        Ok((found, failed))
    }
    pub fn open(&self, source: &str, how: &Open) -> Result<Box<dyn Device>> {
        let (k, a) = split(source)?;
        let d = self.driver(k)?;
        talk::note(k, &format!("open {source}"));
        let got = d.open(a, how);
        match &got {
            Ok(dev) => {
                let facts = dev.facts();
                talk::secrets_of(&facts);
                talk::note(k, &format!("opened: {}", serde_json::Value::Object(facts)));
            }
            Err(e) => talk::failed(source, e),
        }
        got
    }
    /// One capture from `source`: opened, captured, closed.
    pub fn capture(&self, source: &str, req: &Request, how: &Open, ctl: &Ctl) -> Result<Acquired> {
        req.check()?;
        self.capture_open(source, self.open(source, how)?, req, ctl)
    }
    /// One capture from a device of `source` already open, which is closed whatever it ended in.
    pub fn capture_open(&self, source: &str, dev: Box<dyn Device>, req: &Request, ctl: &Ctl) -> Result<Acquired> {
        let k = source.split(':').next().unwrap_or_default();
        talk::note(k, &format!("capture {req:?}"));
        let got = driver::capture_open(dev, req, ctl);
        match &got {
            Ok(g) => {
                let parts = g.parts.as_ref().map_or(1, Vec::len);
                let (hz, samples, lost) = (g.tick_hz, g.samples, &g.lost);
                let said = format!("captured: {parts} parts, ticks of {hz:?} Hz, samples {samples:?}, lost {lost:?}");
                talk::note(k, &said);
                talk::note(k, &format!("it says: {}", serde_json::json!(g.meta)));
            }
            // (one the user stopped is no failure)
            Err(e) if ctl.stopped() => talk::note(k, &format!("stopped: {e}")),
            Err(e) => talk::failed(source, e),
        }
        got
    }
}
