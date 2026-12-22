//! How a capture is taken when the user does not say ([`How`]): the mode, the rate and the length are one thing,
//! decided from the device, the channels taken and the trigger. Nothing is fixed here.
//!
//! The ceiling is what the device takes with these channels in this mode, and where the samples cross a link of a
//! known speed as they are taken, what the link carries (`Caps::ceiling`). The rate, by itself ([`auto`]):
//!
//! - samples that cross the link as they are taken are lost when the host is late: the largest rate offered at or
//!   under half the ceiling;
//! - a device that keeps them in its own memory loses nothing by speed, only length: the same, or a slower one (down
//!   to a tenth) it has a much larger memory for;
//! - after a capture that lost data, under the rate it was lost at ([`Lost`]), as much a second as crossed then;
//! - a bus given with a speed decides instead (`plan::rate_for`).
//!
//! The mode and the length follow ([`taking`]): without a trigger a device that streams runs until it is stopped; with
//! one, or from its own memory, a one-shot of what the memory holds at the rate ([`LONGEST_S`] and [`MOST_SAMPLES`] at
//! most), [`UNKNOWN_S`] where that is not known.
//!
//! What is set by hand (`How::Hand`) stands; there the rate can still be chosen by itself, the length asked held by
//! the memory. [`RateNote`] says why the rate is what it is, and when it is over what is safe.

use crate::capture::{CaptureMode, CaptureModel, KnownDevice, Length, Settings};
use crate::plan::fill;
use crate::summary::{fmt_rate, fmt_secs};
use crate::text::{Lang, tr};
use serde::{Deserialize, Serialize};
use wireskein_capture::Caps;
use wireskein_capture::packed::Packing;
use wireskein_capture::request::Mode;

/// A larger memory is worth going down to this share of half the ceiling...
const LEAST_SHARE: u64 = 10;
/// ...when it holds this many times the samples.
const LARGER: u64 = 4;
/// A capture chosen by itself is this long at most, seconds, and this many samples.
pub const LONGEST_S: f64 = 10.0;
pub const MOST_SAMPLES: u64 = 1 << 27;
/// Its length where what the device holds is not known, seconds.
pub const UNKNOWN_S: f64 = 1.0;
/// "Longer" goes this many times slower.
const LONGER: u64 = 10;

/// How a capture is taken: by itself, or as set by hand.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum How {
    /// the rate with room to spare, as long as it goes
    #[default]
    Auto,
    /// the fastest the device takes
    Fine,
    /// slower, for longer
    Long,
    /// the mode, the rate and the length as they are set
    Hand,
}

impl How {
    pub const ALL: [How; 4] = [How::Auto, How::Fine, How::Long, How::Hand];
    /// A form kept before this was: all of it set by hand.
    pub fn hand() -> How {
        How::Hand
    }
    pub fn text_key(self) -> &'static str {
        match self {
            How::Auto => "how.auto",
            How::Fine => "how.fine",
            How::Long => "how.long",
            How::Hand => "how.hand",
        }
    }
}

/// What makes the length what it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Ends {
    /// until stopped
    Stopped,
    /// the device's memory full
    Full,
    /// `LONGEST_S` or `MOST_SAMPLES`: its memory would hold more
    Most,
    /// `UNKNOWN_S`: what it holds is not known
    Unknown,
}

/// A capture as a [`How`] comes to on a device.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Taking {
    pub mode: CaptureMode,
    pub rate_hz: u64,
    pub length: Length,
    pub ends: Ends,
}

/// The losses kept of a device at most (one of each way of taking, the slowest).
const LOST_MAX: usize = 8;

/// A capture that lost data: how its samples were taken (across the link as they came, or in the device's memory),
/// the bits a sample was and the rate; how long it went.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Lost {
    pub live: bool,
    pub bits: usize,
    pub rate_hz: u64,
    pub ms: u64,
}

impl Lost {
    fn per_s(&self) -> u128 {
        self.rate_hz as u128 * self.bits.max(1) as u128
    }
}

/// Why the rate is what it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Why {
    /// half the ceiling: the samples cross the link as they are taken
    Live,
    /// half the ceiling: the faster, the shorter its memory lasts
    Memory,
    /// a slower one, for the larger memory it has for it
    Larger,
    /// the fastest whose length asked its memory holds, seconds
    Holds(f64),
    /// under the rate data was lost at
    Lost(u64),
    /// nothing slower is offered
    Slowest,
}

/// The rate chosen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Auto {
    pub rate_hz: u64,
    /// the fastest these channels can go in this mode
    pub ceiling: u64,
    pub why: Why,
}

/// A line under the rate: why it is what it is; `warn`: it is over what is safe for the device.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RateNote {
    pub text: String,
    pub warn: bool,
}

/// A ceiling at or over this is none said.
const NO_LIMIT: u64 = 1_000_000_000_000;

/// How the settings' capture is taken on the device: what its limits are looked up by.
struct Way<'a> {
    s: &'a Settings,
    caps: &'a Caps,
    lines: usize,
    trigger: bool,
}

impl<'a> Way<'a> {
    fn of(s: &'a Settings, caps: &'a Caps) -> Way<'a> {
        Way {
            s,
            caps,
            lines: count(s, caps),
            trigger: s.trigger.is_some() && !s.mode.streams(),
        }
    }
    fn live(&self) -> bool {
        self.caps.live(self.s.mode.mode())
    }
    fn ceiling(&self) -> Option<u64> {
        self.caps.ceiling(self.s.mode.mode(), self.lines, self.trigger)
    }
    fn bits(&self) -> usize {
        match (&self.caps.stream, self.live()) {
            (Some(s), true) => s.bits(self.lines),
            _ => Packing::bytes_for(self.lines).width,
        }
    }
    /// The rate data was lost at, for a sample of these lines (the same bytes a second).
    fn lost(&self, known: Option<&KnownDevice>) -> Option<u64> {
        let l = known?.lost.iter().find(|l| l.live == self.live())?;
        Some((l.per_s() / self.bits() as u128).min(u64::MAX as u128) as u64)
    }
    /// How much of the length asked its memory holds at `rate`, 0 to 1 (1 where it does not say).
    fn held(&self, length: Length, rate: u64) -> f64 {
        let want = length.samples(rate).max(1);
        self.part(rate).map_or(1.0, |n| (n as f64 / want as f64).min(1.0))
    }
    fn part(&self, rate: u64) -> Option<u64> {
        let segments = self.s.part_count();
        self.caps
            .memory
            .as_ref()?
            .part_samples(self.s.mode.mode(), self.lines, self.trigger, rate, segments)
    }
}

/// The channels taken as they count against the device's limits (one at least).
pub fn count(s: &Settings, caps: &Caps) -> usize {
    caps.count(s.lines.iter().filter(|l| l.on).map(|l| l.id.as_str()))
        .max(1)
}

/// The rates the device offers with the channels taken in the mode set, low to high, up to its ceiling (it lists
/// none: 1-2-5 steps up to it).
pub fn offered(s: &Settings, caps: &Caps) -> Vec<u64> {
    let max = Way::of(s, caps).ceiling();
    let min = caps.min_rate(s.mode.mode());
    let mut out: Vec<u64> = if caps.rates.is_empty() {
        crate::capture::rate_steps(max.unwrap_or(200_000_000))
    } else {
        caps.rates.clone()
    };
    out.retain(|r| *r >= min && max.is_none_or(|m| *r <= m));
    if out.is_empty() && caps.rates.is_empty() && min > 0 {
        // the link carries less than the slowest it takes: that one, and what is lost is said
        out.push(min);
    }
    out.sort_unstable();
    out
}

/// The rate for the settings from the device alone (None: it says no limit to go by, or offers nothing).
pub fn auto(s: &Settings, caps: &Caps, known: Option<&KnownDevice>) -> Option<Auto> {
    let w = Way::of(s, caps);
    let ceiling = w.ceiling().filter(|c| *c < NO_LIMIT)?;
    let offered = offered(s, caps);
    let first = *offered.first()?;
    let half = ceiling / 2;
    let slow: Vec<u64> = offered.iter().copied().filter(|r| *r <= half).collect();
    let lost = w.lost(known);
    let under: Vec<u64> = slow.iter().copied().filter(|r| lost.is_none_or(|l| *r < l)).collect();
    let got = |rate_hz, why| Auto { rate_hz, ceiling, why };
    let Some(&top) = under.last() else {
        return Some(got(first, Why::Slowest));
    };
    let by_loss = slow.last() != Some(&top);
    if w.live() {
        let why = lost.filter(|_| by_loss).map_or(Why::Live, Why::Lost);
        return Some(got(top, why));
    }
    let by = |r: u64, memory: Why| match lost.filter(|_| by_loss) {
        _ if r < top => got(r, memory),
        Some(l) => got(r, Why::Lost(l)),
        None => got(r, Why::Memory),
    };
    if s.how != How::Hand {
        // the length follows: as fast, or slower into a much larger memory
        let r = w.part(top).and_then(|n| {
            let larger = |r: &u64| w.part(*r).is_some_and(|m| m >= n.saturating_mul(LARGER));
            under
                .iter()
                .rev()
                .take_while(|r| **r >= top / LEAST_SHARE)
                .copied()
                .find(larger)
        });
        return Some(by(r.unwrap_or(top), Why::Larger));
    }
    // the fastest that holds the length; none does: the one that holds the most of it
    let mut best = (0.0, top);
    for r in under.iter().rev().copied() {
        let h = w.held(s.length, r);
        if h > best.0 {
            best = (h, r);
        }
        if h >= 1.0 {
            break;
        }
    }
    Some(by(best.1, Why::Holds(s.length.seconds(best.1))))
}

/// The settings' capture on the device as `how` comes to (None: by hand, or the device says no limit to go by).
pub fn taking(s: &Settings, caps: &Caps, known: Option<&KnownDevice>, how: How) -> Option<Taking> {
    if how == How::Hand {
        return None;
    }
    // with the channels taken: a device may stream only some of its lines
    let on = || s.lines.iter().filter(|l| l.on).map(|l| l.id.as_str());
    let has = |m: Mode| caps.does(m, on());
    let trigger = s.trigger.is_some();
    // (a stream leaves the device's trigger unused: never gone over to for lines its one-shot does not take, which is
    // said on the channels)
    let waits = trigger && caps.modes.contains(&Mode::OneShot);
    let stream = has(Mode::Stream) && caps.stream.is_some() && (s.soft.is_some() || !waits);
    let shot = has(Mode::OneShot) && s.soft.is_none();
    let mut t = Settings {
        how: How::Auto,
        rate_auto: true,
        mode: if stream {
            CaptureMode::Stream
        } else {
            CaptureMode::OneShot
        },
        ..s.clone()
    };
    if how == How::Fine && stream && shot && caps.memory.is_some() {
        // the faster of the two: its memory, or its stream
        let most = |m: CaptureMode| {
            t.mode = m;
            Way::of(&t, caps).ceiling()
        };
        let [a, b] = [CaptureMode::Stream, CaptureMode::OneShot].map(most);
        t.mode = if b > a {
            CaptureMode::OneShot
        } else {
            CaptureMode::Stream
        };
    }
    let rates = offered(&t, caps);
    let bus = crate::plan::rate_for(&t, &rates);
    let usual = || bus.or_else(|| auto(&t, caps, known).map(|a| a.rate_hz));
    Way::of(&t, caps).ceiling().filter(|c| *c < NO_LIMIT)?;
    let rate = match how {
        How::Fine => *rates.last()?,
        // (no slower than a bus given can be read at)
        How::Long if bus.is_none() => {
            let to = usual()? / LONGER;
            rates
                .iter()
                .rev()
                .copied()
                .find(|r| *r <= to)
                .or(rates.first().copied())?
        }
        _ => usual()?,
    };
    let w = Way::of(&t, caps);
    let (length, ends) = if t.mode == CaptureMode::Stream {
        (Length::Seconds(0.0), Ends::Stopped)
    } else if let Some(n) = w.part(rate).filter(|n| *n > 0) {
        let most = ((rate as f64 * LONGEST_S) as u64).clamp(1, MOST_SAMPLES);
        let ends = if n > most { Ends::Most } else { Ends::Full };
        (Length::Samples(n.min(most)), ends)
    } else {
        let long = if how == How::Long { LONGER as f64 } else { 1.0 };
        let most = MOST_SAMPLES as f64 / rate.max(1) as f64;
        (Length::Seconds((UNKNOWN_S * long).min(most)), Ends::Unknown)
    };
    Some(Taking {
        mode: t.mode,
        rate_hz: rate,
        length,
        ends,
    })
}

/// A length as it is said: "until stopped", "5.2 ms (memory full)".
pub fn length_text(length: Length, rate_hz: u64, ends: Option<Ends>, lang: Lang) -> String {
    let secs = length.seconds(rate_hz);
    if secs <= 0.0 {
        return tr("quick.until_stopped", lang).into();
    }
    // (what a memory comes to: three digits)
    let step = 10f64.powi(secs.log10().floor() as i32 - 2);
    let len = || fmt_secs((secs / step).round() * step);
    match ends {
        Some(Ends::Full) => fill(tr("how.full", lang), &[("len", len())]),
        Some(Ends::Most) => fill(tr("how.most", lang), &[("len", len())]),
        _ => fmt_secs(secs),
    }
}

/// The rates from which data may be lost with these settings: over half the ceiling where the samples cross the link
/// as they are taken, and from the rate data was lost at. (the fastest safe, whether a loss says so)
pub fn safe(s: &Settings, caps: &Caps, known: Option<&KnownDevice>) -> Option<(u64, bool)> {
    let w = Way::of(s, caps);
    let half = w.live().then(|| w.ceiling()).flatten().map(|c| c / 2);
    let lost = w.lost(known).map(|l| l.saturating_sub(1));
    match (half, lost) {
        (Some(h), Some(l)) => Some((h.min(l), l < h)),
        (Some(h), None) => Some((h, false)),
        (None, l) => l.map(|l| (l, true)),
    }
}

impl KnownDevice {
    /// A capture of `secs` seconds done: what it lost kept (the slowest of its way), or a loss at no more a second and no longer than
    /// it went without one let go.
    pub fn went(&mut self, s: &Settings, caps: &Caps, lost: bool, secs: f64) {
        let w = Way::of(s, caps);
        let now = Lost {
            live: w.live(),
            bits: w.bits(),
            rate_hz: s.rate_hz,
            ms: (secs * 1000.0) as u64,
        };
        let same = self.lost.iter().position(|l| l.live == now.live);
        if lost {
            match same {
                Some(k) if self.lost[k].per_s() <= now.per_s() => {}
                Some(k) => self.lost[k] = now,
                None => self.lost.push(now),
            }
            self.lost.truncate(LOST_MAX);
        } else if let Some(k) = same.filter(|k| self.lost[*k].per_s() <= now.per_s() && self.lost[*k].ms <= now.ms) {
            self.lost.remove(k);
        }
    }
}

/// A choice of how to take it, with what it comes to on the device.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct HowChoice {
    pub how: How,
    /// "automatic · 12 MS/s · until stopped"
    pub text: String,
    /// what it is for, and what to know of it
    pub detail: String,
    pub on: bool,
}

impl CaptureModel {
    /// "12 MS/s · until stopped", as set.
    fn how_figures(&self, t: &Taking, lang: Lang) -> String {
        format!(
            "{} · {}",
            fmt_rate(t.rate_hz as f64),
            length_text(t.length, t.rate_hz, Some(t.ends), lang)
        )
    }

    /// How the capture is taken in one line: "automatic · 12 MS/s · until stopped".
    pub fn how_text(&self, lang: Lang) -> String {
        let s = &self.settings;
        let name = tr(s.how.text_key(), lang);
        let now = self
            .device
            .as_ref()
            .filter(|d| d.source == s.source)
            .and_then(|d| taking(s, &d.caps, self.known.get(&s.source), s.how));
        match now {
            Some(t) => format!("{name} · {}", self.how_figures(&t, lang)),
            None => {
                let len = length_text(s.length, s.rate_hz, None, lang);
                format!("{name} · {} · {len}", fmt_rate(s.rate_hz as f64))
            }
        }
    }

    /// The ways to take it on the device open, each with what it comes to; one that comes to the same as one before
    /// it is left out. By hand last.
    pub fn how_choices(&self, lang: Lang) -> Vec<HowChoice> {
        let s = &self.settings;
        let Some(d) = self.device.as_ref().filter(|d| d.source == s.source) else {
            return vec![];
        };
        let known = self.known.get(&s.source);
        let mut seen: Vec<Taking> = vec![];
        let mut out = vec![];
        for how in [How::Auto, How::Fine, How::Long] {
            let Some(t) = taking(s, &d.caps, known, how) else {
                continue;
            };
            let same = |x: &Taking| x.rate_hz == t.rate_hz && x.mode == t.mode && x.length == t.length;
            if s.how != how && seen.iter().any(same) {
                continue;
            }
            seen.push(t);
            let mut set = Settings {
                how,
                mode: t.mode,
                rate_hz: t.rate_hz,
                length: t.length,
                ..s.clone()
            };
            set.rate_auto = true;
            let live = Way::of(&set, &d.caps).live();
            let key = match (how, live) {
                (How::Fine, true) => "how.fine_live",
                (How::Fine, false) => "how.fine_memory",
                (How::Long, true) => "how.long_live",
                (How::Long, false) => "how.long_memory",
                _ => "how.auto_tip",
            };
            let mut detail = tr(key, lang).to_string();
            if how == How::Fine
                && live
                && let Some((m, _)) = safe(&set, &d.caps, known).filter(|(m, _)| t.rate_hz > *m)
            {
                detail = fill(tr("rate.over_short", lang), &[("rate", fmt_rate(m as f64))]);
            }
            out.push(HowChoice {
                how,
                text: format!("{} · {}", tr(how.text_key(), lang), self.how_figures(&t, lang)),
                detail,
                on: s.how == how,
            });
        }
        out.push(HowChoice {
            how: How::Hand,
            text: tr("how.hand_more", lang).into(),
            detail: tr("how.hand_tip", lang).into(),
            on: s.how == How::Hand,
        });
        out
    }

    /// The last capture ended by itself before the disk or the memory ran out: said (None: it did not).
    pub fn ended_note(&self, lang: Lang) -> Option<&'static str> {
        use wireskein_capture::room::Full;
        Some(match self.run.as_ref()?.ended()? {
            Full::Disk => tr("cap.ended_disk", lang),
            Full::Memory => tr("cap.ended_memory", lang),
        })
    }

    /// Why the rate is what it is, or that it is over what is safe for the device (None: nothing to say - no device
    /// open, a rate set by hand and safe).
    pub fn rate_note(&self, lang: Lang) -> Option<RateNote> {
        let s = &self.settings;
        let caps = &self.device.as_ref().filter(|d| d.source == s.source)?.caps;
        let known = self.known.get(&s.source);
        let t = |k: &'static str| tr(k, lang);
        let hz = |r: u64| fmt_rate(r as f64);
        let over = safe(s, caps, known).filter(|(m, _)| s.rate_hz > *m).map(|(m, lost)| {
            if lost {
                fill(t("rate.over_lost"), &[("rate", hz(m + 1))])
            } else {
                fill(t("rate.over"), &[("rate", hz(m))])
            }
        });
        let note = |text: String, warn: bool| Some(RateNote { text, warn });
        // (chosen by itself: also by hand, where only the length and the mode are set)
        let by_itself = if s.how == How::Hand {
            s.rate_auto
        } else {
            s.how != How::Fine
        };
        if by_itself && let Some(want) = crate::plan::wanted_rate(s) {
            // the bus that wants the fastest
            let bus = s
                .buses
                .iter()
                .find(|b| b.needs().is_some_and(|(w, _)| w >= want))
                .map(|b| crate::lane_info::protocol_name(&b.protocol))
                .unwrap_or_default();
            let text = fill(t("rate.bus"), &[("bus", bus)]);
            let warn = over.is_some();
            return note(
                [Some(text), over]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(t("rate.and")),
                warn,
            );
        }
        let a = auto(s, caps, known).filter(|a| by_itself && a.rate_hz == s.rate_hz);
        let Some(a) = a else {
            return note(over?, true);
        };
        let max = hz(a.ceiling);
        let mut text = match a.why {
            Why::Live => fill(t("rate.live"), &[("max", max)]),
            Why::Memory => fill(t("rate.memory"), &[("max", max)]),
            Why::Larger => t("rate.larger").into(),
            Why::Holds(x) => fill(t("rate.holds"), &[("len", fmt_secs(x))]),
            Why::Lost(l) => fill(t("rate.lost"), &[("rate", hz(l))]),
            Why::Slowest => t("rate.slowest").into(),
        };
        let warn = a.why == Why::Slowest && over.is_some();
        if let Some(o) = over.filter(|_| warn) {
            text += t("rate.and");
            text += &o;
        }
        note(text, warn)
    }

    /// For the last capture, when it lost data: the rate to take it at instead, or that its link went (None: no loss,
    /// or nothing slower).
    pub fn loss_advice(&self, lang: Lang) -> Option<String> {
        let r = self.run.as_ref()?;
        if r.link_lost {
            return Some(tr("cap.ended_link", lang).into());
        }
        let to = r.try_rate?;
        let args = [
            ("rate", fmt_rate(r.settings.rate_hz as f64)),
            ("try", fmt_rate(to as f64)),
        ];
        Some(fill(tr("rate.try", lang), &args))
    }
}
