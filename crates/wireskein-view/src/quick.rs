//! The capture settings changed most, on the bar beside "Capture" as lists that open: the device, the channels, the
//! how it is taken (the mode, the rate and the length are one: `rate`), the trigger. Each shows what is set and offers a few choices, each a [`CaptureCmd`] on the same
//! settings the "Capture" side edits (`CaptureModel::settings`). With no device open only the device can be chosen;
//! what the device does not have (a trigger) is said so in its place.

use crate::Session;
use crate::capture::{CaptureCmd, CaptureMode, Trigger};
use crate::plan::fill;
use crate::summary::fmt_rate;
use crate::text::tr;
use serde::Serialize;

/// Which setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum QuickKind {
    Device,
    Channels,
    How,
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

/// A row of choices of a thing (the trigger's: a line with the conditions it can be given).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct QuickRow {
    /// the line's name as it is shown
    pub name: String,
    /// its id on the device
    pub id: String,
    pub choices: Vec<QuickChoice>,
}

/// Why a capture cannot start now, and the setting to look at (`Session::capture_blocked`).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Blocked {
    pub step: QuickKind,
    pub text: String,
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
    /// the choices of each thing of many (the trigger: every line taken with the conditions the device has, ↑ ↓ H
    /// L; `choices` has "at once" only then)
    pub rows: Vec<QuickRow>,
    /// why it cannot be changed, or what to know of the choices (the rate a bus wants)
    pub note: Option<String>,
}

/// A trigger's kind as the bar writes it, by the driver's name of it ("↓", "H"); None: another kind of trigger.
fn edge_mark(kind: &str) -> Option<&'static str> {
    crate::capture::TrigMark::of_kind(kind).map(|m| m.glyph())
}

impl Session {
    /// What the next capture takes, as the top line says it in a few words: a part a setting (the device, the
    /// lines, how, the trigger), left out from the last when the line has no room; and the whole as it is read out.
    /// What is not known yet (no device open) or is none of this device's is not said: with no device chosen, to
    /// choose one is all.
    pub fn capture_summary(&self) -> (Vec<String>, String) {
        let mut quick = self.quick();
        if self.capture.settings.source.trim().is_empty() {
            let choose = tr("start.choose_device", self.lang).to_string();
            return (
                vec![choose.clone()],
                format!("{}: {choose}", tr("rb.summary", self.lang)),
            );
        }
        quick.retain(|q| q.value != "—");
        let parts = quick
            .iter()
            .map(|q| match q.kind {
                QuickKind::Device | QuickKind::How => q.value.clone(),
                _ => format!("{} {}", q.name, q.value),
            })
            .collect();
        let all: Vec<String> = quick.iter().map(|q| format!("{} {}", q.name, q.value)).collect();
        (parts, format!("{}: {}", tr("rb.summary", self.lang), all.join(", ")))
    }

    /// What the start screen says under its "Capture": what a press captures with, or what to do first.
    pub fn start_said(&self) -> String {
        match self.capture_blocked() {
            None => {
                let (with, _) = self.capture_summary();
                fill(tr("start.with", self.lang), &[("what", with.join(" · "))])
            }
            Some(b) => b.text,
        }
    }

    /// Why "Capture" cannot start now (None: it can, `quick_ready`), in words, with the setting to look at: no
    /// device chosen, the device not open (being opened, or why it could not be), or what is wrong with the form
    /// (`CaptureModel::check`). What every "Capture" button says while it is greyed, and what F5 says then.
    pub fn capture_blocked(&self) -> Option<Blocked> {
        use crate::capture::Field as F;
        let lang = self.lang;
        let m = &self.capture;
        let at = |step, text: String| Some(Blocked { step, text });
        if let Some(why) = m.unavailable(lang) {
            return at(QuickKind::Device, why.to_string());
        }
        if m.settings.source.trim().is_empty() {
            return at(QuickKind::Device, tr("start.choose_device", lang).into());
        }
        if !m.device.as_ref().is_some_and(|d| d.source == m.settings.source) {
            let text = match &m.open_error {
                Some(e) => fill(tr("start.not_opened", lang), &[("why", e.clone())]),
                None if m.busy_with(crate::capture::TaskKind::Open) => tr("cap.opening", lang).to_string(),
                None => tr("start.open_device", lang).to_string(),
            };
            return at(QuickKind::Device, text);
        }
        let p = m.check(lang).err()?;
        let step = match p.field {
            F::Device => QuickKind::Device,
            F::Lines | F::Buses => QuickKind::Channels,
            F::Trigger | F::Pretrigger => QuickKind::Trigger,
            _ => QuickKind::How,
        };
        at(step, p.text)
    }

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
            rows: vec![],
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
        let lines = s.main_lines();
        let (on, n) = (lines.iter().filter(|l| l.on).count(), lines.len());
        let mut choices = vec![QuickChoice::new(t("cap.all"), on == n, CaptureCmd::AllLines(true))];
        for k in [8, 4].into_iter().filter(|k| n > *k) {
            let first = lines.iter().enumerate().all(|(i, l)| l.on == (i < k));
            choices.push(QuickChoice::new(
                fill(t("quick.first"), &[("n", k.to_string())]),
                first,
                CaptureCmd::FirstLines(k),
            ));
        }
        choices.push(QuickChoice::new(t("cap.none"), on == 0, CaptureCmd::AllLines(false)));
        let channels = Quick {
            rows: vec![],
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

        // how it is taken: what each way comes to on this device with these channels
        let how = Quick {
            rows: vec![],
            kind: QuickKind::How,
            name: t("quick.how").into(),
            value: value(m.how_text(lang)),
            enabled: open,
            choices: m
                .how_choices(lang)
                .into_iter()
                .map(|c| QuickChoice {
                    detail: c.detail,
                    ..QuickChoice::new(c.text, c.on, CaptureCmd::SetHow(c.how))
                })
                .collect(),
            note: first
                .clone()
                .or_else(|| m.bus_rates(lang).into_iter().find_map(|r| r.short))
                .or_else(|| m.rate_note(lang).map(|n| n.text)),
        };

        // the trigger: at once, or an edge of a line taken; where the device has none, said so
        let soft = form.soft && s.mode == CaptureMode::Stream;
        // (on an analog line: a voltage crossed)
        let on_analog = s.analog.iter().any(|l| l.on) && !form.analog_triggers.is_empty();
        let has = !form.triggers.is_empty() || on_analog || soft;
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
        // every line taken, with each condition the device can wait for on it (↑ ↓ H L); the one set pressed again
        // takes it off
        let marked = |ks: &[String]| -> Vec<String> { ks.iter().filter(|k| edge_mark(k).is_some()).cloned().collect() };
        let (logic, analog) = (marked(&form.triggers), marked(&form.analog_triggers));
        let taken = (s.lines.iter().map(|l| (l, &logic))).chain(s.analog.iter().map(|l| (l, &analog)));
        let mut rows = vec![];
        for (l, kinds) in taken.filter(|(l, kinds)| l.on && !kinds.is_empty()) {
            let choices = kinds
                .iter()
                .map(|k| {
                    let x = Trigger {
                        line: l.id.clone(),
                        kind: k.clone(),
                    };
                    let on = s.trigger.as_ref() == Some(&x);
                    let mut c = QuickChoice::new(
                        edge_mark(k).unwrap_or(k),
                        on,
                        CaptureCmd::SetTrigger((!on).then_some(x)),
                    );
                    c.detail = crate::capture::TrigMark::of_kind(k)
                        .map(|m| format!("{} {}", shown(&l.id), tr(m.text_key(), lang)))
                        .unwrap_or_default();
                    c
                })
                .collect();
            rows.push(QuickRow {
                name: shown(&l.id),
                id: l.id.clone(),
                choices,
            });
        }
        let trigger = Quick {
            rows,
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
        vec![device, channels, how, trigger]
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
