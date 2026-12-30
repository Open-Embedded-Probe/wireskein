//! What the screen says of a lane besides its waves: the roles the analysis gave a channel's line beside its name
//! ("D1 (I2C SCL)", "SCL (I2C)"), an annotation lane's name in words ("I2C transactions", "UART バイト") and what a
//! pointer held over a lane's name shows (`Session::lane_tip`): a channel's summary (what it is used for, the
//! bus's speed, its changes, its measured frequency), what a layer's items are. A frontend draws them as they are.
//!
//! A channel's tag: the protocol and the role of the strongest reading of its line (by verdict, then score),
//! the role left out when the channel's name is already it ("SCL" read as I2C's scl); "?" after a reading only
//! likely, "??" after one weaker (ambiguous); "+N" for the N other readings of the line (another bus, another
//! role), which the tip lists. Roles are the analysis's names as they are, in capitals.

use crate::analysis::{Analysis, Claim, Verdict};
use crate::layout::{Lane, LaneKind};
use crate::text::{Lang, tr};
use serde_json::Value;
use std::collections::HashMap;
use wireskein_analysis::findings;

/// A reading of a line: a claim's protocol and the role the line plays in it.
#[derive(Clone, Debug, PartialEq)]
pub struct LineRole {
    pub claim: usize,
    pub protocol: String,
    pub role: String,
    pub verdict: Verdict,
    pub score: f64,
}

/// How strong a verdict is, strongest 0.
fn strength(v: &Verdict) -> u8 {
    match v {
        Verdict::Confirmed | Verdict::Declared => 0,
        Verdict::Likely => 1,
        Verdict::Ambiguous | Verdict::Named => 2,
        Verdict::Other(_) => 3,
    }
}

/// The readings of line `line` (its name in the recording), strongest first (verdict, then score).
pub fn roles_of(a: &Analysis, line: &str) -> Vec<LineRole> {
    let mut v: Vec<LineRole> = a
        .claims
        .iter()
        .enumerate()
        .flat_map(|(ci, c)| {
            c.roles.iter().filter(|(_, l)| l == line).map(move |(r, _)| LineRole {
                claim: ci,
                protocol: c.protocol.clone(),
                role: r.clone(),
                verdict: c.verdict.clone(),
                score: c.score,
            })
        })
        .collect();
    v.sort_by(|a, b| {
        strength(&a.verdict)
            .cmp(&strength(&b.verdict))
            .then(b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal))
    });
    v
}

/// A protocol's name as the screen writes it ("I2C", "1-Wire").
pub fn protocol_name(p: &str) -> String {
    match p {
        "onewire" => "1-Wire".into(),
        "ps2" => "PS/2".into(),
        "sync_unknown" => "Clocked".into(),
        "dshot" => "DShot".into(),
        "parallel" => "Parallel".into(),
        "lcd8080" => "LCD 8080".into(),
        "sht1x" => "SHT1x".into(),
        "caliper" => "Caliper".into(),
        "microwire" => "Microwire".into(),
        "wiegand" => "Wiegand".into(),
        "joybus" => "Joybus".into(),
        "hub75" => "HUB75".into(),
        "ssi" => "SSI".into(),
        "i3c" => "I3C".into(),
        "spdif" => "S/PDIF".into(),
        x => x.replace('_', " ").to_uppercase(),
    }
}

/// The mark after a reading's tag: none when sure, "?" when likely, "??" when weaker.
fn mark(v: &Verdict) -> &'static str {
    match strength(v) {
        0 => "",
        1 => "?",
        _ => "??",
    }
}

/// A channel's tag beside its name ("(I2C SCL)", "(SPI CLK +1)", "(UART DATA?)"; empty when no reading took the
/// line): `name` is the name shown (its role left out when it already says it).
pub fn tag(roles: &[LineRole], name: &str) -> String {
    let Some(first) = roles.first() else {
        return String::new();
    };
    let mut t = format!("({}", protocol_name(&first.protocol));
    if !name.trim().eq_ignore_ascii_case(&first.role) {
        t += " ";
        t += &first.role.to_uppercase();
    }
    t += mark(&first.verdict);
    let mut others: Vec<(&str, &str)> = vec![];
    for r in &roles[1..] {
        let k = (r.protocol.as_str(), r.role.as_str());
        if k != (first.protocol.as_str(), first.role.as_str()) && !others.contains(&k) {
            others.push(k);
        }
    }
    if !others.is_empty() {
        t += &format!(" +{}", others.len());
    }
    t.push(')');
    t
}

/// An annotation layer's name in words ("transactions", "バイト"; a name no table holds as it is).
pub fn layer_name(layer: &str, lang: Lang) -> String {
    let k = format!("layer.{layer}");
    let t = tr(&k, lang);
    if t == k { layer.to_string() } else { t.to_string() }
}

/// What a layer's items are (None: a layer no table explains).
pub fn layer_about(layer: &str, lang: Lang) -> Option<&'static str> {
    crate::text::find(&format!("layer_about.{layer}"), lang)
}

/// An annotation lane's label: the protocol and the layer in words ("I2C transactions"), the data line its items
/// are of after it where another layer of the name is of another line ("SPI words MOSI": `Layer::pin`).
pub fn ann_label(c: &Claim, layer: usize, lang: Lang) -> String {
    let l = c.layers.get(layer);
    let name = l.map(|l| l.name.as_str()).unwrap_or("");
    let (bus, name_said) = (protocol_name(&c.protocol), layer_name(name, lang));
    // (a part whose name begins with its bus's: "SPI NOR flash")
    let mut s = match name_said.strip_prefix(&bus) {
        Some(rest) if rest.starts_with(' ') => name_said,
        _ => format!("{bus} {name_said}"),
    };
    let pin = l.and_then(|l| l.pin.as_deref());
    if let Some(p) = pin.filter(|_| c.layers.iter().any(|o| o.name == name && o.pin.as_deref() != pin)) {
        s += " ";
        s += p;
    }
    s
}

/// A claim's roles in the order its protocol names them (an SPI's clock first, its select last), those it does not
/// name after.
pub fn roles_in_order(c: &Claim) -> Vec<(&str, &str)> {
    let order: Vec<String> = crate::plan::roles_of(&c.protocol).into_iter().map(|r| r.name).collect();
    let mut v: Vec<(&str, &str)> = c.roles.iter().map(|(r, l)| (r.as_str(), l.as_str())).collect();
    v.sort_by_key(|(r, _)| order.iter().position(|o| o == r).unwrap_or(usize::MAX));
    v
}

/// A claim's roles as a tip writes them: "SCL = D0, SDA = D1", a role whose line is called by it alone ("SCL").
pub fn roles_text(c: &Claim, layout: &crate::layout::Layout) -> String {
    c.roles
        .iter()
        .map(|(r, n)| {
            let n = layout.made_of(n).unwrap_or(n);
            if r.eq_ignore_ascii_case(n.trim()) {
                r.to_uppercase()
            } else {
                format!("{} = {n}", r.to_uppercase())
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The select of an SPI target whose bus has others, each with its own: their rows are told apart by it.
fn select_of<'a>(c: &'a Claim, all: &[Claim]) -> Option<&'a str> {
    fn of<'c>(c: &'c Claim, r: &str) -> Option<&'c str> {
        c.roles.iter().find(|x| x.0 == r).map(|x| x.1.as_str())
    }
    let (clk, cs) = (of(c, "clk")?, of(c, "cs")?);
    let beside =
        |o: &Claim| o.protocol == c.protocol && of(o, "clk") == Some(clk) && of(o, "cs").is_some_and(|x| x != cs);
    all.iter().any(beside).then_some(cs)
}

/// The annotation lanes' labels in `lang` (`ann_label`; the reference's own from its analysis: `ref_analysis`), a bus's
/// first with the speed its ends are set to (`set_speed`; `hz`: the recording's tick rate and the reference's).
pub fn label_lanes(
    lanes: &mut [Lane],
    a: Option<&Analysis>,
    ref_analysis: Option<&Analysis>,
    hz: (Option<f64>, Option<f64>),
    layout: &crate::layout::Layout,
    lang: Lang,
) {
    // the rows of each bus: one alone is called by the bus
    let bus = |k: &LaneKind| match *k {
        LaneKind::Ann { claim, .. } => Some((false, claim)),
        LaneKind::RefAnn { claim, .. } => Some((true, claim)),
        _ => None,
    };
    let mut rows = std::collections::HashMap::new();
    for b in lanes.iter().filter_map(|l| bus(&l.kind)) {
        *rows.entry(b).or_insert(0usize) += 1;
    }
    for l in lanes {
        let alone = bus(&l.kind).is_some_and(|b| rows[&b] == 1);
        let (an, claim, layer) = match l.kind {
            LaneKind::Ann { claim, layer } => (a, claim, layer),
            LaneKind::RefAnn { claim, layer, .. } => (ref_analysis, claim, layer),
            _ => continue,
        };
        let Some(c) = an.and_then(|a| a.claims.get(claim)) else {
            continue;
        };
        let (merge, hz) = match l.kind {
            LaneKind::Ann { .. } => (crate::rows::merge_at(c, layer), hz.0),
            _ => (None, hz.1),
        };
        // a row of several layers is called by the bus ("I2C", "SPI MOSI")
        l.label = match merge {
            Some(m) => crate::rows::merged_label(c, m),
            None if alone => protocol_name(&c.protocol),
            None => ann_label(c, layer, lang),
        };
        // (a row of one of its lines: that line by the name it is shown by)
        if let Some(pin) = c.layers.get(layer).and_then(|x| x.pin.as_deref())
            && let Some(own) = l.label.strip_suffix(pin).filter(|x| x.ends_with(' '))
        {
            l.label = format!("{own}{}", layout.shown_name(pin));
        }
        // ("SPI MOSI · CS_SD", the other target's beside it "SPI MOSI · CS_BME")
        if let Some(cs) = an.and_then(|a| select_of(c, &a.claims)) {
            l.tag = format!("· {}", layout.shown_name(cs));
        }
        // ("UART 108300", "CAN 500k"; "CAN frames · 500k" with another row of it below)
        if let Some(mut s) = set_speed(c, hz).filter(|_| l.head) {
            if let Some(f) = format_text(c, lang) {
                s = format!("{s} {f}");
            }
            l.tag = if l.label == protocol_name(&c.protocol) {
                s
            } else {
                format!("· {s}")
            };
        }
    }
}

/// The entries of the lines in no bus that move (`other_lines`), by the line's name: thousands of lines are not
/// searched for one by one.
pub fn moving_lines(a: &Analysis) -> HashMap<&str, &Value> {
    (a.other_lines.iter().rev())
        .filter(|d| d["does"] != "still")
        .filter_map(|d| Some((d["line"].as_str()?, d)))
        .collect()
}

/// What a line in no bus does (one of `moving_lines`), short enough to stand where a bus's tag would: "(echo)",
/// "(servo)". None: nothing that a word tells (it changes so often).
pub fn does_tag(d: &Value, lang: Lang) -> Option<String> {
    let key = match d["does"].as_str()? {
        "clock" if d["duty_range"].is_array() => "does_tag.pwm",
        "servo" => "does_tag.servo",
        "ppm" => "does_tag.ppm",
        "clock" => "does_tag.clock",
        "ultrasonic" if d["part"] == "trigger" => "does_tag.trigger",
        "ultrasonic" => "does_tag.echo",
        "contact" => "does_tag.contact",
        "asked" => "does_tag.asked",
        "latch" => "does_tag.latch",
        "dimmer" if d["part"] == "zero" => "does_tag.zero",
        "dimmer" => "does_tag.gate",
        "enable" => "does_tag.enable",
        "flow" => "does_tag.flow",
        "digits" if d["part"] == "digit" => "does_tag.digit",
        "digits" => "does_tag.segment",
        "bridge" => "does_tag.bridge",
        "halls" => "does_tag.halls",
        "steps" if d["part"] == "dir" => "does_tag.dir",
        "steps" => "does_tag.step",
        "counter" => return Some(format!("({} {})", tr("does_tag.bit", lang), d["bit"])),
        "keys" if d["part"] == "row" => "does_tag.key_row",
        "keys" => "does_tag.key_column",
        "tones" if d["notes"].is_array() => "does_tag.notes",
        "tones" => "does_tag.tones",
        "pdm" if d["part"] == "clock" => "does_tag.pdm_clock",
        "pdm" => "does_tag.pdm",
        "phases" => "does_tag.phases",
        "encoder" => "does_tag.encoder",
        "radio_clock" => "does_tag.radio_clock",
        "bursts" if wireskein_analysis::other_lines::as_a_remote(d) => "does_tag.remote",
        _ => return None,
    };
    Some(format!("({})", tr(key, lang)))
}

/// The lanes of the digital lines made of voltages: right under the voltage as a part of it ("└ digital"), elsewhere
/// with its name ("CS digital"); one given a name keeps it. A line in no bus is tagged with what it does (`does_tag`).
pub fn label_made(lanes: &mut [Lane], doc: &crate::Document, layout: &crate::layout::Layout, lang: Lang) {
    label_made_by(lanes, false, doc, layout, &layout.derived, lang);
}

/// The same of the reference's lanes, whose digital lines are made by `Reference::derived_own`'s choice of `main`'s
/// definitions or its own.
pub fn label_made_ref(lanes: &mut [Lane], r: &crate::compare::Reference, main: &crate::layout::Layout, lang: Lang) {
    label_made_by(lanes, true, &r.doc, &r.layout, r.derived(main), lang);
}

fn label_made_by(
    lanes: &mut [Lane],
    reference: bool,
    doc: &crate::Document,
    layout: &crate::layout::Layout,
    defs: &[crate::derived::Derived],
    lang: Lang,
) {
    let moving = doc.analysis.as_ref().map(moving_lines).unwrap_or_default();
    // (the voltage whose lane, or whose digital line's, is the last above)
    let mut above: Option<&str> = None;
    for l in lanes {
        match (&l.kind, reference) {
            (&LaneKind::Analog(i), false) | (&LaneKind::RefAnalog { line: i, .. }, true) => {
                above = doc.analog.get(i).map(|a| a.name.as_str());
            }
            (&LaneKind::Digital(i), false) | (&LaneKind::RefDigital { line: i, .. }, true) => {
                let Some(key) = doc.lines.get(i).map(|x| x.name.as_str()) else {
                    continue;
                };
                let from = layout.made_by(key, defs);
                if let Some(from) = from {
                    l.label = if Some(from) == above {
                        tr("lane.digital_sub", lang).to_string()
                    } else {
                        crate::layout::digital_of(layout.shown_name(from), lang)
                    };
                }
                above = from;
                if l.tag.is_empty()
                    && let Some(t) = moving.get(key).and_then(|d| does_tag(d, lang))
                {
                    l.tag = t;
                }
            }
            // (a bus's rows are under the line it is read from)
            (LaneKind::Ann { .. } | LaneKind::RefAnn { .. }, _) => {}
            _ => above = None,
        }
    }
}

/// A rate to four significant digits, as a clock's is said: the estimate from the edges is a few ppm off the rate set
/// ("115202"), and every usual rate is whole at four (115200, 57600, 921600, 31250).
fn four_digits(f: f64) -> f64 {
    let unit = 10f64.powf((f.log10().floor() - 3.0).max(0.0));
    (f / unit).round() * unit
}

/// A UART's rate as it is said: one people use where the measured one is a thousandth from it at the most (four digits
/// alone made 9600 "9599"), else to four digits.
fn baud(f: f64) -> f64 {
    let near = |u: &u32| (f / f64::from(*u) - 1.0).abs() <= 1e-3;
    let known = findings::USUAL_BAUDS
        .iter()
        .chain(&findings::OWN_BAUDS)
        .find(|u| near(u));
    known.map_or_else(|| four_digits(f), |&u| f64::from(u))
}

/// A bit rate as people say a CAN's: "500k", "33.33k", "1M".
fn bit_rate(f: f64) -> String {
    let s = crate::time::fmt_speed(f);
    s.trim_end_matches("Hz").replace(' ', "")
}

/// A claim's parameter that is a rate.
fn rate_param(c: &Claim, key: &str) -> Option<f64> {
    c.params[key].as_f64().filter(|b| b.is_finite() && *b > 0.0)
}

/// The sample rates audio runs at.
const USUAL_FS: [f64; 13] = [
    8e3, 11.025e3, 12e3, 16e3, 22.05e3, 24e3, 32e3, 44.1e3, 48e3, 88.2e3, 96e3, 176.4e3, 192e3,
];

/// An I2S (or TDM) bus's sample rate in Hz: its frames' own (the middle of the first ones' spacings, at `tick_hz`), the
/// usual one where it is within what clocks and the recording's ticks differ by.
fn sample_rate(c: &Claim, tick_hz: Option<f64>) -> Option<f64> {
    if c.protocol != "i2s" {
        return None;
    }
    let hz = tick_hz.filter(|h| h.is_finite() && *h > 0.0)?;
    let frames = c.layers.first()?.track.items();
    let mut gaps: Vec<i64> = frames[..frames.len().min(65)]
        .windows(2)
        .map(|w| w[1].s - w[0].s)
        .filter(|&g| g > 0)
        .collect();
    gaps.sort_unstable();
    let gap = *gaps.get(gaps.len() / 2)? as f64;
    let fs = hz / gap;
    // (half a percent, or a tick of the frame's)
    let within = f64::max(1.0 / gap, 0.005);
    let near = |u: &&f64| (fs / **u - 1.0).abs() <= within;
    Some(USUAL_FS.iter().find(near).copied().unwrap_or(fs))
}

/// A bus's speed as its claim tells it: a UART's baud, a CAN's bit rate (with its data phase's where it has another),
/// an I2S's sample rate with its bit clock's, else the rate its clock ran at (`Claim::clock_rate`: an SPI clock's, an
/// I2C SCL's, at the recording's tick rate `tick_hz`); None when it tells none. In Japanese bits a second are bps, a UART's too, as its documents write them.
pub fn speed_of(c: &Claim, tick_hz: Option<f64>, lang: Lang) -> Option<String> {
    let (uart, bits) = match lang {
        Lang::Ja => ("bps", "bps"),
        _ => ("baud", "bit/s"),
    };
    if let Some(b) = rate_param(c, "baud") {
        return Some(format!("{} {uart}", bauds(c).unwrap_or_else(|| baud(b).to_string())));
    }
    if let Some(b) = rate_param(c, "bitrate") {
        let said = |f: f64| crate::time::fmt_speed(f).replace("Hz", bits);
        return Some(match rate_param(c, "data_bitrate") {
            Some(d) => format!("{} / {}", said(b), said(d)),
            None => said(b),
        });
    }
    let clock = c.clock_rate(tick_hz).map(crate::time::fmt_speed);
    match sample_rate(c, tick_hz).map(|f| format!("fs {}", crate::time::fmt_speed(f))) {
        Some(fs) => Some(match clock {
            Some(b) => format!("{fs} / BCLK {b}"),
            None => fs,
        }),
        None => clock,
    }
}

/// The speeds of a line that changes its own, in the order they come: "74880 → 115200" (a boot ROM's, then the
/// program's), the first three of more.
fn bauds(c: &Claim) -> Option<String> {
    let all: Vec<f64> = c.params["bauds"]
        .as_array()?
        .iter()
        .filter_map(|b| b.as_f64())
        .collect();
    let mut said: Vec<String> = all.iter().take(3).map(|b| baud(*b).to_string()).collect();
    if all.len() > 3 {
        said.push("\u{2026}".into());
    }
    (said.len() > 1).then(|| said.join(" → "))
}

/// The speed that stands beside a bus's name on its row: the one both its ends must be set to alike, or they do not
/// understand each other ("108300", "500k", "500k/2M"), an I2S's sample rate ("48k"). Not a clock's, which its own
/// line tells whoever listens (`speed_of`, on the chip and in the tip), nor one a standard fixes (DMX512's, 1-Wire's).
/// A UART's off a usual one says from which and how far: "108300 (115200 −6 %)"; one that changes on the way says each
/// ("74880 → 115200").
pub fn set_speed(c: &Claim, tick_hz: Option<f64>) -> Option<String> {
    match c.protocol.as_str() {
        "uart" if c.params["bauds"].is_array() => bauds(c),
        "uart" | "lin" => {
            let s = baud(rate_param(c, "baud")?).to_string();
            Some(match off_usual(c, tick_hz) {
                Some((usual, off)) => {
                    let sign = if off < 0.0 { "−" } else { "+" };
                    format!("{s} ({usual} {sign}{:.0} %)", off.abs())
                }
                None => s,
            })
        }
        "can" => {
            let b = bit_rate(rate_param(c, "bitrate")?);
            Some(match rate_param(c, "data_bitrate") {
                Some(d) => format!("{b}/{}", bit_rate(d)),
                None => b,
            })
        }
        "i2s" => sample_rate(c, tick_hz).map(bit_rate),
        _ => None,
    }
}

/// A UART's characters by its parameters, where they are not of 8 data bits without a parity: "7E1", "9N1"; and whose
/// zeros are short pulses: "IrDA", "8E1 KNX".
pub fn uart_format(params: &Value) -> Option<String> {
    let parity = match params["parity"].as_str() {
        Some("even") => 'E',
        Some("odd") => 'O',
        _ => 'N',
    };
    // a character: a start bit, the data, the parity, a stop bit
    let data = params["L"].as_u64()?.checked_sub(if parity == 'N' { 2 } else { 3 })?;
    let bits = ((data, parity) != (8, 'N')).then(|| format!("{data}{parity}1"));
    let pulses = match params["pulses"].as_str() {
        Some("irda") => Some("IrDA".to_string()),
        Some("knx") => Some("KNX".to_string()),
        _ => None,
    };
    let all: Vec<String> = bits.into_iter().chain(pulses).collect();
    (!all.is_empty()).then(|| all.join(" "))
}

/// How an I2S bus's samples lie in its frames, where it is not the I2S way (the first bit a clock after WS's change):
/// "left-justified", "right-justified", "TDM8" (eight slots a frame); a UART's characters where they are not of 8 data
/// bits without a parity: "7E1". Both ends must be set to it alike, as to the speed.
pub fn format_text(c: &Claim, lang: Lang) -> Option<String> {
    if c.protocol == "uart" {
        return uart_format(&c.params);
    }
    if c.protocol != "i2s" {
        return None;
    }
    Some(match c.params["format"].as_str()? {
        "left" => tr("bus.left", lang).into(),
        "right" => tr("bus.right", lang).into(),
        "tdm" => format!("TDM{}", c.params["slots_per_frame"].as_u64()?),
        _ => return None,
    })
}

/// A bus's speed and, where it has one to tell, its samples' format, each after " · ".
pub(crate) fn speed_and_format(c: &Claim, tick_hz: Option<f64>, lang: Lang) -> String {
    [speed_of(c, tick_hz, lang), format_text(c, lang)]
        .into_iter()
        .flatten()
        .map(|s| format!(" · {s}"))
        .collect()
}

/// A UART's rate near a usual one but off it: that one, and by how many % (negative: slower). A sender on a clock that
/// is not what its firmware thinks reads well here, at the rate measured, and wrong or not at all where it is sent.
/// None where the rate is not measured finely enough to say so: a character of nine bits, each end a sample or so off.
pub fn off_usual(c: &Claim, tick_hz: Option<f64>) -> Option<(u32, f64)> {
    off_usual_of(&c.protocol, &c.params, tick_hz?)
}

/// `off_usual` of a bus by its protocol and settings (a document's, a summary's).
pub fn off_usual_of(protocol: &str, params: &Value, tick_hz: f64) -> Option<(u32, f64)> {
    if protocol != "uart" {
        return None;
    }
    wireskein_analysis::findings::off_usual(params["baud"].as_f64()?, tick_hz)
}

/// `off_usual` in words: "6.0 % slower than 115200".
pub fn off_text(c: &Claim, tick_hz: Option<f64>, lang: Lang) -> Option<String> {
    let (usual, off) = off_usual(c, tick_hz)?;
    Some(off_words(usual, off, lang))
}

/// A rate `off` % from the usual one, in words.
pub fn off_words(usual: u32, off: f64, lang: Lang) -> String {
    let k = if off < 0.0 { "results.slower" } else { "results.faster" };
    crate::plan::fill(
        tr(k, lang),
        &[("usual", usual.to_string()), ("off", format!("{:.1}", off.abs()))],
    )
}

/// A reading of a line as the tip writes it: "I2C SCL · 100 kHz — confirmed".
pub fn role_line(r: &LineRole, c: Option<&Claim>, tick_hz: Option<f64>, lang: Lang) -> String {
    let mut s = format!("{} {}", protocol_name(&r.protocol), r.role.to_uppercase());
    if let Some(sp) = c.and_then(|c| speed_of(c, tick_hz, lang)) {
        s += " · ";
        s += &sp;
    }
    s += " — ";
    s += tr(r.verdict.text_key(), lang);
    s
}

/// Why a reading is not confirmed, in plain words, from what its document tells (its `score` and `margin`, its
/// `reading`'s frames): which of the two the engine's rule (`wireskein_core::verdict`) found short, what did hold,
/// and what makes it sure. None for a reading confirmed or given by hand.
pub fn why_unsure(c: &Claim, lang: Lang) -> Option<String> {
    if matches!(c.verdict, Verdict::Confirmed | Verdict::Declared) {
        return None;
    }
    let t = |k: &'static str| tr(k, lang);
    if c.verdict == Verdict::Named {
        return Some(t("unsure.named").into());
    }
    let fill = crate::plan::fill;
    let mut out = vec![];
    // the frames it cut and those that read, where the document counts them
    let n = |k: &str| c.reading.get(k).and_then(|v| v.as_u64());
    if let (Some(fit), Some(framed)) = (n("fit"), n("framed"))
        && framed > 0
    {
        let k = if fit == framed {
            "unsure.frames_all"
        } else {
            "unsure.frames_some"
        };
        out.push(fill(t(k), &[("fit", fit.to_string()), ("n", framed.to_string())]));
    }
    // which bar it is under: the score's or the margin's (the engine's own rule asked with the other at its best)
    let short_score = wireskein_core::verdict(c.score, 1.0, false) != "confirmed";
    let short_margin = c
        .margin
        .is_some_and(|m| wireskein_core::verdict(1.0, m, false) != "confirmed");
    if short_score {
        out.push(fill(t("unsure.score"), &[("score", format!("{:.2}", c.score))]));
    }
    if short_margin {
        out.push(t("unsure.margin").to_string());
    }
    out.push(t("unsure.do").to_string());
    // (sentences one after another: a space between them where the language's sentences are set apart by one)
    let sep = if t("unsure.do").ends_with('。') { "" } else { " " };
    Some(out.join(sep))
}

/// What a pointer over an annotation lane's name shows: the bus, how sure the reading is, what the layer's items
/// are and how many.
pub fn layer_tip(
    c: &Claim,
    layer: usize,
    tick_hz: Option<f64>,
    layout: &crate::layout::Layout,
    lang: Lang,
) -> Option<String> {
    let l = c.layers.get(layer)?;
    let speed = speed_and_format(c, tick_hz, lang);
    let mut out = vec![format!(
        "{} ({}){speed} — {}",
        protocol_name(&c.protocol),
        roles_text(c, layout),
        tr(c.verdict.text_key(), lang)
    )];
    let pin = l
        .pin
        .as_deref()
        .map(|p| format!(" {}", layout.made_of(p).unwrap_or(p)))
        .unwrap_or_default();
    out.push(format!(
        "{}{pin}: {}",
        layer_name(&l.name, lang),
        crate::plan::fill(tr("lane.items", lang), &[("n", l.len().to_string())])
    ));
    if let Some(a) = layer_about(&l.name, lang) {
        out.push(a.to_string());
    }
    if let Some(w) = why_unsure(c, lang) {
        out.push(w);
    }
    Some(out.join("\n"))
}

/// A line's changes over the whole part, once its summary is built (None before).
pub(crate) fn changes_of(l: &crate::document::DLine) -> Option<u64> {
    let lod = l.lod();
    (lod.built_until >= lod.n_ticks && !lod.levels.is_empty()).then(|| lod.estimate(0, lod.n_ticks))
}

impl crate::Session {
    /// What a pointer held over a lane's name shows (None: nothing more than its name): a channel's summary
    /// (`channel_tip`), an annotation layer's (`layer_tip`).
    pub fn lane_tip(&self, kind: &LaneKind) -> Option<String> {
        let doc = self.doc.as_ref()?;
        match *kind {
            LaneKind::Digital(i) => self.channel_tip(&doc.lines.get(i)?.name),
            LaneKind::Analog(i) => self.channel_tip(&doc.analog.get(i)?.name),
            LaneKind::Ann { claim, layer } => {
                let c = self.analysis()?.claims.get(claim)?;
                let tip = layer_tip(c, layer, Some(doc.tick_hz), &self.layout, self.lang)?;
                // a row of several layers: what it shows at a zoom
                Some(match crate::rows::merge_at(c, layer) {
                    Some(m) => {
                        let key = match m.of {
                            crate::rows::Of::I2c => "lane.i2c_row",
                            crate::rows::Of::Spi => "lane.spi_row",
                            crate::rows::Of::Text => "lane.uart_row",
                            crate::rows::Of::Leds => "lane.led_row",
                            crate::rows::Of::Words => "lane.word_row",
                        };
                        format!("{tip}\n{}", tr(key, self.lang))
                    }
                    None => tip,
                })
            }
            LaneKind::RefAnn { of, claim, layer } => {
                let r = self.other(of)?;
                layer_tip(
                    r.doc.analysis.as_ref()?.claims.get(claim)?,
                    layer,
                    Some(r.doc.tick_hz),
                    &self.layout,
                    self.lang,
                )
            }
            _ => None,
        }
    }

    /// What a pointer held over an item of an annotation lane shows: the item as its text says it, the layer it is
    /// of, its start and end on the time base and its status.
    pub fn item_tip(&self, kind: &LaneKind, row: usize) -> Option<String> {
        let (what, t0, t1, st) = self.lane_item(kind, row)?;
        let (a, claim, layer) = match *kind {
            LaneKind::Ann { claim, layer } => (self.analysis(), claim, layer),
            LaneKind::RefAnn { of, claim, layer } => {
                let a = self.other(of).and_then(|r| r.doc.analysis.as_ref());
                (a, claim, layer)
            }
            _ => return None,
        };
        let axis = self.axis();
        let status = match st {
            crate::ann::Status::Ok => "status.ok",
            crate::ann::Status::Note => "status.note",
            crate::ann::Status::Warn => "status.warn",
            crate::ann::Status::Error => "status.error",
            crate::ann::Status::Unread => "status.unread",
        };
        let mut s = what;
        let c = a.and_then(|a| a.claims.get(claim));
        if let Some(c) = c {
            s += &format!("  ({})", ann_label(c, layer, self.lang));
        }
        // an event at an instant: its time alone (its end is the next tick, no length of its own)
        let instant = c.and_then(|c| c.layers.get(layer)).is_some_and(|l| l.track.instant());
        let when = if instant {
            axis.label(t0)
        } else {
            format!("{} – {}", axis.label(t0), axis.label(t1))
        };
        s += &format!("\n{when} · {}", tr(status, self.lang));
        Some(s)
    }

    /// A channel's summary, as much as is known of it: its name (and the recording's, when renamed), what the
    /// analysis read on it (each reading's protocol, role, the bus's speed and how sure it is), its changes over
    /// the part, and its frequency and duty as the measurements table last worked them out.
    pub fn channel_tip(&self, key: &str) -> Option<String> {
        let doc = self.doc.as_ref()?;
        let lang = self.lang;
        let t = |k: &'static str| tr(k, lang);
        let shown = self.layout.full_name(key, lang);
        let mut out = vec![if shown != key && self.layout.made_of(key).is_none() {
            format!("{shown} ({}: {key})", t("lane.recorded_as"))
        } else {
            shown
        }];
        // a line made from an analog one: from which, at what levels
        if let Some(d) = self.layout.derived.iter().find(|d| d.name == key) {
            let unit = doc.analog.iter().find(|a| a.name == d.from).map_or("", |a| &a.unit);
            let v = |x: f64| format!("{x} {unit}").trim_end().to_string();
            let level = if d.low == d.high {
                v(d.high)
            } else {
                crate::plan::fill(t("lane.made_two"), &[("high", v(d.high)), ("low", v(d.low))])
            };
            let from = self.layout.shown_name(&d.from).to_string();
            out.push(crate::plan::fill(
                t("lane.made_from"),
                &[("from", from), ("level", level)],
            ));
        }
        let analog = doc.analog.iter().find(|a| a.name == key);
        if let Some(a) = analog {
            out.push(if a.unit.is_empty() {
                t("lane.analog").to_string()
            } else {
                format!("{} ({})", t("lane.analog"), a.unit)
            });
        }
        let roles = self.analysis().map(|a| roles_of(a, key)).unwrap_or_default();
        if roles.is_empty() && analog.is_none() {
            let none = t(if self.analysis().is_some() {
                "lane.no_bus"
            } else {
                "lane.not_analysed"
            });
            out.push(match crate::summary::channel_does(self, key) {
                Some(does) => format!("{none} ({does})"),
                None => none.into(),
            });
        }
        let claims = self.analysis().map(|a| &a.claims[..]).unwrap_or(&[]);
        let mut seen: Vec<(usize, &str)> = vec![];
        for r in &roles {
            if seen.contains(&(r.claim, r.role.as_str())) {
                continue;
            }
            seen.push((r.claim, r.role.as_str()));
            out.push(role_line(r, claims.get(r.claim), Some(doc.tick_hz), lang));
        }
        if let Some(l) = doc.lines.iter().find(|l| l.name == key)
            && let Some(n) = changes_of(l)
        {
            out.push(crate::plan::fill(t("lane.changes"), &[("n", n.to_string())]));
        }
        // its frequency and duty, as the measurements last worked them out (over the range they were of)
        if let Some(tb) = &self.measures.table
            && let Some((_, _, crate::stats::LineStats::Digital(d))) = tb.lines.iter().find(|(n, _, _)| n == key)
            && let Some(f) = d.frequency(doc.tick_hz)
        {
            out.push(crate::plan::fill(
                t("lane.measured"),
                &[
                    ("freq", crate::time::fmt_freq(f)),
                    ("duty", format!("{:.1}", d.duty.mean * 100.0)),
                ],
            ));
        }
        Some(out.join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A reading not confirmed says which bar it is under and what held; one confirmed says nothing.
    #[test]
    fn a_reading_not_confirmed_says_why() {
        let claim = |verdict: &str, score: f64, margin: f64| {
            let doc = serde_json::json!({"parts": [{"part": 0, "claims": [{
                "protocol": "uart", "verdict": verdict, "score": score, "margin": margin,
                "roles": {"data": "D7"}, "params": {"baud": 57600.0},
                "reading": {"fit": 80, "framed": 80},
                "layers": {"bytes": [{"s": 0, "e": 9, "value": 79}]}
            }]}]});
            crate::analysis::from_document(doc.clone(), 0, &["D7".into()])
                .claims
                .remove(0)
        };
        assert_eq!(why_unsure(&claim("confirmed", 0.99, 0.4), Lang::En), None);
        // the demo's old D7 (`OK` again and again): every frame read, the score under its bar, the margin wide
        let w = why_unsure(&claim("likely", 0.8, 0.5), Lang::En).unwrap();
        assert!(w.starts_with("All 80 of its frames read."), "{w}");
        assert!(w.contains("0.80 of 1") && w.contains("0.85"), "{w}");
        assert!(!w.contains("Another reading"), "{w}");
        assert!(w.ends_with("(Add a bus)."), "{w}");
        // a close rival: the margin is what is short
        let w = why_unsure(&claim("likely", 0.95, 0.08), Lang::En).unwrap();
        assert!(w.contains("Another reading") && !w.contains("of 1;"), "{w}");
        let ja = why_unsure(&claim("likely", 0.8, 0.5), Lang::Ja).unwrap();
        assert!(
            ja.contains("80 件はすべて") && ja.contains("0.80") && ja.contains("バスを足す"),
            "{ja}"
        );
        // the bus's chip and its layer's tip carry it
        let c = claim("likely", 0.8, 0.5);
        let row = crate::results::bus_row(0, &c, Some(1e6), &Default::default(), Lang::En);
        assert!(row.tip.starts_with("D7 · 57600 baud\nlikely: All 80"), "{}", row.tip);
        assert!(
            layer_tip(&c, 0, Some(1e6), &Default::default(), Lang::En)
                .unwrap()
                .contains("0.85")
        );
        let sure = crate::results::bus_row(
            0,
            &claim("confirmed", 0.99, 0.4),
            Some(1e6),
            &Default::default(),
            Lang::En,
        );
        assert_eq!(sure.tip, sure.lines);
    }

    /// Beside a bus's name stands the speed both its ends are set to, and how far a UART's is off a usual one; a
    /// clock's, or one a standard fixes, does not.
    #[test]
    fn a_bus_says_the_speed_its_ends_are_set_to() {
        let claim = |p: &str, role: &str, params: serde_json::Value| {
            let doc = serde_json::json!({"parts": [{"part": 0, "claims": [{
                "protocol": p, "verdict": "confirmed", "score": 1.0, "margin": 0.5, "roles": {role: "A"},
                "params": params, "layers": {"frames": [{"s": 0, "e": 9}], "bytes": [{"s": 0, "e": 9, "value": 79}]}
            }]}]});
            crate::analysis::from_document(doc.clone(), 0, &["A".into()])
                .claims
                .remove(0)
        };
        let uart = |baud: f64| claim("uart", "data", serde_json::json!({"baud": baud}));
        let said = |c: &Claim, hz: f64| set_speed(c, Some(hz));
        assert_eq!(said(&uart(115202.4), 20e6).as_deref(), Some("115200"));
        assert_eq!(said(&uart(108288.0), 20e6).as_deref(), Some("108300 (115200 −6 %)"));
        assert_eq!(said(&uart(117647.0), 20e6).as_deref(), Some("117600 (115200 +2 %)"));
        let both = serde_json::json!({"baud": 74877.0, "bauds": [74877.0, 115199.0]});
        let both = claim("uart", "data", both);
        assert_eq!(said(&both, 20e6).as_deref(), Some("74880 → 115200"));
        assert_eq!(speed_of(&both, None, Lang::En).as_deref(), Some("74880 → 115200 baud"));
        assert_eq!(speed_of(&both, None, Lang::Ja).as_deref(), Some("74880 → 115200 bps"));
        assert_eq!(said(&uart(107000.0), 20e6).as_deref(), Some("107000 (115200 −7 %)"));
        // rates of their own, and one within what clocks differ by
        for (b, s) in [
            (74880.0, "74880"),
            (31250.0, "31250"),
            (116500.0, "116500"),
            (100300.0, "100300"),
            (105000.0, "105000"),
            (9598.75, "9600"),
            (9570.0, "9570"),
        ] {
            assert_eq!(said(&uart(b), 20e6).as_deref(), Some(s));
        }
        // four samples a bit: a character's ends are too coarse to say so
        assert_eq!(said(&uart(111111.0), 444444.0).as_deref(), Some("111100"));
        assert_eq!(
            off_text(&uart(108288.0), Some(20e6), Lang::Ja).as_deref(),
            Some("115200 より 6.0 % 遅い")
        );
        let row = crate::results::bus_row(0, &uart(108288.0), Some(20e6), &Default::default(), Lang::En);
        assert_eq!(
            (row.level, row.warn.as_deref()),
            (crate::summary::Level::Warn, Some("6.0 % slower than 115200"))
        );
        assert!(row.chip().starts_with("UART 108300 baud · "), "{}", row.chip());
        let can = claim("can", "data", serde_json::json!({"bitrate": 499993.0}));
        assert_eq!(said(&can, 20e6).as_deref(), Some("500k"));
        assert_eq!(speed_of(&can, Some(20e6), Lang::En).as_deref(), Some("500 kbit/s"));
        assert_eq!(speed_of(&can, Some(20e6), Lang::Ja).as_deref(), Some("500 kbps"));
        let fd = claim(
            "can",
            "data",
            serde_json::json!({"bitrate": 500e3, "data_bitrate": 2e6}),
        );
        assert_eq!(said(&fd, 20e6).as_deref(), Some("500k/2M"));
        assert_eq!(
            speed_of(&fd, Some(20e6), Lang::En).as_deref(),
            Some("500 kbit/s / 2 Mbit/s")
        );
        // an I2S's sample rate from its frames: 1000 ticks apart at 48 MHz, one of them late; one of its own
        let i2s = |gap: i64, hz: f64| {
            let frames: Vec<_> = (0..20)
                .map(|k| serde_json::json!({"s": k * gap + if k == 7 { gap / 3 } else { 0 }, "left": k, "right": -k}))
                .collect();
            let doc = serde_json::json!({"parts": [{"part": 0, "claims": [{
                "protocol": "i2s", "verdict": "confirmed", "score": 1.0, "margin": 0.5, "roles": {"bck": "A"},
                "params": {"format": "i2s", "clock_hz": 64.0 * hz / gap as f64}, "layers": {"frames": frames}
            }]}]});
            crate::analysis::from_document(doc.clone(), 0, &["A".into()])
                .claims
                .remove(0)
        };
        assert_eq!(said(&i2s(1000, 48e6), 48e6).as_deref(), Some("48k"));
        assert_eq!(said(&i2s(454, 20e6), 20e6).as_deref(), Some("44.1k"));
        assert_eq!(said(&i2s(1000, 20e6), 20e6).as_deref(), Some("20k"));
        let both = speed_of(&i2s(1000, 48e6), Some(48e6), Lang::En).unwrap();
        assert!(both.starts_with("fs 48 kHz / BCLK 3.07"), "{both}");
        // how its samples lie in the frames, where not the I2S way
        let mut c = i2s(1000, 48e6);
        assert_eq!(format_text(&c, Lang::En), None);
        c.params["format"] = "left".into();
        let row = crate::results::bus_row(0, &c, Some(48e6), &Default::default(), Lang::En);
        assert!(row.lines.ends_with(" · left-justified"), "{}", row.lines);
        c.params["format"] = "tdm".into();
        c.params["slots_per_frame"] = 8.into();
        assert_eq!(format_text(&c, Lang::Ja).as_deref(), Some("TDM8"));
        // a UART's characters, where not 8N1
        for (params, want) in [
            (serde_json::json!({"baud": 9600.0, "L": 10}), None),
            (serde_json::json!({"baud": 9600.0}), None),
            (
                serde_json::json!({"baud": 9600.0, "L": 10, "parity": "even", "data_bits": 7}),
                Some("7E1"),
            ),
            (
                serde_json::json!({"baud": 9600.0, "L": 11, "parity": "odd", "data_bits": 8}),
                Some("8O1"),
            ),
            (serde_json::json!({"baud": 9600.0, "L": 11}), Some("9N1")),
        ] {
            assert_eq!(format_text(&claim("uart", "data", params), Lang::Ja).as_deref(), want);
        }
        for (p, params) in [
            ("dmx512", serde_json::json!({"baud": 250e3})),
            ("swd", serde_json::json!({"clock_hz": 1e6})),
        ] {
            assert_eq!(said(&claim(p, "data", params), 20e6), None);
        }
    }

    fn role(p: &str, r: &str, v: Verdict, score: f64) -> LineRole {
        LineRole {
            claim: 0,
            protocol: p.into(),
            role: r.into(),
            verdict: v,
            score,
        }
    }

    #[test]
    fn a_tag_says_the_strongest_reading_its_doubt_and_the_others() {
        assert_eq!(tag(&[], "D1"), "");
        assert_eq!(tag(&[role("i2c", "scl", Verdict::Confirmed, 1.0)], "D1"), "(I2C SCL)");
        // the role left out when the name says it
        assert_eq!(tag(&[role("i2c", "scl", Verdict::Confirmed, 1.0)], "SCL"), "(I2C)");
        assert_eq!(tag(&[role("uart", "data", Verdict::Likely, 0.5)], "RX"), "(UART DATA?)");
        assert_eq!(
            tag(&[role("uart", "data", Verdict::Ambiguous, 0.2)], "D7"),
            "(UART DATA??)"
        );
        assert_eq!(
            tag(&[role("uart", "data", Verdict::Declared, 0.0)], "D7"),
            "(UART DATA)"
        );
        // two SPI buses on one clock (one a CS): the same reading once; another bus's role counted
        let two = [
            role("spi", "clk", Verdict::Confirmed, 0.9),
            role("spi", "clk", Verdict::Confirmed, 0.8),
            role("uart", "data", Verdict::Ambiguous, 0.1),
        ];
        assert_eq!(tag(&two, "D3"), "(SPI CLK +1)");
        assert_eq!(protocol_name("onewire"), "1-Wire");
        assert_eq!(protocol_name("usb_pd"), "USB PD");
    }

    #[test]
    fn targets_of_one_spi_bus_are_told_apart_by_their_selects() {
        let spi = |clk: &str, cs: Option<&str>| {
            let mut roles = serde_json::json!({"clk": clk, "mosi": "MOSI"});
            if let Some(cs) = cs {
                roles["cs"] = cs.into();
            }
            serde_json::json!({"protocol": "spi", "verdict": "confirmed", "score": 1.0, "roles": roles, "layers": {}})
        };
        let doc = serde_json::json!({"parts": [{"part": 0, "claims": [
            spi("CLK", Some("CS_SD")), spi("CLK", Some("CS_BME")), spi("SCK2", Some("CS2")), spi("SCK3", None)]}]});
        let lines = ["CLK", "MOSI", "CS_SD", "CS_BME", "SCK2", "CS2", "SCK3"].map(String::from);
        let all = crate::analysis::from_document(doc.clone(), 0, &lines).claims;
        assert_eq!(
            all.iter().map(|c| select_of(c, &all)).collect::<Vec<_>>(),
            [Some("CS_SD"), Some("CS_BME"), None, None]
        );
    }

    #[test]
    fn a_line_in_no_bus_is_tagged_with_what_it_does() {
        let a = Analysis {
            other_lines: vec![
                serde_json::json!({"line": "D0", "does": "ultrasonic", "part": "echo", "with": "D1", "count": 3}),
                serde_json::json!({"line": "D1", "does": "ultrasonic", "part": "trigger", "with": "D0", "count": 3}),
                serde_json::json!({"line": "D2", "does": "contact", "presses": 3}),
                serde_json::json!({"line": "D3", "does": "bursts", "freq_hz": 38_000.0}),
                serde_json::json!({"line": "D4", "does": "bursts", "freq_hz": 1_000.0}),
                serde_json::json!({"line": "D5", "does": "still", "level": 0}),
                serde_json::json!({"line": "D7", "does": "clock", "duty_range": [0.1, 0.9]}),
                serde_json::json!({"line": "D8", "does": "tones", "freq_hz": [262.0, 330.0], "notes": ["C4", "E4"]}),
                serde_json::json!({"line": "D9", "does": "pdm", "part": "data", "with": "D10", "channels": 1}),
            ],
            claims: vec![],
            origin: crate::analysis::Origin::Decode,
            error: None,
            relations: vec![],
            findings: vec![],
            tables: vec![],
            segments: None,
            segment: None,
        };
        let moving = moving_lines(&a);
        let tag_of = |line: &str, lang| moving.get(line).and_then(|d| does_tag(d, lang));
        assert_eq!(tag_of("D0", Lang::En).as_deref(), Some("(echo)"));
        assert_eq!(tag_of("D1", Lang::Ja).as_deref(), Some("(トリガー)"));
        assert_eq!(tag_of("D2", Lang::En).as_deref(), Some("(button)"));
        assert_eq!(tag_of("D3", Lang::En).as_deref(), Some("(infrared?)"));
        assert_eq!(tag_of("D7", Lang::En).as_deref(), Some("(PWM)"));
        assert_eq!(tag_of("D8", Lang::Ja).as_deref(), Some("(メロディ)"));
        assert_eq!(tag_of("D9", Lang::En).as_deref(), Some("(PDM microphone)"));
        for none in ["D4", "D5", "D6"] {
            assert_eq!(tag_of(none, Lang::En), None);
        }
    }

    #[test]
    fn a_speed_in_four_digits_at_most() {
        use crate::time::fmt_speed;
        assert_eq!(fmt_speed(100e3), "100 kHz");
        assert_eq!(fmt_speed(99_960.0), "99.96 kHz");
        assert_eq!(fmt_speed(1e6), "1 MHz");
        assert_eq!(fmt_speed(12.5e6), "12.5 MHz");
        assert_eq!(fmt_speed(400_123.0), "400.1 kHz");
        assert_eq!(fmt_speed(50.0), "50 Hz");
        assert_eq!(fmt_speed(f64::NAN), "–");
    }

    #[test]
    fn layer_names_in_words_in_both_languages() {
        assert_eq!(layer_name("transactions", Lang::En), "transactions");
        assert_eq!(layer_name("bytes", Lang::Ja), "バイト");
        assert_eq!(layer_name("blocks", Lang::En), "bit time");
        assert_eq!(layer_name("no_such", Lang::Ja), "no_such");
        for l in crate::analysis::FRAMING_LAYERS {
            assert!(
                layer_about(l, Lang::En).is_some() && layer_about(l, Lang::Ja).is_some(),
                "{l}"
            );
        }
    }
}
