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
        Verdict::Ambiguous => 2,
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
    let mut s = format!("{} {}", protocol_name(&c.protocol), layer_name(name, lang));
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
pub fn roles_text(c: &Claim) -> String {
    c.roles
        .iter()
        .map(|(r, n)| {
            if r.eq_ignore_ascii_case(n.trim()) {
                r.to_uppercase()
            } else {
                format!("{} = {n}", r.to_uppercase())
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The annotation lanes' labels in `lang` (`ann_label`; the reference's own from its analysis: `ref_analysis`).
pub fn label_lanes(lanes: &mut [Lane], a: Option<&Analysis>, ref_analysis: Option<&Analysis>, lang: Lang) {
    for l in lanes {
        let (an, claim, layer) = match l.kind {
            // (an I2C bus's bits)
            LaneKind::Bits { .. } => {
                l.label = layer_name("bits", lang);
                continue;
            }
            LaneKind::Ann { claim, layer } => {
                // a row of several layers is called by the bus ("I2C", "SPI MOSI")
                let c = a.and_then(|a| a.claims.get(claim));
                if let Some((c, m)) = c.and_then(|c| Some((c, crate::rows::merge_at(c, layer)?))) {
                    l.label = crate::rows::merged_label(c, m);
                    continue;
                }
                (a, claim, layer)
            }
            LaneKind::RefAnn { claim, layer } => (ref_analysis, claim, layer),
            _ => continue,
        };
        if let Some(c) = an.and_then(|a| a.claims.get(claim)) {
            l.label = ann_label(c, layer, lang);
        }
    }
}

/// A bus's speed as its claim tells it: a UART's baud (to four significant digits), else the rate its clock ran at (`Claim::clock_rate`: an SPI
/// clock's, an I2C SCL's, at the recording's tick rate `tick_hz`); None when it tells none.
pub fn speed_of(c: &Claim, tick_hz: Option<f64>) -> Option<String> {
    if let Some(b) = c.params["baud"].as_f64().filter(|b| *b > 0.0) {
        // four significant digits, as a clock's rate is said: the estimate from the edges is a few ppm off the
        // rate set ("115202"), and every usual rate is whole at four (115200, 57600, 921600, 31250)
        let unit = 10f64.powf((b.log10().floor() - 3.0).max(0.0));
        return Some(format!("{} baud", (b / unit).round() * unit));
    }
    c.clock_rate(tick_hz).map(crate::time::fmt_speed)
}

/// A reading of a line as the tip writes it: "I2C SCL · 100 kHz — confirmed".
pub fn role_line(r: &LineRole, c: Option<&Claim>, tick_hz: Option<f64>, lang: Lang) -> String {
    let mut s = format!("{} {}", protocol_name(&r.protocol), r.role.to_uppercase());
    if let Some(sp) = c.and_then(|c| speed_of(c, tick_hz)) {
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
pub fn layer_tip(c: &Claim, layer: usize, tick_hz: Option<f64>, lang: Lang) -> Option<String> {
    let l = c.layers.get(layer)?;
    let speed = speed_of(c, tick_hz).map(|s| format!(" · {s}")).unwrap_or_default();
    let mut out = vec![format!(
        "{} ({}){speed} — {}",
        protocol_name(&c.protocol),
        roles_text(c),
        tr(c.verdict.text_key(), lang)
    )];
    let pin = l.pin.as_deref().map(|p| format!(" {p}")).unwrap_or_default();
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
                let tip = layer_tip(c, layer, Some(doc.tick_hz), self.lang)?;
                // a row of several layers: what it shows at a zoom
                Some(match crate::rows::merge_at(c, layer) {
                    Some(m) => {
                        let key = match m.of {
                            crate::rows::Of::I2c => "lane.i2c_row",
                            crate::rows::Of::Spi => "lane.spi_row",
                            crate::rows::Of::Text => "lane.uart_row",
                        };
                        format!("{tip}\n{}", tr(key, self.lang))
                    }
                    None => tip,
                })
            }
            LaneKind::Bits { claim } => {
                let c = self.analysis()?.claims.get(claim)?;
                let n = c.reads.as_ref()?.t.len();
                let mut out = vec![format!(
                    "{}: {}",
                    layer_name("bits", self.lang),
                    crate::plan::fill(tr("lane.items", self.lang), &[("n", n.to_string())])
                )];
                out.extend(layer_about("bits", self.lang).map(String::from));
                out.push(tr("lane.bits_room", self.lang).to_string());
                Some(out.join("\n"))
            }
            LaneKind::RefAnn { claim, layer } => {
                let r = self.reference.as_ref()?;
                layer_tip(
                    self.reference_analysis()?.claims.get(claim)?,
                    layer,
                    Some(r.doc.tick_hz),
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
            LaneKind::RefAnn { claim, layer } => (self.reference_analysis(), claim, layer),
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
        let shown = self.layout.shown_name(key);
        let mut out = vec![if shown != key {
            format!("{shown} ({}: {key})", t("lane.recorded_as"))
        } else {
            shown.to_string()
        }];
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
            out.push(
                t(if self.analysis().is_some() {
                    "lane.no_bus"
                } else {
                    "lane.not_analysed"
                })
                .into(),
            );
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
            crate::analysis::from_document(&doc, 0, &["D7".into()]).claims.remove(0)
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
        let row = crate::results::bus_row(0, &c, Some(1e6), Lang::En);
        assert!(row.tip.starts_with("D7 · 57600 baud\nlikely: All 80"), "{}", row.tip);
        assert!(layer_tip(&c, 0, Some(1e6), Lang::En).unwrap().contains("0.85"));
        let sure = crate::results::bus_row(0, &claim("confirmed", 0.99, 0.4), Some(1e6), Lang::En);
        assert_eq!(sure.tip, sure.lines);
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
