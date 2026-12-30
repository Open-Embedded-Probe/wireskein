//! What is chosen, as one thing: a channel, a bus, an item read, a marker, a range of time, or, with none of them,
//! the recording ([`Subject`]). The command applied last decides ([`Session::subject`]): a screen has one place
//! that shows it and what can be done with it, and its words are here ([`Session::detail`]), the desktop app's and
//! the web's the same.

use crate::Session;
use crate::analysis::Verdict as Sure;
use crate::command::Command;
use crate::lane_info::{ann_label, layer_name, protocol_name, role_line, roles_of, speed_of};
use crate::markers::MarkerId;
use crate::plan::fill;
use crate::search::ItemRef;
use crate::summary::{Level, Summary, Target};
use crate::text::tr;
use crate::time::fmt_freq;
use serde::{Deserialize, Serialize};

/// What is chosen.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Subject {
    /// nothing in it: the recording itself
    #[default]
    Recording,
    /// a channel (its key in the layout)
    Channel(String),
    /// a bus found (its index in the analysis's claims)
    Bus(usize),
    /// an item read (`Session::item`)
    Item(ItemRef),
    Marker(MarkerId),
    /// the range selected (`Session::selection`)
    Range,
}

/// A line of the detail: what, its value.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DetailRow {
    pub label: String,
    pub value: String,
}

/// The thing chosen in words.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Detail {
    pub subject: Subject,
    /// what kind of thing it is ("Bus")
    pub kind: String,
    pub title: String,
    /// how it stands, in a line (a bus: how sure the reading is and why; an item: its status)
    pub state: Option<(Level, String)>,
    pub rows: Vec<DetailRow>,
    /// what else is to be known, a line each (a clock too fast for the rate, a line stopped)
    pub notes: Vec<(Level, String)>,
}

/// What a command chooses by itself (None: see what it changed).
pub(crate) fn chosen_by(c: &Command) -> Option<Subject> {
    use Command as C;
    Some(match c {
        C::Choose(s) => s.clone(),
        C::PickChannels { keys } => keys.last().map(|k| Subject::Channel(k.clone())).unwrap_or_default(),
        C::ShowSummaryTarget(Target::Bus { claim } | Target::Findings { claim }) => Subject::Bus(*claim),
        C::JumpMarker(id)
        | C::MoveMarker { id, .. }
        | C::SnapMarker { id, .. }
        | C::RenameMarker { id, .. }
        | C::SetMarkerNote { id, .. }
        | C::SetMarkerColor { id, .. }
        | C::SetMarkerLine { id, .. }
        | C::HideMarker { id, .. } => Subject::Marker(*id),
        _ => return None,
    })
}

/// What stood before a command, to see what it chose.
pub(crate) struct Before {
    item: Option<ItemRef>,
    selection: Option<(crate::Tick, crate::Tick)>,
    markers: usize,
    generation: Option<u64>,
}

impl Before {
    pub(crate) fn of(s: &Session) -> Before {
        Before {
            item: s.item,
            selection: s.selection,
            markers: s.doc.as_ref().map(|d| d.markers.len()).unwrap_or(0),
            generation: s.doc.as_ref().map(|d| d.generation),
        }
    }
}

impl Session {
    /// The subject after a command done (`by`: what it chooses by itself, `was`: what stood before it).
    pub(crate) fn choose_after(&mut self, by: Option<Subject>, was: Before) {
        let now = Before::of(self);
        if now.generation != was.generation {
            self.chosen = Subject::Recording;
        }
        if let Some(s) = by {
            self.chosen = s;
            return;
        }
        if now.generation == was.generation && now.markers > was.markers {
            if let Some(m) = self.doc.as_ref().and_then(|d| d.markers.iter().max_by_key(|m| m.id.0)) {
                self.chosen = Subject::Marker(m.id);
            }
        } else if now.selection != was.selection && now.selection.is_some_and(|(a, b)| b > a) {
            self.chosen = Subject::Range;
        } else if now.item != was.item
            && let Some(i) = now.item
        {
            self.chosen = Subject::Item(i);
        }
    }

    /// What is chosen, as long as it is there (else the recording).
    pub fn subject(&self) -> Subject {
        let there = match &self.chosen {
            Subject::Recording => true,
            Subject::Channel(k) => self.layout.style(k).is_some(),
            Subject::Bus(i) => self.analysis().is_some_and(|a| *i < a.claims.len()),
            Subject::Item(i) => {
                self.item == Some(*i)
                    && self
                        .analysis()
                        .and_then(|a| a.layer(i.claim, i.layer))
                        .is_some_and(|l| i.row < l.len())
            }
            Subject::Marker(id) => self.doc.as_ref().is_some_and(|d| d.markers.get(*id).is_some()),
            Subject::Range => self.selection.is_some_and(|(a, b)| b > a),
        };
        if there { self.chosen.clone() } else { Subject::Recording }
    }

    /// What is chosen, in words (None: no recording open).
    pub fn detail(&self) -> Option<Detail> {
        let d = self.doc.as_ref()?;
        let lang = self.lang;
        let t = |k: &'static str| tr(k, lang);
        let axis = self.axis();
        let subject = self.subject();
        let row = |label: &str, value: String| DetailRow {
            label: label.into(),
            value,
        };
        let mut out = Detail {
            subject: subject.clone(),
            kind: t(match subject {
                Subject::Recording => "detail.recording",
                Subject::Channel(_) => "detail.channel",
                Subject::Bus(_) => "detail.bus",
                Subject::Item(_) => "detail.item",
                Subject::Marker(_) => "detail.marker",
                Subject::Range => "detail.range",
            })
            .into(),
            title: String::new(),
            state: None,
            rows: vec![],
            notes: vec![],
        };
        let sure = |v: &Sure| -> (Level, String) {
            let (level, about) = match v {
                Sure::Confirmed => (Level::Ok, None),
                Sure::Declared => (Level::Ok, None),
                Sure::Likely => (Level::Warn, Some("detail.likely")),
                Sure::Ambiguous => (Level::Warn, Some("detail.ambiguous")),
                Sure::Named | Sure::Other(_) => (Level::Warn, None),
            };
            let name = t(v.text_key());
            match about {
                Some(k) => (level, format!("{name}{}", t(k))),
                None => (level, name.to_string()),
            }
        };
        match &subject {
            Subject::Recording => {
                out.title = d.title.clone();
                out.rows.push(row(t("ui.length"), axis.duration(d.n_ticks as f64)));
                out.rows.push(row(t("ui.rate"), crate::summary::fmt_rate(d.tick_hz)));
                let n = d.n_own_lines();
                out.rows.push(row(
                    t(if d.analog.is_empty() {
                        "side.channels"
                    } else {
                        "ui.lines"
                    }),
                    if d.analog.is_empty() {
                        n.to_string()
                    } else {
                        format!("{n} + {}", d.analog.len())
                    },
                ));
                out.rows.push(row(t("ui.changes"), d.total_edges.to_string()));
                if let Some(w) = d.wall_ns()
                    && let Some(l) = crate::time::TimeAxis::wall(1.0, w).date_label(0.0)
                {
                    out.rows.push(row(t("detail.taken_at"), l));
                }
                if d.failed() {
                    out.state = Some((Level::Fail, t("doc.lost").into()));
                }
                for l in &d.losses {
                    out.notes
                        .push((Level::Fail, format!("{} {}: {}", t("doc.loss"), l.after_part, l.reason)));
                }
            }
            Subject::Channel(k) => {
                let shown = self.layout.full_name(k, lang);
                out.title = shown.clone();
                if shown != *k && self.layout.made_of(k).is_none() {
                    out.rows.push(row(t("lane.recorded_as"), k.clone()));
                }
                let claims = self.analysis().map(|a| &a.claims[..]).unwrap_or(&[]);
                let mut seen: Vec<String> = vec![];
                for r in self.analysis().map(|a| roles_of(a, k)).unwrap_or_default() {
                    let l = role_line(&r, claims.get(r.claim), Some(d.tick_hz), lang);
                    if !seen.contains(&l) {
                        out.rows
                            .push(row(if seen.is_empty() { t("detail.used_as") } else { "" }, l.clone()));
                        seen.push(l);
                    }
                }
                if seen.is_empty() && !d.analog.iter().any(|a| a.name == *k) && self.analysis().is_some() {
                    out.rows.push(row(t("detail.used_as"), t("detail.no_bus").into()));
                    if let Some(does) = crate::summary::channel_does(self, k) {
                        out.rows.push(row("", does));
                    }
                }
                if let Some(l) = d.lines.iter().find(|l| l.name == *k)
                    && let Some(n) = crate::lane_info::changes_of(l)
                {
                    out.rows.push(row(t("ui.changes"), n.to_string()));
                }
                // its frequency and duty as the measurements last worked them out
                if let Some(tb) = &self.measures.table
                    && let Some((_, _, crate::stats::LineStats::Digital(m))) = tb.lines.iter().find(|(n, _, _)| n == k)
                    && let Some(f) = m.frequency(d.tick_hz)
                {
                    out.rows.push(row(t("m.freq"), fmt_freq(f)));
                    out.rows.push(row(t("m.duty"), format!("{:.1} %", m.duty.mean * 100.0)));
                }
            }
            Subject::Bus(i) => {
                let c = self.analysis()?.claims.get(*i)?;
                out.title = protocol_name(&c.protocol);
                out.state = Some(sure(&c.verdict));
                for (r, l) in crate::lane_info::roles_in_order(c) {
                    out.rows
                        .push(row(&r.to_uppercase(), self.layout.shown_name(l).to_string()));
                }
                if let Some(s) = speed_of(c, Some(d.tick_hz), self.lang) {
                    out.rows.push(row(t("plan.speed"), s));
                }
                if let Some(f) = crate::lane_info::format_text(c, self.lang) {
                    out.rows.push(row(t("bus.format"), f));
                }
                if let Some(m) = c.params["mode"].as_i64() {
                    out.rows.push(row(t("cap.mode"), m.to_string()));
                }
                for (k, p) in c.parts.iter().enumerate() {
                    let names = p.names.join(", ");
                    let what = if p.known {
                        names
                    } else {
                        fill(t("detail.part_perhaps"), &[("names", names)])
                    };
                    let label = if k == 0 { t("detail.parts") } else { "" };
                    out.rows
                        .push(row(label, p.addr.map_or(what.clone(), |a| format!("0x{a:02x} {what}"))));
                }
                for l in &c.layers {
                    let mut name = layer_name(&l.name, lang);
                    if let Some(p) = &l.pin {
                        name += &format!(" {p}");
                    }
                    if out.rows.iter().any(|r| r.label == name) {
                        continue;
                    }
                    out.rows.push(row(&name, l.len().to_string()));
                }
                out.rows.push(row(t("detail.score"), format!("{:.2}", c.score)));
                // not confirmed: why, in words
                if let Some(w) = crate::lane_info::why_unsure(c, lang) {
                    out.notes.push((Level::Warn, w));
                }
                if let Some(o) = crate::lane_info::off_text(c, Some(d.tick_hz), lang) {
                    out.notes.push((Level::Warn, o));
                }
                let k = c.confidence();
                for (n, key, level) in [
                    (k.errors, "summary.errors", Level::Fail),
                    (k.unread, "summary.unread", Level::Warn),
                    (k.restored, "summary.restored", Level::Note),
                ] {
                    if n > 0 {
                        out.notes.push((level, fill(t(key), &[("n", n.to_string())])));
                    }
                }
                // what the reading's quality says of this bus
                if let Some(q) = Summary::of_session(self).quality {
                    let rate = |hz: u64| crate::summary::fmt_rate(hz as f64);
                    for u in q.undersampled.iter().filter(|u| u.bus == *i) {
                        out.notes.push((
                            Level::Warn,
                            fill(
                                t("detail.too_slow"),
                                &[
                                    ("clock", u.clock.clone()),
                                    ("rate", rate(u.rate_hz)),
                                    ("best", rate(u.best_rate_hz)),
                                ],
                            ),
                        ));
                    }
                    for n in q.noisy.iter().filter(|n| n.bus == *i) {
                        out.notes
                            .push((Level::Warn, fill(t("detail.noisy"), &[("line", n.line.clone())])));
                    }
                    for x in q.stopped.iter().filter(|x| x.bus == *i) {
                        out.notes.push((
                            Level::Warn,
                            fill(
                                t("detail.stopped"),
                                &[("line", x.line.clone()), ("time", axis.label(x.tick as f64))],
                            ),
                        ));
                    }
                }
            }
            Subject::Item(it) => {
                let a = self.analysis()?;
                let c = a.claims.get(it.claim)?;
                let l = c.layers.get(it.layer)?;
                let x = l.track.item(it.row);
                out.title = l.track.text(it.row).to_string();
                out.kind = ann_label(c, it.layer, lang);
                use crate::ann::Status as S;
                let (level, key) = match x.status {
                    S::Ok => (Level::Ok, "status.ok"),
                    S::Note => (Level::Note, "status.note"),
                    S::Warn => (Level::Warn, "status.warn"),
                    S::Error => (Level::Fail, "status.error"),
                    S::Unread => (Level::Warn, "status.unread"),
                };
                out.state = Some((level, t(key).into()));
                out.rows.push(row(t("col.time"), axis.label(x.s as f64)));
                if !l.track.instant() {
                    out.rows.push(row(t("col.duration"), axis.duration((x.e - x.s) as f64)));
                }
                let v = l.value(it.row);
                for col in l
                    .columns
                    .iter()
                    .filter(|c| !matches!(c.as_str(), "s" | "e" | "t"))
                    .take(16)
                {
                    let text = crate::list::cell_shown(&v, col, &axis, self.layout.radix, false, 0);
                    if !text.is_empty() {
                        let name = crate::text::field_title(col, lang).unwrap_or(col);
                        out.rows.push(row(name, text));
                    }
                }
            }
            Subject::Marker(id) => {
                let m = d.markers.get(*id)?;
                out.title = m.name.clone();
                let (a, b) = m.range();
                out.rows.push(row(t("col.time"), axis.label(a as f64)));
                if b > a {
                    out.rows.push(row(t("col.duration"), axis.duration((b - a) as f64)));
                }
            }
            Subject::Range => {
                let (a, b) = self.selection?;
                out.title = axis.duration((b - a) as f64);
                out.rows.push(row(t("detail.from"), axis.label(a as f64)));
                out.rows.push(row(t("detail.to"), axis.label(b as f64)));
                out.rows.push(row(t("m.delta"), axis.duration((b - a) as f64)));
                if b > a {
                    out.rows.push(row(t("m.freq"), fmt_freq(d.tick_hz / (b - a) as f64)));
                }
            }
        }
        Some(out)
    }
}
