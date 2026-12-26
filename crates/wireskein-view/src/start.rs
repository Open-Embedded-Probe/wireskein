//! The start screen (docs/tutorial.md §4.1): what a frontend shows where the waveform goes while no recording is
//! open - "New capture" (`Command::NewCapture`, F5), "Open a file" (`app.open`, Ctrl+O), "Try the demo"
//! (`CaptureCmd::Demo`) - and below them the devices connected (each with its channels and fastest rate where
//! known: its listing's facts `channels` and `max_rate_hz`, or the device's caps when it was last opened, kept
//! between runs by the frontend: `CaptureModel::known`; its name in the session's language, `device_label`), the
//! files opened lately (the frontend's: it keeps them) and the presets kept. The devices are listed again every
//! [`crate::capture::RELIST_S`] while it shows ([`crate::capture::CaptureModel::relist`]), so one plugged in shows
//! at once.
//!
//! The model is the frontend's to draw as it likes (egui, the web's Solid); the text is the session's language.

use crate::Session;
use crate::text::tr;
use serde::Serialize;

/// A device in a list: its source, label, channels and fastest rate where known, whether the form has it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DeviceRow {
    pub source: String,
    pub label: String,
    pub channels: Option<usize>,
    pub max_rate_hz: Option<u64>,
    /// "16 channels, up to 200 MS/s" (empty: neither known yet)
    pub detail: String,
    /// the one the capture's form is for (the bar at the top names the same)
    pub chosen: bool,
    /// it is open: its channels and rates are the form's
    pub open: bool,
}

impl DeviceRow {
    /// Its detail with what it is to the form said in words first ("in use"), not by a mark's colour alone.
    pub fn said(&self, lang: crate::Lang) -> String {
        let state = match (self.chosen, self.open) {
            (true, true) => tr("start.in_use", lang),
            (true, false) => tr("start.not_open", lang),
            _ => "",
        };
        let parts: Vec<&str> = [state, &self.detail].into_iter().filter(|t| !t.is_empty()).collect();
        parts.join(" · ")
    }
}

/// The start screen.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct StartView {
    pub devices: Vec<DeviceRow>,
    /// a listing is running
    pub listing: bool,
    /// the kinds that could not look, with why
    pub failures: Vec<(String, String)>,
    pub recent: Vec<String>,
    pub presets: Vec<String>,
    /// why nothing can be captured here (no kind of device known); the demo too then
    pub unavailable: Option<String>,
}

/// A device's name in a list, in the session's language (the drivers name theirs in English: `Found::label`): the
/// demo's, an OEP probe's and a sigrok device's made from their facts with the text tables' words (`dev.*`); any
/// other's as its driver gives it.
pub fn device_label(f: &wireskein_capture::Found, lang: crate::Lang) -> String {
    let fact = |k: &str| f.facts.get(k).and_then(|v| v.as_str()).map(str::to_string);
    let kind = f.source.split(':').next().unwrap_or_default();
    let fill = crate::plan::fill;
    let got = match kind {
        "demo" => match fact("model").as_deref() {
            Some("demo buses") => Some(tr("dev.demo_buses", lang).to_string()),
            Some("demo counter") => Some(tr("dev.demo_counter", lang).to_string()),
            Some("demo analog") => Some(tr("dev.demo_analog", lang).to_string()),
            _ => None,
        },
        "oep" => fact("unit_id").map(|unit| {
            let product = fact("product")
                .map(|p| fill(tr("dev.paren", lang), &[("what", p)]))
                .unwrap_or_default();
            fill(tr("dev.oep", lang), &[("unit", unit), ("product", product)])
        }),
        "sigrok" => match (fact("model"), f.facts.get("channels").and_then(|v| v.as_array())) {
            (Some(model), Some(ch)) => {
                let serial = fact("serial").map(|s| format!(" [{s}]")).unwrap_or_default();
                Some(fill(
                    tr("dev.sigrok", lang),
                    &[
                        ("model", model),
                        ("serial", serial),
                        ("n", ch.len().to_string()),
                        ("cli", fact("sigrok_cli").unwrap_or_default()),
                    ],
                ))
            }
            _ => None,
        },
        _ => None,
    };
    got.unwrap_or_else(|| f.label.clone())
}

/// The devices seen, as a list shows them; the one open by an address the listing does not give (typed, with
/// options) as well, by that address, so the device in use is always in the list.
pub fn device_rows(s: &Session) -> Vec<DeviceRow> {
    let m = &s.capture;
    let lang = s.lang;
    let set = m.settings.source.as_str();
    let open = m.device.as_ref().map(|d| d.source.as_str()).filter(|d| *d == set);
    let typed = open
        .filter(|o| m.devices.iter().all(|f| f.source != *o))
        .map(|o| wireskein_capture::Found {
            source: o.into(),
            label: o.into(),
            facts: Default::default(),
        });
    m.devices
        .iter()
        .chain(&typed)
        .map(|f| {
            let known = m.known.get(&f.source);
            let channels = f
                .facts
                .get("channels")
                .and_then(|v| v.as_u64().map(|n| n as usize).or(v.as_array().map(|a| a.len())))
                .or(known.map(|k| k.channels));
            let max_rate_hz = f
                .facts
                .get("max_rate_hz")
                .and_then(|v| v.as_u64())
                .or(known.and_then(|k| k.max_rate_hz));
            let mut parts = vec![];
            if let Some(n) = channels {
                parts.push(crate::plan::fill(tr("start.channels", lang), &[("n", n.to_string())]));
            }
            if let Some(r) = max_rate_hz {
                parts.push(crate::plan::fill(
                    tr("start.up_to", lang),
                    &[("rate", crate::summary::fmt_rate(r as f64))],
                ));
            }
            DeviceRow {
                source: f.source.clone(),
                label: device_label(f, lang),
                channels,
                max_rate_hz,
                detail: parts.join(crate::text::tr("list.sep", lang)),
                chosen: set == f.source,
                open: open == Some(f.source.as_str()),
            }
        })
        .collect()
}

/// The start screen of a session, with the files the frontend opened lately.
pub fn start_view(s: &Session, recent: &[String]) -> StartView {
    let m = &s.capture;
    StartView {
        devices: device_rows(s),
        listing: m.busy_with(crate::capture::TaskKind::List),
        failures: m.failures.clone(),
        recent: recent.to_vec(),
        presets: m.presets.iter().map(|p| p.name.clone()).collect(),
        unavailable: m.unavailable(s.lang).map(String::from),
    }
}

/// The capture's settings in four steps (docs/tutorial.md §4.2) as one document a frontend draws (the web's
/// panel; the automation API): the devices, what to measure and the rate each bus wants (▲ where it is short),
/// the form the device's caps give, the pass conditions, the first problem (Start stays off until it is put
/// right), the capture running. Every change goes back as a `CaptureCmd`.
pub fn setup_view(s: &Session) -> serde_json::Value {
    use crate::capture::{RunState, TaskKind};
    use serde_json::json;
    let lang = s.lang;
    let m = &s.capture;
    let st = &m.settings;
    let f = m.form(lang);
    let rates = m.bus_rates(lang);
    let taken = crate::plan::taken(st);
    let buses: Vec<serde_json::Value> = st
        .buses
        .iter()
        .enumerate()
        .map(|(i, b)| {
            let r = rates.iter().find(|r| r.bus == i);
            let pins: Vec<serde_json::Value> = crate::plan::roles_of(&b.protocol)
                .iter()
                .map(|role| {
                    // its name, and the names it may be given instead (a UART's TX / RX: SetBusName)
                    json!({"role": role.name, "name": crate::plan::base_name(st, i, &role.name),
                           "names": crate::plan::name_choices(&b.protocol, &role.name),
                           "line": b.pin(&role.name), "optional": role.optional})
                })
                .collect();
            json!({
                "protocol": b.protocol, "speed": b.speed, "clocked": crate::plan::clocked(&b.protocol),
                "label": b.label(&st.lines), "pins": pins,
                "want_hz": r.map(|r| r.want_hz), "least_hz": r.map(|r| r.least_hz),
                "want": r.map(|r| crate::plan::fill(tr("plan.wants", lang),
                    &[("want", crate::summary::fmt_rate(r.want_hz))])),
                "short": r.and_then(|r| r.short.clone()),
            })
        })
        .collect();
    let lines: Vec<serde_json::Value> = st
        .lines
        .iter()
        .map(|l| {
            let t = taken.iter().find(|(id, _, _)| *id == l.id);
            json!({"id": l.id, "name": l.name, "on": l.on, "bus": t.map(|t| t.1), "role": t.map(|t| t.2.clone())})
        })
        .collect();
    let progress = m.progress().map(|p| {
        let state = match &p.state {
            RunState::Queued => tr("cap.state_queued", lang).to_string(),
            RunState::Running => tr("cap.state_running", lang).to_string(),
            RunState::Done { lost: 0 } => tr("cap.state_done", lang).to_string(),
            RunState::Done { lost } => format!("{} ({} {lost})", tr("cap.state_done", lang), tr("cap.losses", lang)),
            RunState::Failed(e) => format!("{}: {e}", tr("cap.state_failed", lang)),
        };
        json!({"state": state, "fraction": p.fraction, "bytes": p.bytes, "elapsed_s": p.elapsed_s,
               "failed": matches!(p.state, RunState::Failed(_)), "advice": m.loss_advice(lang)})
    });
    let thresholds = match &f.thresholds {
        wireskein_capture::driver::Thresholds::Fixed => json!(null),
        wireskein_capture::driver::Thresholds::Steps(v) => json!({"steps": v}),
        wireskein_capture::driver::Thresholds::Range { min, max, step } => {
            json!({"min": min, "max": max, "step": step})
        }
    };
    let problem = f
        .problem
        .as_ref()
        .or(m.refused.as_ref())
        .map(|p| json!({"field": p.field, "text": p.text}));
    json!({
        "unavailable": m.unavailable(lang),
        "shown": m.shown,
        "devices": device_rows(s),
        "listing": m.busy_with(TaskKind::List),
        "opening": m.busy_with(TaskKind::Open),
        "open_error": m.open_error,
        "failures": m.failures,
        "source": st.source,
        "device": m.device.as_ref().is_some_and(|d| d.source == st.source),
        "protocols": crate::protocols::protocols().iter()
            .map(|p| json!({"name": p.name, "clocked": crate::plan::clocked(&p.name)}))
            .collect::<Vec<_>>(),
        "buses": buses,
        "lines": lines,
        "analog": st.analog,
        // the optional part in a line (None: nothing given)
        "given": crate::plan::given(st, lang),
        "rate_hz": st.rate_hz,
        "rate_auto": st.rate_auto,
        "want_hz": crate::plan::wanted_rate(st),
        "rates": f.rates,
        "rate_free": f.rate_free,
        "rate_max": f.rate_max,
        "rate_note": m.rate_note(lang),
        "how": st.how,
        "hows": m.how_choices(lang),
        "ended": m.ended_note(lang),
        "max_samples": f.max_samples,
        "pretrigger": f.pretrigger.then_some(st.pretrigger),
        "modes": f.modes.iter().map(|x| json!({"mode": x, "name": tr(x.text_key(), lang)})).collect::<Vec<_>>(),
        "mode": st.mode,
        "length": st.length,
        "triggers": f.triggers,
        "analog_triggers": f.analog_triggers,
        "trigger": st.trigger,
        "trigger_volts": st.trigger_volts,
        "thresholds": thresholds,
        "threshold_v": st.threshold_v,
        "conditions": st.conditions,
        "condition_names": crate::plan::Conditions::KEYS.iter()
            .map(|k| json!({"key": k, "name": tr(crate::plan::Conditions::text_key(k), lang)}))
            .collect::<Vec<_>>(),
        "problem": problem,
        "can_start": f.problem.is_none() && !m.capturing(),
        "capturing": m.capturing(),
        "progress": progress,
        "presets": m.presets.iter().map(|p| p.name.clone()).collect::<Vec<_>>(),
        "last": m.last.is_some(),
    })
}
