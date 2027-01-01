//! The buses as a table (docs/design.md §6): a row a bus the analysis found (its protocol, its lines by role, its
//! speed, what it read, how sure the reading is, its settings, whether its annotations are on the waveform), then a
//! row each thing said by hand that the analysis reads with (the hints: "it is this", "not this", "these are one
//! bus"). The row chosen is the session's (`Subject::Bus`); what is done with a bus (shown in the list, as text,
//! corrected, refused) is by the commands there already are, named in [`BusRow::tools`].

use crate::Session;
use crate::detail::Subject;
use crate::hints::Hint;
use crate::lane_info::{protocol_name, roles_in_order, speed_of};
use crate::summary::Level;
use crate::text::{Lang, tr};
use serde::Serialize;

/// A column of the table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BusCol {
    Protocol,
    Lines,
    Speed,
    Count,
    Verdict,
    Settings,
    Shown,
}

impl BusCol {
    pub const ALL: [BusCol; 7] = [
        BusCol::Protocol,
        BusCol::Lines,
        BusCol::Speed,
        BusCol::Count,
        BusCol::Verdict,
        BusCol::Settings,
        BusCol::Shown,
    ];
    pub fn text_key(self) -> &'static str {
        match self {
            BusCol::Protocol => "bt.protocol",
            BusCol::Lines => "bt.lines",
            BusCol::Speed => "plan.speed",
            BusCol::Count => "bt.count",
            BusCol::Verdict => "bt.verdict",
            BusCol::Settings => "bt.settings",
            BusCol::Shown => "ui.on_wave",
        }
    }
}

/// Where a row is from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BusFrom {
    /// a bus found: its index in the analysis's claims
    Claim(usize),
    /// said by hand: its index in the session's hints
    Hint(usize),
}

/// What can be done with a row, as a frontend's buttons beside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BusTool {
    /// its items in the results list
    InList,
    /// what it carries as text (a terminal)
    AsText,
    /// its lines named by their roles
    NameLines,
    /// its lines made a group
    AsGroup,
    /// its settings corrected by hand
    Correct,
    /// "not this bus": read again without this reading
    NotThis,
    /// its lines are one bus
    OneBus,
    /// a hint let go
    Remove,
}

impl BusTool {
    pub const ALL: [BusTool; 8] = [
        BusTool::InList,
        BusTool::AsText,
        BusTool::NameLines,
        BusTool::AsGroup,
        BusTool::Correct,
        BusTool::NotThis,
        BusTool::OneBus,
        BusTool::Remove,
    ];
    pub fn text_key(self) -> &'static str {
        match self {
            BusTool::InList => "detail.in_list",
            BusTool::AsText => "ui.terminal",
            BusTool::NameLines => "results.name_lines",
            BusTool::AsGroup => "ui.as_group",
            BusTool::Correct => "detail.fix",
            BusTool::NotThis => "detail.not_this",
            BusTool::OneBus => "ui.one_bus",
            BusTool::Remove => "ui.remove",
        }
    }
}

/// A row of the table.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct BusRow {
    pub from: BusFrom,
    /// the one chosen (`Subject::Bus`)
    pub chosen: bool,
    pub level: Level,
    /// "SPI"; a hint: what it says ("Not I2C")
    pub protocol: String,
    /// its lines by role, in the protocol's order: ("CLK", "D4")
    pub roles: Vec<(String, String)>,
    /// "7.69 MHz", "115200 baud"; empty: not told
    pub speed: String,
    /// what it read: "20 transfers"; empty for a hint
    pub count: String,
    /// how sure: "confirmed", "likely"; a hint: "given by hand"
    pub verdict: String,
    /// what is to be looked at: errors, stretches not read (None: nothing)
    pub warn: Option<String>,
    /// its settings in a line ("mode 0 · 8 bits"; empty: none told)
    pub settings: String,
    /// its annotations are on the waveform (None: a hint has none)
    pub shown: Option<bool>,
    pub tools: Vec<BusTool>,
}

/// The table.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct BusTable {
    pub cols: Vec<(BusCol, String)>,
    pub rows: Vec<BusRow>,
    /// in place of the rows, why there are none (being analyzed, none found, nothing open)
    pub note: Option<String>,
    /// what can be done with a row, in words (a frontend's buttons beside it)
    pub tool_names: Vec<(BusTool, String)>,
}

/// Params that are the speed's, and those of how the reading came about: not settings of the bus.
const NOT_SETTINGS: [&str; 19] = [
    "baud",
    "bauds",
    "bitrate",
    "data_bitrate",
    "freq_hz",
    "clock_hz",
    "bit_s",
    "L",
    "pulses",
    "clean",
    "direction",
    "external",
    "rate_given",
    "split_ns",
    "cpol",
    "cpha",
    "e",
    "score",
    "blocks",
];

/// A claim's settings in a line, in words: how its characters and words are made and what they are read at; what is as
/// usual (a line that idles high, a chip select that is active low) is not told.
fn settings_text(params: &serde_json::Value, lang: Lang) -> String {
    let Some(m) = params.as_object() else {
        return String::new();
    };
    let t = |k: &'static str| tr(k, lang).to_string();
    let n = |k: &str| m.get(k).and_then(|x| x.as_f64());
    let mut v = vec![];
    if m.contains_key("L") {
        v.push(crate::lane_info::uart_format(params).unwrap_or_else(|| "8N1".into()));
    }
    let mode = n("mode").or_else(|| Some(n("cpol")? * 2.0 + n("cpha")?));
    if let Some(x) = mode {
        v.push(t("set.mode").replace("{}", &x.to_string()));
    }
    for (k, x) in m {
        if NOT_SETTINGS.contains(&k.as_str()) || k == "mode" {
            continue;
        }
        let word = match (k.as_str(), x.as_str(), x.as_f64()) {
            // (the mode says the edge)
            ("sample_edge", ..) if mode.is_some() => continue,
            // (a character's frame has it: 8E1)
            ("parity", p, _) if p == Some("none") || m.contains_key("L") => continue,
            ("idle" | "en_active", _, Some(1.0)) | ("cs_active" | "deglitch", _, Some(0.0)) => continue,
            ("sample_edge", Some("rise"), _) => Some(t("set.rise")),
            ("sample_edge", Some("fall"), _) => Some(t("set.fall")),
            ("bit_order", Some("msb"), _) => Some(t("set.msb")),
            ("bit_order", Some("lsb"), _) => Some(t("set.lsb")),
            ("idle", _, Some(0.0)) => Some(t("set.inverted")),
            ("cs_active", _, Some(1.0)) => Some(t("set.cs_high")),
            ("en_active", _, Some(0.0)) => Some(t("set.en_low")),
            ("word_bits" | "data_bits" | "bits", _, Some(b)) => Some(t("set.bits").replace("{}", &b.to_string())),
            ("slot_bits", _, Some(b)) => Some(t("set.slot").replace("{}", &b.to_string())),
            ("addr_bits", _, Some(b)) => Some(t("set.addr").replace("{}", &b.to_string())),
            _ => None,
        };
        if let Some(w) = word {
            v.push(w);
            continue;
        }
        let text = match x {
            serde_json::Value::Bool(b) => b.to_string(),
            serde_json::Value::Number(n) => n.to_string(),
            serde_json::Value::String(s) if s.chars().count() <= 24 => s.clone(),
            _ => continue,
        };
        v.push(match crate::text::field_title(k, lang) {
            Some(title) => format!("{title} {text}"),
            None => format!("{k} {text}"),
        });
    }
    v.join(" · ")
}

impl Session {
    /// The buses' table as it stands.
    pub fn bus_table(&self) -> BusTable {
        let lang = self.lang;
        let t = |k: &'static str| tr(k, lang);
        let cols = BusCol::ALL
            .into_iter()
            .map(|c| (c, t(c.text_key()).to_string()))
            .collect();
        let subject = self.subject();
        let tick_hz = self.doc.as_ref().map(|d| d.tick_hz);
        let mut rows = vec![];
        for (i, c) in self.analysis().map(|a| &a.claims[..]).unwrap_or(&[]).iter().enumerate() {
            let r = crate::results::bus_row(i, c, tick_hz, &self.layout, lang);
            let sure = matches!(
                c.verdict,
                crate::analysis::Verdict::Confirmed | crate::analysis::Verdict::Declared
            );
            rows.push(BusRow {
                from: BusFrom::Claim(i),
                chosen: subject == Subject::Bus(i),
                level: r.level,
                protocol: protocol_name(&c.protocol),
                roles: roles_in_order(c)
                    .into_iter()
                    .map(|(role, l)| (role.to_uppercase(), self.layout.shown_name(l).to_string()))
                    .collect(),
                speed: speed_of(c, tick_hz, self.lang).unwrap_or_default(),
                count: if sure { r.value.clone() } else { String::new() },
                verdict: t(c.verdict.text_key()).to_string(),
                warn: r.warn,
                settings: settings_text(&c.params, lang),
                shown: Some(!self.layout.hidden_claims.contains(&i)),
                tools: vec![
                    BusTool::InList,
                    BusTool::AsText,
                    BusTool::NameLines,
                    BusTool::AsGroup,
                    BusTool::Correct,
                    BusTool::NotThis,
                    BusTool::OneBus,
                ],
            });
        }
        for (i, h) in self.hints.iter().enumerate() {
            let (protocol, roles, settings) = match h {
                Hint::Is(b) => (
                    protocol_name(&b.protocol),
                    b.pins.iter().map(|(r, l)| (r.to_uppercase(), l.clone())).collect(),
                    settings_text(&serde_json::Value::Object(b.params.clone()), lang),
                ),
                Hint::Not { protocol, lines } => (
                    format!("{} {}", t("bt.not"), protocol_name(protocol)),
                    lines.iter().map(|l| (String::new(), l.clone())).collect(),
                    String::new(),
                ),
                Hint::Group { lines } => (
                    t("ui.one_bus").to_string(),
                    lines.iter().map(|l| (String::new(), l.clone())).collect(),
                    String::new(),
                ),
            };
            rows.push(BusRow {
                from: BusFrom::Hint(i),
                chosen: false,
                level: Level::Note,
                protocol,
                roles,
                speed: String::new(),
                count: String::new(),
                verdict: t("bt.by_hand").to_string(),
                warn: None,
                settings,
                shown: None,
                tools: vec![BusTool::Remove],
            });
        }
        let note = rows.is_empty().then(|| {
            if self.doc.is_none() {
                t("doc.none").to_string()
            } else {
                crate::results::Results::of(self)
                    .no_buses
                    .map(|r| r.text)
                    .unwrap_or_else(|| t("bt.none").to_string())
            }
        });
        let tool_names = BusTool::ALL
            .into_iter()
            .map(|x| (x, t(x.text_key()).to_string()))
            .collect();
        BusTable {
            cols,
            rows,
            note,
            tool_names,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::{CaptureCmd, Length};
    use crate::command::Command;

    #[test]
    fn the_settings_are_said_in_words() {
        let say = |v: serde_json::Value, lang| settings_text(&v, lang);
        let spi = serde_json::json!({"bit_order": "msb", "clean": "pulses", "direction": "unknown", "cs_active": 0,
            "sample_edge": "fall"});
        assert_eq!(say(spi.clone(), Lang::En), "MSB first · read at falling edges");
        assert_eq!(say(spi, Lang::Ja), "MSB ファースト · 立ち下がりで読む");
        assert_eq!(say(serde_json::json!({"deglitch": 0, "idle": 1}), Lang::En), "");
        let uart = serde_json::json!({"baud": 9600.0, "L": 10, "parity": "even", "idle": 0, "blocks": 2});
        assert_eq!(say(uart, Lang::En), "7E1 · inverted");
        let hint = serde_json::json!({"mode": 3, "sample_edge": "rise", "word_bits": 16});
        assert_eq!(say(hint, Lang::En), "mode 3 · 16 bits");
    }

    #[test]
    fn the_buses_found_and_what_was_said_by_hand() {
        let mut s = Session::new();
        s.ask_unsaved = false;
        assert_eq!(s.bus_table().rows.len(), 0);
        assert!(s.bus_table().note.is_some());
        s.set_capture_registry(wireskein_capture::Registry::new().with(Box::new(wireskein_capture::demo_now::DemoNow)));
        s.apply(Command::Resize { width: 1000.0 }).unwrap();
        for c in [
            CaptureCmd::Demo,
            CaptureCmd::SetLength(Length::Seconds(0.1)),
            CaptureCmd::Start,
        ] {
            s.apply(Command::Capture(c)).unwrap();
            s.step_capture_tasks();
        }
        while s.step_jobs(1 << 12) {}
        let t = s.bus_table();
        assert!(t.note.is_none());
        assert_eq!(t.cols.len(), BusCol::ALL.len());
        let spi = t.rows.iter().find(|r| r.protocol == "SPI").expect("the demo's SPI");
        assert_eq!(spi.roles[0].0, "CLK", "in the protocol's order");
        assert!(!spi.speed.is_empty() && !spi.count.is_empty());
        assert_eq!(spi.shown, Some(true));
        assert!(spi.tools.contains(&BusTool::NotThis));
        // one chosen; one said not to be: a row of its own, let go by its tool
        let BusFrom::Claim(i) = spi.from else { panic!() };
        s.apply(Command::Choose(Subject::Bus(i))).unwrap();
        assert!(
            s.bus_table()
                .rows
                .iter()
                .any(|r| r.chosen && r.from == BusFrom::Claim(i))
        );
        let n = t.rows.len();
        let hint = Hint::Group {
            lines: vec!["D3".into(), "D4".into()],
        };
        s.apply(Command::AddHint(hint)).unwrap();
        while s.step_jobs(1 << 12) {}
        let t = s.bus_table();
        let last = t.rows.last().unwrap();
        assert_eq!(last.from, BusFrom::Hint(0));
        assert_eq!(last.tools, [BusTool::Remove]);
        assert!(t.rows.len() <= n + 1);
    }
}
