//! A stream tallied, not kept (`Keep::Losses`, bench/notes/2026-11-24-rust-plan.ja.md §91): what came and what was
//! lost - each loss's place, length and cause, the bytes received - with nothing written to disk and nothing held
//! but the counts, for a check of a probe and its link over a long stream whose data is not wanted. It takes the
//! stream's pushes as a spool does (`Feed`), a skipped position a loss as the spool finds it, so its losses are the
//! ones a recording of the same stream would hold (`after_part` the stretch they follow), each with where it began
//! (`Loss::at_tick`). `Taker` is what a stream's reader hands its pushes to: a spool, or a tally.
//!
//! What `wireskein capture --keep losses` writes (`document`): JSON, `{"wireskein_tally": 1, "complete", "tick_hz",
//! "channels", "received", "lost", "lost_total", "meta"}` (docs/interface.md).

use crate::error::{Error, Result};
use crate::parts::{Acquired, Loss, Part};
use crate::spool::{Feed, SegmentInfo, SpoolWorker};
use serde_json::{Map, Value, json};
use std::path::Path;

/// The version of the tally's document.
pub const TALLY_VERSION: u64 = 1;

/// Why a stream has a gap that is not the host's: an OEP probe's, and any device's that says no other.
pub(crate) const PROBE_DROPPED: &str = "the probe dropped a segment (no room to send)";

/// The same of a device that sends as it takes and keeps nothing for a computer that is late (`device`: as a message
/// names it).
pub(crate) fn lost_on_the_way(device: &str) -> String {
    format!("samples from {device} were lost on the way (the computer or its USB was behind)")
}

/// Why the first `p0` bytes of a stream never came.
pub(crate) fn first_gone(gap: &str, p0: u64) -> String {
    if gap == PROBE_DROPPED {
        format!("the probe dropped the first {p0} bytes (no room to send)")
    } else {
        format!("{gap}: its first {p0} bytes")
    }
}

/// A stream's pushes counted by position: the bytes, the runs, the stretches with no gap inside, the losses.
#[derive(Debug, Clone)]
pub struct Tally {
    names: Vec<String>,
    /// bits a sample (a packed stream's width): a count of bytes in ticks
    bits: Option<u64>,
    stop_on_loss: bool,
    /// the position just past the last byte that came
    at: Option<u64>,
    pub bytes: u64,
    pub runs: u64,
    /// stretches with no gap inside so far (a recording's parts)
    stretches: i64,
    lost: Vec<Loss>,
    stopped: bool,
    /// why a position is skipped
    gap: String,
}

impl Tally {
    /// A tally of a stream of `names`' lines, `bits` a sample (None: samples of no fixed width, its losses' lengths
    /// in bytes only).
    pub fn new(names: Vec<String>, bits: Option<usize>, stop_on_loss: bool) -> Tally {
        Tally {
            names,
            bits: bits.filter(|&b| b > 0).map(|b| b as u64),
            stop_on_loss,
            at: None,
            bytes: 0,
            runs: 0,
            stretches: 0,
            lost: vec![],
            stopped: false,
            gap: PROBE_DROPPED.into(),
        }
    }

    /// Its gaps are `device`'s, which is no probe (`Spool::of_device`).
    pub fn of_device(mut self, device: &str) -> Tally {
        self.gap = lost_on_the_way(device);
        self
    }

    /// `n` bytes in ticks (None: no fixed width).
    pub fn ticks(&self, n: u64) -> Option<i64> {
        self.bits.map(|b| (n * 8 / b) as i64)
    }

    /// The position just past the last byte that came.
    pub fn end(&self) -> Option<u64> {
        self.at
    }

    /// The stretch a loss now follows (-1: before the first).
    pub fn last_stretch(&self) -> i64 {
        self.stretches - 1
    }

    fn lose(&mut self, from: u64, to: Option<u64>, reason: String) {
        let mut l = Loss::new(self.stretches - 1, reason, self.stop_on_loss);
        l.at_tick = self.ticks(from);
        l.ticks = to.and_then(|t| self.ticks(t.saturating_sub(from)));
        self.lost.push(l);
        if self.stop_on_loss {
            self.stopped = true;
        }
    }

    /// Bytes from stream position `p0`.
    pub fn take(&mut self, p0: u64, n: u64) {
        if self.stopped || n == 0 {
            return;
        }
        match self.at {
            None if p0 > 0 => {
                self.lose(0, Some(p0), first_gone(&self.gap, p0));
                if self.stopped {
                    return;
                }
            }
            Some(a) if p0 > a => {
                // as a spool says it (`Spool::run`): the same losses as a recording of the stream
                self.lose(a, Some(p0), self.gap.clone());
                if self.stopped {
                    return;
                }
            }
            Some(a) if p0 < a => {
                // a position that went back: nothing to measure the gap by
                self.lose(a, None, format!("the stream's position went back from {a} to {p0}"));
                if self.stopped {
                    return;
                }
            }
            _ => {}
        }
        if self.at != Some(p0) {
            self.stretches += 1;
        }
        self.at = Some(p0 + n);
        self.bytes += n;
        self.runs += 1;
    }

    /// A loss the reader found at the end (its tail did not come, the stream failed): after the last stretch, from
    /// where the stream got to; `bytes` long when known.
    pub fn lose_at_end(&mut self, bytes: Option<u64>, reason: impl Into<String>, stopped: bool) {
        let from = self.at.unwrap_or(0);
        let mut l = Loss::new(self.stretches - 1, reason, stopped);
        l.at_tick = self.ticks(from);
        l.ticks = bytes.and_then(|b| self.ticks(b));
        self.lost.push(l);
    }

    /// The losses so far.
    pub fn losses(&self) -> &[Loss] {
        &self.lost
    }

    /// What it came to, for meta.tally: the lines, the bytes and ticks received, the runs, the stretches.
    pub fn report(&self) -> Value {
        let mut m = Map::new();
        m.insert("channels".into(), json!(self.names));
        m.insert("bytes".into(), json!(self.bytes));
        if let Some(t) = self.ticks(self.bytes) {
            m.insert("ticks".into(), json!(t));
        }
        if let Some(b) = self.bits {
            m.insert("bits_per_sample".into(), json!(b));
        }
        m.insert("runs".into(), json!(self.runs));
        m.insert("stretches".into(), json!(self.stretches));
        if let Some(e) = self.at {
            m.insert("end_byte".into(), json!(e));
        }
        Value::Object(m)
    }
}

impl Feed for Tally {
    fn segment(&mut self, _: SegmentInfo) {}
    fn run(&mut self, p0: u64, data: Vec<u8>) -> Result<()> {
        self.take(p0, data.len() as u64);
        Ok(())
    }
    fn run_in(&mut self, p0: u64, _: Vec<u8>, range: std::ops::Range<usize>) -> Result<()> {
        self.take(p0, range.len() as u64);
        Ok(())
    }
    fn work(&mut self) -> Result<()> {
        Ok(())
    }
    fn lost_any(&self) -> bool {
        !self.lost.is_empty()
    }
}

/// What a stream's reader hands its pushes to: a spool that puts its lines together (`Keep::All`), or a tally of
/// its losses (`Keep::Losses`).
pub enum Taker {
    Spool(SpoolWorker),
    Tally(Tally),
}

/// What a `Taker` came to: a spool's parts and losses, or a tally's losses and its report (`Tally::report`).
#[derive(Debug, Default)]
pub struct Taken {
    pub parts: Vec<Part>,
    pub lost: Vec<Loss>,
    pub tally: Option<Value>,
}

impl From<SpoolWorker> for Taker {
    fn from(s: SpoolWorker) -> Taker {
        Taker::Spool(s)
    }
}

impl Taker {
    /// `ctl`'s watcher and software trigger on a spool (a tally has nothing to show).
    pub fn watch(&mut self, ctl: &crate::driver::Ctl) {
        if let Taker::Spool(s) = self {
            s.watch(ctl);
        }
    }

    /// The end: a spool's everything put together (`write_pos`: an error stop's), a tally's count.
    pub fn finish(self, write_pos: Option<u64>) -> Result<Taken> {
        match self {
            Taker::Spool(s) => {
                let (parts, lost) = s.finish(write_pos)?;
                Ok(Taken {
                    parts,
                    lost,
                    tally: None,
                })
            }
            Taker::Tally(t) => Ok(Taken {
                parts: vec![],
                lost: t.lost.clone(),
                tally: Some(t.report()),
            }),
        }
    }

    pub fn tally(&self) -> Option<&Tally> {
        match self {
            Taker::Tally(t) => Some(t),
            Taker::Spool(_) => None,
        }
    }
}

impl Feed for Taker {
    fn segment(&mut self, info: SegmentInfo) {
        match self {
            Taker::Spool(s) => s.segment(info),
            Taker::Tally(t) => t.segment(info),
        }
    }
    fn run(&mut self, p0: u64, data: Vec<u8>) -> Result<()> {
        match self {
            Taker::Spool(s) => s.run(p0, data),
            Taker::Tally(t) => t.run(p0, data),
        }
    }
    fn run_in(&mut self, p0: u64, buf: Vec<u8>, range: std::ops::Range<usize>) -> Result<()> {
        match self {
            Taker::Spool(s) => s.run_in(p0, buf, range),
            Taker::Tally(t) => t.run_in(p0, buf, range),
        }
    }
    fn work(&mut self) -> Result<()> {
        match self {
            Taker::Spool(s) => s.work(),
            Taker::Tally(t) => t.work(),
        }
    }
    fn lost_any(&self) -> bool {
        match self {
            Taker::Spool(s) => s.lost_any(),
            Taker::Tally(t) => t.lost_any(),
        }
    }
}

/// Whether a capture is a tally (`Keep::Losses`: meta.tally, no samples).
pub fn is_tally(a: &Acquired) -> bool {
    a.meta.contains_key("tally")
}

/// A tally's document (what `capture --keep losses` writes): its losses each with where it began and how long, in
/// ticks (`at_tick`, `ticks`; either missing when not known), their total, what was received, the capture's meta with
/// `extra` (its source, the rate asked).
pub fn document(a: &Acquired, extra: &Map<String, Value>) -> Value {
    let t = a.meta.get("tally").cloned().unwrap_or(Value::Null);
    let mut meta = a.meta.clone();
    meta.remove("tally");
    for (k, v) in extra {
        meta.insert(k.clone(), v.clone());
    }
    let lost: Vec<Value> = a
        .lost
        .iter()
        .map(|l| {
            let mut v = l.to_json();
            if let Some(at) = l.at_tick {
                v["at_tick"] = json!(at);
            }
            v
        })
        .collect();
    let known: i64 = a.lost.iter().filter_map(|l| l.ticks).sum();
    let unknown = a.lost.iter().filter(|l| l.ticks.is_none()).count();
    json!({
        "wireskein_tally": TALLY_VERSION,
        "complete": a.lost.is_empty(),
        "tick_hz": [a.tick_hz.0, a.tick_hz.1],
        "channels": t.get("channels").cloned().unwrap_or(json!([])),
        "received": {
            "bytes": t.get("bytes").cloned().unwrap_or(json!(0)),
            "ticks": t.get("ticks").cloned().unwrap_or(Value::Null),
            "runs": t.get("runs").cloned().unwrap_or(json!(0)),
            "stretches": t.get("stretches").cloned().unwrap_or(json!(0)),
        },
        "lost": lost,
        "lost_total": {"count": a.lost.len(), "ticks": known, "without_length": unknown},
        "meta": Value::Object(meta),
    })
}

/// A tally's document written to `out` (JSON).
pub fn write(a: &Acquired, out: &Path, extra: &Map<String, Value>) -> Result<()> {
    let doc = document(a, extra);
    let text = serde_json::to_string_pretty(&doc).map_err(|e| Error::Runtime(e.to_string()))?;
    std::fs::write(out, text + "\n").map_err(|e| Error::Io(format!("{}: {e}", out.display())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tally_says_each_loss_where_it_began_and_how_long() {
        // 2-byte samples: bytes [0, 100) came, [100, 160) skipped, [160, 200) came, then [200, 260) and a tail
        let mut t = Tally::new(vec!["A".into(), "B".into()], Some(16), false);
        t.take(0, 60);
        t.take(60, 40);
        t.take(160, 40);
        t.take(200, 60);
        t.lose_at_end(
            Some(20),
            "the stream's last 20 bytes did not arrive after the stop",
            true,
        );
        assert_eq!(t.bytes, 200);
        assert_eq!(t.runs, 4);
        let l = t.losses();
        assert_eq!(l.len(), 2);
        assert_eq!((l[0].after_part, l[0].at_tick, l[0].ticks), (0, Some(50), Some(30)));
        assert!(!l[0].stopped);
        assert_eq!((l[1].after_part, l[1].at_tick, l[1].ticks), (1, Some(130), Some(10)));
        assert!(l[1].stopped);
        let r = t.report();
        assert_eq!((r["ticks"].as_i64(), r["stretches"].as_i64()), (Some(100), Some(2)));
    }

    #[test]
    fn a_tally_that_stops_at_its_first_loss_counts_no_more() {
        let mut t = Tally::new(vec!["A".into()], Some(8), true);
        t.take(10, 5);
        t.take(15, 5);
        assert_eq!(t.bytes, 0);
        assert_eq!(t.losses().len(), 1);
        assert_eq!((t.losses()[0].after_part, t.losses()[0].at_tick), (-1, Some(0)));
        assert!(t.lost_any());
    }

    #[test]
    fn a_tally_s_document_is_its_losses_and_its_counts() {
        let mut t = Tally::new(vec!["A".into()], Some(8), false);
        t.take(0, 1000);
        t.take(1500, 500);
        let mut meta = Map::new();
        meta.insert("tally".into(), t.report());
        meta.insert("probe".into(), json!({"link": {"flow": {"budget": 1}}}));
        let a = Acquired {
            tick_hz: (1_000_000, 1),
            channels: vec![],
            meta,
            parts: Some(vec![]),
            lost: t.losses().to_vec(),
            layout: "timeline".into(),
            temp_dir: None,
            samples: None,
        };
        assert!(is_tally(&a));
        let mut extra = Map::new();
        extra.insert("source".into(), json!("demo:"));
        let d = document(&a, &extra);
        assert_eq!(d["wireskein_tally"], 1);
        assert_eq!(d["complete"], false);
        assert_eq!(d["received"]["bytes"], 1500);
        assert_eq!(d["received"]["ticks"], 1500);
        assert_eq!(d["lost"][0]["at_tick"], 1000);
        assert_eq!(d["lost"][0]["ticks"], 500);
        assert_eq!(d["lost_total"]["ticks"], 500);
        assert_eq!(d["meta"]["source"], "demo:");
        assert!(d["meta"].get("tally").is_none());
        assert_eq!(d["channels"], json!(["A"]));
    }
}
