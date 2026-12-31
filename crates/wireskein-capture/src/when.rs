//! When a capture's tick 0 was, on this computer's clock (wireskein-format §3.3's `start_unix_ns`), for a device
//! that does not tell it by a clock of its own (an OEP probe does): two recordings taken at the same time are laid on
//! one time axis by it.
//!
//! No device here says when it started. What is known is what it was seen to do, each of which bounds the time:
//!
//! - it had not started before it was told to (`starting`), nor before the capture was asked for;
//! - its first samples had come when they were there (`heard`: a stream's), or the whole of it had, less how long it
//!   is, when it was over (`Progress` from `Stage::Taking` to `Stage::Reading`) or came back at the latest;
//! - while it still took them (`Stage::Taking`, a one-shot's), its end, and so its start, was yet to come.
//!
//! The middle of what is left is the time, half its width the uncertainty: a millisecond or two for a device that
//! streams, more for one that waits for a trigger between two looks at it.

use crate::clock::Instant;
use crate::driver::Stage;
use crate::parts::{Acquired, Chan, Part};
use serde_json::{Map, Value, json};

/// The keys it is written by.
pub const START: &str = "start_unix_ns";
pub const UNCERTAINTY: &str = "start_unix_uncertainty_ns";

/// What was seen of a capture as it went.
#[derive(Debug, Clone, Default)]
pub struct Seen {
    /// not before this
    from: Option<Instant>,
    /// the last look but one at a one-shot not over yet, and the last
    taking: [Option<Instant>; 2],
    /// its first samples were there
    heard: Option<Instant>,
    /// it was over
    over: Option<Instant>,
}

impl Seen {
    pub(crate) fn starting(&mut self) {
        *self = Seen {
            from: Some(Instant::now()),
            ..Seen::default()
        };
    }
    pub(crate) fn heard(&mut self) {
        self.heard.get_or_insert_with(Instant::now);
    }
    pub(crate) fn idle(&mut self) {
        self.taking = [None; 2];
    }
    pub(crate) fn looked(&mut self, stage: Stage) {
        match stage {
            Stage::Taking => self.taking = [self.taking[1], Some(Instant::now())],
            Stage::Reading => {
                self.over.get_or_insert_with(Instant::now);
            }
        }
    }

    /// How long before `now` tick 0 was, seconds, and how far off that may be, of a capture `lasted` seconds long
    /// (`stream`: its samples came as they were taken). None: it did not take its time (nothing real was measured).
    fn ago(&self, now: Instant, lasted: f64, stream: bool) -> Option<(f64, f64)> {
        let ago = |t: Instant| now.saturating_duration_since(t).as_secs_f64();
        let from = ago(self.from?);
        // (the latest it can have been, and the earliest, as ages)
        let mut late = lasted + self.over.filter(|_| !stream).map_or(0.0, ago);
        let mut early = from;
        if stream && let Some(t) = self.heard {
            late = late.max(ago(t));
        }
        if !stream && let Some(t) = self.taking[0] {
            early = early.min(ago(t) + lasted);
        }
        if from + 1e-3 < lasted {
            return None;
        }
        let late = late.min(early);
        Some(((early + late) / 2.0, (early - late) / 2.0))
    }
}

fn ticks(p: &Part, hz: (u64, u64)) -> f64 {
    let tick = crate::ratio::Ratio::new(hz.0 as i128, hz.1 as i128);
    let of = |c: &Chan| match c {
        Chan::Analog(a) => a.end_at(tick).max(0) as u64,
        c => c.end(),
    };
    p.samples.or_else(|| p.channels.iter().map(of).max()).unwrap_or(0) as f64
}

/// The time of tick 0 written into each part of `got` (a part with no place on the stream's time: not), or into its
/// own facts when it is one piece, unless it has a clock of its own.
pub(crate) fn stamp(got: &mut Acquired, seen: &Seen, stream: bool) {
    let own = got.meta.contains_key("start_ns")
        || got.meta.contains_key(START)
        || got.meta.get("probe").is_some_and(|p| p.get("clock").is_some())
        || got.parts.iter().flatten().any(|p| p.meta.contains_key("start_ns"));
    if own || got.meta.contains_key("tally") {
        return;
    }
    let hz = got.tick_hz;
    let rate = hz.0 as f64 / hz.1.max(1) as f64;
    let end = match &got.parts {
        None => ticks(
            &Part {
                channels: got.channels.clone(),
                meta: Map::new(),
                tick0: None,
                samples: got.samples,
            },
            hz,
        ),
        Some(ps) => {
            let ends = ps.iter().map(|p| p.tick0.unwrap_or(0) as f64 + ticks(p, hz));
            ends.fold(0.0, f64::max)
        }
    };
    let Some((ago, off)) = seen.ago(Instant::now(), end / rate, stream) else {
        return;
    };
    let zero = crate::clock::unix().as_nanos() as i128 - (ago * 1e9) as i128;
    let put = |m: &mut Map<String, Value>, tick0: i64| {
        let at = zero + (tick0 as f64 / rate * 1e9) as i128;
        m.insert(START.into(), json!(at as i64));
        m.insert(UNCERTAINTY.into(), json!((off * 1e9).ceil() as i64));
    };
    match &mut got.parts {
        None => put(&mut got.meta, 0),
        Some(ps) => {
            let one = ps.len() == 1;
            for p in ps {
                if let Some(t) = p.tick0.or(one.then_some(0)) {
                    put(&mut p.meta, t);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn what_was_seen_bounds_the_start() {
        let t0 = Instant::now();
        let at = |ms: u64| Some(t0 + Duration::from_millis(ms));
        let ago = |s: &Seen, now: u64, lasted: f64, stream| s.ago(t0 + Duration::from_millis(now), lasted, stream);
        let near = |a: Option<(f64, f64)>, b: (f64, f64)| {
            let a = a.expect("a time");
            assert!((a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6, "{a:?} {b:?}");
        };
        // told to start at 100 ms, one second long, back at 1200 ms: it began from 100 to 200 ms
        let mut s = Seen {
            from: at(100),
            ..Seen::default()
        };
        near(ago(&s, 1200, 1.0, false), (1.05, 0.05));
        // a stream whose first samples came at 104 ms
        s.heard = at(104);
        near(ago(&s, 1200, 1.0, true), (1.098, 0.002));
        // a one-shot of 0.1 s that waited for its trigger: still at it at 5000 ms, over at 5010 ms
        let s = Seen {
            from: at(100),
            taking: [at(5000), at(5010)],
            heard: None,
            over: at(5010),
        };
        near(ago(&s, 6000, 0.1, false), (1.095, 0.005));
        // no second passed in the second it says it took: a stand-in's
        assert!(ago(&s, 200, 1.0, false).is_none());
    }
}
