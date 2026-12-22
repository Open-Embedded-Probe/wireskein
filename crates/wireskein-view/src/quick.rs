//! The capture settings changed most, on the bar beside "Capture" as lists that open: the device, the channels, the
//! rate, the length, the trigger. Each shows what is set and offers a few choices, each a [`CaptureCmd`] on the same
//! settings the "Capture" side edits (`CaptureModel::settings`). With no device open only the device can be chosen;
//! what the device does not have (a trigger) is said so in its place.

use crate::Session;
use crate::capture::{CaptureCmd, CaptureMode, Length, Trigger};
use crate::plan::fill;
use crate::summary::{fmt_rate, fmt_secs};
use crate::text::tr;
use serde::Serialize;

/// Which setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum QuickKind {
    Device,
    Channels,
    Rate,
    Length,
    Trigger,
}

/// A choice of a list.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct QuickChoice {
    pub label: String,
    /// under it, dimmer (a device's channels and rate)
    pub detail: String,
    /// it is what is set
    pub on: bool,
    pub cmd: CaptureCmd,
}

impl QuickChoice {
    fn new(label: impl Into<String>, on: bool, cmd: CaptureCmd) -> QuickChoice {
        QuickChoice {
            label: label.into(),
            detail: String::new(),
            on,
            cmd,
        }
    }
}

/// A setting on the bar.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Quick {
    pub kind: QuickKind,
    /// "Rate"
    pub name: String,
    /// "100 MS/s"; "—" where the device has none or none is open
    pub value: String,
    /// it can be opened
    pub enabled: bool,
    pub choices: Vec<QuickChoice>,
    /// why it cannot be changed, or what to know of the choices (the rate a bus wants)
    pub note: Option<String>,
}

/// The lengths offered, seconds.
pub const LENGTHS_S: [f64; 6] = [0.001, 0.01, 0.1, 1.0, 10.0, 60.0];
/// The rates offered at most (the fastest first).
const RATES_MAX: usize = 9;
/// The lines whose edges are offered at most.
const TRIGGER_LINES: usize = 8;

/// An edge as the bar writes it, by the driver's name of it ("↓"); None: another kind of trigger.
fn edge_mark(kind: &str) -> Option<&'static str> {
    match kind {
        "rise" | "rising" | "r" => Some("↑"),
        "fall" | "falling" | "f" => Some("↓"),
        _ => None,
    }
}

impl Session {
    /// The settings on the bar, in order.
    pub fn quick(&self) -> Vec<Quick> {
        let lang = self.lang;
        let t = |k: &'static str| tr(k, lang);
        let m = &self.capture;
        let s = &m.settings;
        let form = m.form(lang);
        let open = m.device.as_ref().is_some_and(|d| d.source == s.source);
        let first = (!open).then(|| t("cap.open_first").to_string());
        let value = |v: String| if open { v } else { "—".to_string() };

        // the device: those connected, the one of the form
        let rows = crate::start::device_rows(self);
        let label = rows
            .iter()
            .find(|d| d.chosen)
            .map(|d| short_device(&d.label))
            // two of one short name (the demo's): the address tells them apart
            .filter(|l| rows.iter().filter(|d| short_device(&d.label) == *l).count() == 1)
            .unwrap_or_else(|| short_device(&s.source));
        let device = Quick {
            kind: QuickKind::Device,
            name: t("quick.device").into(),
            value: if s.source.trim().is_empty() {
                t("quick.choose").into()
            } else {
                label
            },
            enabled: m.unavailable(lang).is_none(),
            choices: rows
                .iter()
                .map(|d| QuickChoice {
                    detail: d.said(lang),
                    ..QuickChoice::new(d.label.clone(), d.chosen, CaptureCmd::OpenDevice(d.source.clone()))
                })
                .collect(),
            note: rows
                .is_empty()
                .then(|| t(if m.listed { "start.no_devices" } else { "cap.listing" }).into()),
        };

        // the channels: how many of how many, taken many at a time (a frontend draws each beside them)
        let (on, n) = (s.lines.iter().filter(|l| l.on).count(), s.lines.len());
        let mut choices = vec![QuickChoice::new(t("cap.all"), on == n, CaptureCmd::AllLines(true))];
        for k in [8, 4].into_iter().filter(|k| n > *k) {
            let first = s.lines.iter().enumerate().all(|(i, l)| l.on == (i < k));
            choices.push(QuickChoice::new(
                fill(t("quick.first"), &[("n", k.to_string())]),
                first,
                CaptureCmd::FirstLines(k),
            ));
        }
        choices.push(QuickChoice::new(t("cap.none"), on == 0, CaptureCmd::AllLines(false)));
        let channels = Quick {
            kind: QuickKind::Channels,
            name: t("quick.channels").into(),
            value: value(format!("{on}/{n}")),
            enabled: open,
            choices,
            note: first.clone().or_else(|| {
                form.rate_max
                    .map(|m| fill(t("quick.fastest"), &[("rate", fmt_rate(m as f64))]))
            }),
        };

        // the rate: the device's, the fastest first; the one set always among them
        let mut rates: Vec<u64> = form.rates.clone();
        rates.sort_unstable_by(|a, b| b.cmp(a));
        rates.dedup();
        rates.truncate(RATES_MAX);
        if s.rate_hz > 0 && !rates.contains(&s.rate_hz) {
            rates.push(s.rate_hz);
            rates.sort_unstable_by(|a, b| b.cmp(a));
        }
        let rate = Quick {
            kind: QuickKind::Rate,
            name: t("quick.rate").into(),
            value: value(fmt_rate(s.rate_hz as f64)),
            enabled: open,
            choices: rates
                .iter()
                .map(|&r| QuickChoice::new(fmt_rate(r as f64), r == s.rate_hz, CaptureCmd::SetRate(r)))
                .collect(),
            note: first
                .clone()
                .or_else(|| m.bus_rates(lang).into_iter().find_map(|r| r.short)),
        };

        // the length: a time, whatever way it is set
        let secs = s.length.seconds(s.rate_hz);
        let fits = |x: f64| {
            // no longer than the device holds (a stream: as long as asked)
            form.max_samples
                .is_none_or(|n| s.rate_hz == 0 || x * s.rate_hz as f64 <= n as f64)
        };
        let length = Quick {
            kind: QuickKind::Length,
            name: t("quick.length").into(),
            value: value(if secs > 0.0 {
                fmt_secs(secs)
            } else {
                t("quick.until_stopped").into()
            }),
            enabled: open,
            choices: LENGTHS_S
                .iter()
                .filter(|x| fits(**x))
                .map(|&x| {
                    QuickChoice::new(
                        fmt_secs(x),
                        (secs - x).abs() <= x * 1e-6,
                        CaptureCmd::SetLength(Length::Seconds(x)),
                    )
                })
                .collect(),
            note: first.clone().or_else(|| {
                let n = form.max_samples.filter(|_| s.rate_hz > 0)?;
                let most = fmt_secs(n as f64 / s.rate_hz as f64);
                Some(fill(t("quick.holds"), &[("len", most)]))
            }),
        };

        // the trigger: at once, or an edge of a line taken; where the device has none, said so
        let soft = form.soft && s.mode == CaptureMode::Stream;
        let has = !form.triggers.is_empty() || soft;
        let shown = |id: &str| -> String {
            s.lines
                .iter()
                .chain(&s.analog)
                .find(|l| l.id == id)
                .map(|l| l.name.trim())
                .filter(|n| !n.is_empty())
                .unwrap_or(id)
                .to_string()
        };
        let edge = |x: &Trigger| format!("{} {}", shown(&x.line), edge_mark(&x.kind).unwrap_or(&x.kind));
        let mut choices = vec![];
        if has {
            let off = if s.soft.is_some() {
                CaptureCmd::SetSoft(None)
            } else {
                CaptureCmd::SetTrigger(None)
            };
            choices.push(QuickChoice::new(
                t("quick.at_once"),
                s.trigger.is_none() && s.soft.is_none(),
                off,
            ));
        }
        for l in s.lines.iter().filter(|l| l.on).take(TRIGGER_LINES) {
            for k in form.triggers.iter().filter(|k| edge_mark(k).is_some()) {
                let x = Trigger {
                    line: l.id.clone(),
                    kind: k.clone(),
                };
                choices.push(QuickChoice::new(
                    edge(&x),
                    s.trigger.as_ref() == Some(&x),
                    CaptureCmd::SetTrigger(Some(x)),
                ));
            }
        }
        let trigger = Quick {
            kind: QuickKind::Trigger,
            name: t("quick.trigger").into(),
            value: value(match (&s.trigger, &s.soft) {
                _ if !has => "—".into(),
                (Some(x), _) => edge(x),
                (None, Some(x)) => t(x.what.text_key()).into(),
                (None, None) => t("quick.none").into(),
            }),
            enabled: open && has,
            choices,
            note: first.or_else(|| (!has).then(|| t("quick.no_trigger").into())),
        };
        vec![device, channels, rate, length, trigger]
    }

    /// "Capture" on the bar starts one now: a device is open and nothing is wrong with the settings (else it shows
    /// them).
    pub fn quick_ready(&self) -> bool {
        self.capture.device.is_some() && self.capture.check(self.lang).is_ok()
    }
}

/// A device's name short enough for the bar: without what is in brackets after it, at most 16 characters.
fn short_device(label: &str) -> String {
    const MOST: usize = 16;
    let base = label.split(['（', '(', '?']).next().unwrap_or(label).trim();
    let base = if base.is_empty() { label } else { base };
    if base.chars().count() <= MOST {
        return base.to_string();
    }
    let s: String = base.chars().take(MOST - 1).collect();
    format!("{}…", s.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_s_name_cut_for_the_bar() {
        assert_eq!(short_device("デモデバイス（UART・I2C・SPI、実機なし）"), "デモデバイス");
        assert_eq!(short_device("LA V2 (16 lines)"), "LA V2");
        assert_eq!(short_device("a very long name of a device").chars().count(), 16);
        assert_eq!(short_device(""), "");
    }
}
