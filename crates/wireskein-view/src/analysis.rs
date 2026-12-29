//! The analysis as the screen sees it: each claim (a bus the engine read, or one a decode spec named) with its
//! confidence, its layers coarse first (transactions, frames, bits) each as an annotation track and list rows, and
//! what its lines did that it did not read.
//!
//! Made from wireskein-analysis's document in "all" mode (`from_document`: a part's claims with their layers) or
//! from a decode document (`from_decode`: a spec's buses). A layer's rows are the document's items, in the track's
//! order (row i is track item i); a layer of bits alone is kept compact (a byte a row: millions of bits as JSON
//! objects took more than 4 GB in the prototype).

use crate::Tick;
use crate::ann::{Item, Status, Track};
use serde_json::Value;
use std::borrow::Cow;

/// How sure the engine is of a claim.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Confirmed,
    Likely,
    Ambiguous,
    /// a bus a decode spec named (read with its roles, however weak the evidence)
    Declared,
    /// a bus read by its lines' names: too little was sent to tell it by
    Named,
    Other(String),
}

impl Verdict {
    /// Its name as the analysis document writes it ("confirmed", ...).
    pub fn name(&self) -> &str {
        match self {
            Verdict::Confirmed => "confirmed",
            Verdict::Likely => "likely",
            Verdict::Ambiguous => "ambiguous",
            Verdict::Declared => "declared",
            Verdict::Named => "named",
            Verdict::Other(x) => x,
        }
    }
    pub fn of(s: &str) -> Verdict {
        match s {
            "confirmed" => Verdict::Confirmed,
            "likely" => Verdict::Likely,
            "ambiguous" => Verdict::Ambiguous,
            "declared" => Verdict::Declared,
            "named" => Verdict::Named,
            x => Verdict::Other(x.into()),
        }
    }
    /// The status its annotations are drawn with when nothing else is wrong.
    pub fn status(&self) -> Status {
        match self {
            Verdict::Confirmed | Verdict::Declared => Status::Ok,
            Verdict::Likely | Verdict::Named => Status::Note,
            _ => Status::Warn,
        }
    }
    /// The text key of its name (`text::tr`).
    pub fn text_key(&self) -> &'static str {
        match self {
            Verdict::Confirmed => "verdict.confirmed",
            Verdict::Likely => "verdict.likely",
            Verdict::Declared => "verdict.declared",
            Verdict::Named => "verdict.named",
            _ => "verdict.ambiguous",
        }
    }
}

/// A layer's rows (row i: track item i).
#[derive(Clone, Debug)]
pub enum Rows {
    Json(Vec<Value>),
    /// a bit a row
    Bits(Vec<u8>),
}

/// A layer of a claim: its items as a track and as rows.
#[derive(Debug)]
pub struct Layer {
    pub name: String,
    pub rows: Rows,
    pub track: Track,
    /// the columns its rows have (scalar keys, first seen first)
    pub columns: Vec<String>,
    /// the data line its items are all of (a clocked reading's words: `pin`), each line's words a layer of its own
    /// so a bus's MOSI and MISO words, at the same times, do not lie over each other (None: not of one line)
    pub pin: Option<String>,
    /// items read with a clock restored, with glitches removed, cut short
    pub restored: usize,
    pub repaired: usize,
    pub incomplete: usize,
}

impl Layer {
    pub fn len(&self) -> usize {
        match &self.rows {
            Rows::Json(v) => v.len(),
            Rows::Bits(v) => v.len(),
        }
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// Row i as the document gives it.
    pub fn value(&self, i: usize) -> Cow<'_, Value> {
        match &self.rows {
            Rows::Json(v) => Cow::Borrowed(&v[i]),
            Rows::Bits(v) => {
                let it = self.track.item(i);
                Cow::Owned(serde_json::json!({"s": it.s, "e": it.e - 1, "bit": v[i]}))
            }
        }
    }
}

/// What a claim's reading is worth, at a glance.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Confidence {
    pub verdict: Verdict,
    /// stretches of activity on its lines it did not read
    pub unread: usize,
    /// items read with a clock restored
    pub restored: usize,
    /// items read with glitches removed
    pub repaired: usize,
    /// items cut short (at the part's end, a stop not seen)
    pub incomplete: usize,
    /// items whose check failed
    pub errors: usize,
}

/// A bus read.
#[derive(Debug)]
pub struct Claim {
    pub protocol: String,
    pub verdict: Verdict,
    pub score: f64,
    /// how far its reading stands over the next best of its lines, as the document gives it (§3 `margin`; None:
    /// not given)
    pub margin: Option<f64>,
    /// role → line name
    pub roles: Vec<(String, String)>,
    /// the line its annotations go under (its data line), by its name: a line's place among the document's lines
    /// moves as the digital lines made of voltages come and go (`Document::set_derived`), and the analysis stays
    /// until the next one is there
    pub anchor: Option<String>,
    /// its layers, coarse first
    pub layers: Vec<Layer>,
    /// its result's layers counted as the analysis's final mode gives them (the summary's `items`,
    /// docs/ai-guide.md §2.1: a document's result as it is, of its layers in all mode the final one)
    pub items: std::collections::BTreeMap<String, usize>,
    pub unread: Option<Track>,
    /// a target's claim: the bus it shares
    pub bus: Option<String>,
    pub params: Value,
    /// how well it read, as the document gives it (docs/analysis-format.md §3.1 `reading`: its frames, the noise on
    /// its lines, a line stopped or oscillating; Null: not given)
    pub reading: Value,
    /// a clock speed too fast for the rate and the rates that would read it (§3.1 `undersampled`; Null: none)
    pub undersampled: Value,
    /// the rate its clock ran at, in Hz, as its document tells it (`clock_speeds`, its frames' `period_ns`; None:
    /// not told)
    pub clock_hz: Option<f64>,
    /// its clock's period in ticks, from its frames' bits (`clock_ticks`; None: not told): the rate with the
    /// recording's tick rate (`clock_rate`), for a document that gives none
    pub clock_ticks: Option<f64>,
    /// the instants it took its bits at (a clocked reading's layer `bits`; None: its document gives none), marked
    /// on its clock's lane (`reads`)
    pub reads: Option<crate::reads::Reads>,
    /// who does not answer on it (`unanswered`; None: nobody missing)
    pub unanswered: Option<Unanswered>,
    /// the parts on it, by their addresses (`parts_of`: an I2C's; an SPI's have none)
    pub parts: Vec<Part>,
    /// the last of each value read on it (`wireskein_analysis::measured`)
    pub measured: Vec<Value>,
}

/// Where a part is on a bus with a switch on it (docs/analysis-format.md §3 `behind`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub struct Behind {
    pub channel: i64,
    pub switch: i64,
}

/// A part on a bus: what it is, or what it may be by its address alone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    pub addr: Option<i64>,
    /// the switch it is behind, and on which of its channels
    pub behind: Option<Behind>,
    pub names: Vec<String>,
    pub known: bool,
}

impl Part {
    /// "BME280 0x76", "BME280 0x76 ch 3".
    pub fn text(&self) -> String {
        wireskein_analysis::part_text(&self.names.join(", "), self.addr, self.behind.map(|b| b.channel))
    }
}

/// The parts of a bus's `devices` (its layer, or beside a final reading: the known ones), in their addresses' order.
pub fn parts_of(devices: Option<&Value>) -> Vec<Part> {
    let all = devices.and_then(|d| d.as_array()).into_iter().flatten();
    let mut out: Vec<Part> = all.filter_map(part_of).collect();
    out.sort_by_key(|p| (p.addr, !p.known, p.behind.map(|b| (b.switch, b.channel))));
    out
}

fn part_of(d: &Value) -> Option<Part> {
    let known = d["level"] != "address_only";
    let names = if known {
        vec![d["device"].as_str()?.to_string()]
    } else {
        let chips = d["evidence"]["chips"].as_array()?;
        chips.iter().filter_map(|c| c.as_str().map(String::from)).collect()
    };
    let addr = d["evidence"]["address"].as_i64().or(d["address"].as_i64());
    let behind = [&d["evidence"]["behind"], &d["behind"]]
        .into_iter()
        .find(|b| b.is_object());
    let behind = behind.and_then(|b| serde_json::from_value(b.clone()).ok());
    Some(Part {
        addr,
        behind,
        names,
        known,
    })
}

/// Who does not answer on a bus, where its reading tells.
#[derive(Clone, Debug, PartialEq)]
pub enum Unanswered {
    /// none of a CAN bus's frames (so many) was acknowledged: its sender is alone on it, or not heard
    Frames(usize),
    /// the I2C addresses that never answered, in order
    Addresses(Vec<i64>),
    /// a chip whose bus has no addresses (a TM1637) took none of what it was sent
    Device(String),
}

/// More I2C addresses than this without an answer are a scan of the bus, each address tried.
const MAX_UNANSWERED: usize = 3;

/// Who does not answer: from a protocol's own frames (`frames` of CAN, `transactions` of I2C).
pub fn unanswered(protocol: &str, params: &Value, layers: &serde_json::Map<String, Value>) -> Option<Unanswered> {
    match protocol {
        "can" => {
            let frames = rows_of(layers.get("frames")?)?;
            let none = !frames.is_empty() && frames.iter().all(|f| f.get("ack") == Some(&Value::Bool(false)));
            none.then_some(Unanswered::Frames(frames.len()))
        }
        "i2c" => {
            let mut answers = std::collections::BTreeMap::new();
            for t in rows_of(layers.get("transactions")?)?.iter() {
                if let (Some(a), Some(ack)) = (
                    t.get("addr").and_then(|a| a.as_i64()),
                    t.get("addr_ack").and_then(|a| a.as_bool()),
                ) {
                    *answers.entry(a).or_insert(false) |= ack;
                }
            }
            // (a chip with no address, known by its commands)
            if let Some(d) = params["device"].as_str() {
                let none = !answers.is_empty() && answers.values().all(|ok| !ok);
                return none.then(|| Unanswered::Device(d.into()));
            }
            let silent: Vec<i64> = answers.into_iter().filter(|(_, ok)| !ok).map(|(a, _)| a).collect();
            (1..=MAX_UNANSWERED)
                .contains(&silent.len())
                .then_some(Unanswered::Addresses(silent))
        }
        _ => None,
    }
}

impl Unanswered {
    /// As a bus's chip and its line of the summary say it: "no answer from 0x48", "nobody acknowledges".
    pub fn text(&self, lang: crate::text::Lang) -> String {
        match self {
            Unanswered::Frames(_) => crate::text::tr("results.nobody", lang).to_string(),
            Unanswered::Addresses(a) => {
                let a: Vec<String> = a.iter().map(|a| format!("0x{a:02x}")).collect();
                crate::text::tr("results.unanswered", lang).replace("{addr}", &a.join(" "))
            }
            Unanswered::Device(d) => crate::text::tr("results.unanswered", lang).replace("{addr}", d),
        }
    }
}

impl Claim {
    /// The rate its clock ran at in Hz (`clock_hz`, else its period in ticks at `tick_hz`, the recording's).
    pub fn clock_rate(&self, tick_hz: Option<f64>) -> Option<f64> {
        self.clock_hz.or_else(|| {
            let (p, r) = (self.clock_ticks?, tick_hz?);
            (p > 0.0 && r > 0.0).then(|| r / p)
        })
    }
    pub fn confidence(&self) -> Confidence {
        let sum = |f: fn(&Layer) -> usize| self.layers.iter().map(f).max().unwrap_or(0);
        Confidence {
            verdict: self.verdict.clone(),
            unread: self.unread.as_ref().map(|u| u.len()).unwrap_or(0),
            restored: sum(|l| l.restored),
            repaired: sum(|l| l.repaired),
            incomplete: sum(|l| l.incomplete),
            errors: self
                .layers
                .first()
                .map(|l| l.track.items().iter().filter(|i| i.status == Status::Error).count())
                .unwrap_or(0),
        }
    }
    /// "i2c (sda=D1 scl=D0)".
    pub fn title(&self) -> String {
        let roles: Vec<String> = self.roles.iter().map(|(r, n)| format!("{r}={n}")).collect();
        format!("{} ({})", self.protocol, roles.join(" "))
    }
}

/// Where an analysis came from.
#[derive(Clone, Debug, PartialEq)]
pub enum Origin {
    /// analyze: the engine found the buses
    Analyze,
    /// decode: a spec named them
    Decode,
    /// made up (synth)
    Synth,
}

/// The claims of the part in view.
#[derive(Debug)]
pub struct Analysis {
    pub claims: Vec<Claim>,
    pub origin: Origin,
    /// what went wrong, when it did (the claims are then empty)
    pub error: Option<String>,
    /// pairs of claims read together (a command line and its answers: SCPI, a protocol of one's own on a UART
    /// pair), as the document gives them (docs/analysis-format.md §4)
    pub relations: Vec<Value>,
    /// what was found worth a look, in time order (docs/analysis-format.md §4.2; `findings`)
    pub findings: Vec<crate::findings::Finding>,
    /// what each line in no bus does (docs/analysis-format.md §4.3)
    pub other_lines: Vec<Value>,
    /// the outcomes of the protocol tables written in the app, run on this part (`crate::drafts::run_on`)
    pub tables: Vec<crate::drafts::TableRun>,
    /// what the marker dialects in use did on this part (`crate::drafts::markers_on`; None: none given)
    pub segments: Option<crate::drafts::MarkersRun>,
    /// the segment of the marker stream this analysis is of (`Command::AnalyzeSegment`, `drafts::segment_on`: its
    /// path, its ticks, its problems; depth 0), None: of the whole part
    pub segment: Option<crate::drafts::SegmentRow>,
}

impl Analysis {
    /// The items' texts that name a digital line made of a voltage ("IO0_d=eb 23") name the voltage ("IO0=eb 23"), as
    /// the lanes do (`Layout::shown_name`). The rows keep the line's own name.
    pub fn name_made(&mut self, derived: &[crate::derived::Derived]) {
        let made: Vec<(String, String)> = derived
            .iter()
            .filter(|d| d.default_named())
            .map(|d| (format!("{}=", d.name), format!("{}=", d.from)))
            .collect();
        for t in self.claims.iter_mut().flat_map(|c| &mut c.layers).map(|l| &mut l.track) {
            let made: Vec<_> = made.iter().filter(|(a, _)| t.parts().1.contains(a.as_str())).collect();
            if !made.is_empty() {
                t.reword(|s| made.iter().fold(s.to_string(), |s, (a, b)| s.replace(a.as_str(), b)));
            }
        }
    }
    pub fn failed(origin: Origin, e: String) -> Self {
        Analysis {
            claims: vec![],
            origin,
            error: Some(e),
            relations: vec![],
            findings: vec![],
            other_lines: vec![],
            tables: vec![],
            segments: None,
            segment: None,
        }
    }
    /// The layer of (claim, layer).
    pub fn layer(&self, claim: usize, layer: usize) -> Option<&Layer> {
        self.claims.get(claim)?.layers.get(layer)
    }
}

/// The status of an item from its fields: a failed check, a reading in doubt (cut short, a clock restored,
/// glitches removed), a NACK.
pub fn status_of(it: &Value) -> Status {
    let f = |k: &str| it.get(k);
    let falsy = |k: &str| f(k) == Some(&Value::Bool(false));
    let listed = |k: &str| f(k).is_some_and(|v| v.as_array().is_some_and(|a| !a.is_empty()) || v == &Value::Bool(true));
    let level = f("level").and_then(|v| v.as_str());
    if falsy("ok")
        || falsy("checksum_ok")
        || falsy("crc_ok")
        || falsy("parity_ok")
        || f("error").is_some_and(|e| !e.is_null())
        || level == Some("error")
        // (an SD card answers whatever it is told; a PHY's or a target's address may be nobody's)
        || (falsy("answered") && f("cmd").is_some())
    {
        return Status::Error;
    }
    if level == Some("warn") {
        return Status::Warn;
    }
    if falsy("complete") || listed("restored") || listed("repaired") {
        return Status::Warn;
    }
    if falsy("addr_ack") || falsy("ack") || falsy("acked") || falsy("answered") {
        return Status::Note;
    }
    Status::Ok
}

fn scalar(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        Value::Null => Some("null".into()),
        _ => None,
    }
}

/// An item's text as `item_text` writes it, with the document's tick rate (None: not known) to write what is in
/// ticks as a time (a UART's bit time with its baud) and its claim's protocol (an I2C word: its byte and its
/// acknowledge, "0xa0 ACK").
pub fn item_text_at(it: &Value, rate: Option<f64>, protocol: &str) -> (String, String) {
    // an I2C word ({"s", "e", "pin", "value"}): 9 bits, the byte and its acknowledge (0: ACK)
    if protocol == "i2c"
        && let Some(v) = it.get("value").and_then(|v| v.as_u64()).filter(|v| *v < 0x200)
        && it
            .as_object()
            .is_some_and(|o| o.keys().all(|k| matches!(k.as_str(), "s" | "e" | "pin" | "value")))
    {
        let (b, ack) = (v >> 1, v & 1 == 0);
        return (
            format!("0x{b:02x} {}", if ack { "ACK" } else { "NACK" }),
            format!("{b:02x}{}", if ack { "" } else { "!" }),
        );
    }
    if let Some(t) = crate::frame_text::frame_text(it, protocol) {
        return t;
    }
    if let (Some(u), Some(r)) = (
        it.get("unit_samples").and_then(|v| v.as_f64()).filter(|u| *u > 0.0),
        rate.filter(|r| *r > 0.0),
    ) && it
        .as_object()
        .is_some_and(|o| o.keys().all(|k| matches!(k.as_str(), "s" | "e" | "unit_samples")))
    {
        let baud = (r / u).round();
        return (
            format!("1 bit = {} · {baud} baud", crate::time::fmt_time(u / r)),
            format!("{baud} Bd"),
        );
    }
    item_text(it)
}

/// A control character as it is written in C, where it has such a name one knows: `\n`, `\r`, `\t`, `\0`.
pub fn control_name(c: char) -> Option<&'static str> {
    Some(match c {
        '\n' => "\\n",
        '\r' => "\\r",
        '\t' => "\\t",
        '\0' => "\\0",
        _ => return None,
    })
}

/// The short form of a message with a text of its own, for a narrow place: of a part on a bus the clock's time (without
/// its day), the first value in its unit, the register; else how the text begins.
fn short_of(it: &Value, text: &str) -> String {
    let word = |k: &str| it.get(k).and_then(|v| v.as_str());
    if let Some((_, time)) = word("time").and_then(|t| t.split_once(' ')) {
        return time.into();
    }
    // (one of I3C's: whom it is with and which way, as I2C's are written)
    if text.starts_with("0x")
        && let (Some(rw), Some(a)) = (word("rw"), it.get("addr").and_then(|a| a.as_i64()))
    {
        return match (word("kind"), rw) {
            (Some("give"), _) => text
                .split(" is ")
                .next()
                .map_or("give".into(), |to| format!("give {to}")),
            (_, "read") => format!("R 0x{a:02x}"),
            _ => format!("W 0x{a:02x}"),
        };
    }
    if let Some(v) = it.get("values").and_then(|v| v.get(0)) {
        return format!("{} {}", v["value"], v["unit"].as_str().unwrap_or(""))
            .trim_end()
            .into();
    }
    // (a module's: without its name, the same in every message; the message's own, whole)
    if let Some(said) = word("module").and_then(|m| text.strip_prefix(m)?.strip_prefix(": ")) {
        let end = said.find([' ', ',', ':', ';']).unwrap_or(said.len());
        return said[..end].into();
    }
    match word("read").or(word("write")) {
        // (as short as a register's name: itself)
        Some(_) if text.chars().count() <= 8 => text.into(),
        Some(register) => register.into(),
        // (cut, not at a comma; without whom it is of, the same in every message: "unit 1: ", "ch 1 ")
        None => {
            let of = ["unit", "channel"]
                .iter()
                .any(|k| it.get(k).is_some_and(|v| v.is_u64()));
            let said = text.split_once(": ").filter(|_| of).map(|x| x.1);
            let said = said.or(text
                .strip_prefix("ch ")
                .filter(|_| of)
                .and_then(|t| Some(t.split_once(' ')?.1)));
            let said = said.map_or(text, |t| t.split(',').next().unwrap_or(t));
            let mut cut: String = said.chars().take(8).collect();
            // (between words, where there is room for one)
            if said.chars().nth(8).is_some_and(|c| c.is_alphanumeric())
                && let Some(i) = cut.rfind(' ')
            {
                cut.truncate(i);
            }
            cut.trim_end_matches([' ', ',', ':']).into()
        }
    }
}

/// The full and short text of an item: a bus transaction as a viewer writes it, a byte, a bit, else its fields.
pub fn item_text(it: &Value) -> (String, String) {
    // a message's own text (a protocol table's, docs/extending.md §3)
    if let Some(t) = it.get("text").and_then(|t| t.as_str()).filter(|t| !t.is_empty()) {
        return (t.to_string(), short_of(it, t));
    }
    if let (Some(addr), Some(rw)) = (it.get("addr"), it.get("rw").and_then(|v| v.as_str())) {
        let rw = rw.chars().next().unwrap_or('?').to_ascii_uppercase();
        let a = addr.as_i64().map(|a| format!("0x{a:02x}")).unwrap_or("?".into());
        let mut s = format!("{rw} {a}");
        if let Some(b) = it
            .get("bytes")
            .and_then(|b| b.as_str())
            .filter(|b| !b.is_empty() && b.is_ascii())
        {
            let pairs: Vec<&str> = (0..b.len() / 2).map(|i| &b[2 * i..2 * i + 2]).collect();
            s += " ";
            s += &pairs.join(" ");
        }
        if it.get("addr_ack") == Some(&Value::Bool(false)) {
            s += " NACK";
        }
        let short = format!("{rw}{}", a.trim_start_matches("0x"));
        return (s, short);
    }
    if let Some(b) = it.get("byte") {
        let b = match b {
            Value::Number(n) => n.as_i64().map(|v| format!("0x{v:02x}")).unwrap_or(n.to_string()),
            x => scalar(x).unwrap_or_default(),
        };
        let ack = match it.get("ack") {
            Some(Value::Bool(true)) => " A",
            Some(Value::Bool(false)) => " N",
            _ => "",
        };
        return (format!("{b}{ack}"), b.trim_start_matches("0x").to_string());
    }
    if let Some(b) = it.get("bit") {
        return (b.to_string(), b.to_string());
    }
    // a UART's character ({"s", "value", "ok"}) as itself ('H'; a line's end as \n; another not printable as its hex), and a byte of a
    // column of bytes ({"s", "hex"}) as its hex: their fields' names in a row are noise ("ok=true value=72")
    let only = |keys: &[&str]| {
        it.as_object().is_some_and(|o| {
            o.keys()
                .all(|k| matches!(k.as_str(), "s" | "e") || keys.contains(&k.as_str()))
        })
    };
    if let (Some(v), true) = (
        it.get("value").and_then(|v| v.as_u64()),
        only(&["value", "ok", "parity_ok"]) && it.get("ok").is_some(),
    ) {
        // (a line's end and a tab by the names they have in a program)
        if let Some(n) = char::from_u32(v as u32).and_then(control_name) {
            return (n.into(), n.into());
        }
        let c = char::from_u32(v as u32).filter(|c| v < 0x80 && (c.is_ascii_graphic() || *c == ' '));
        let s = c.map(|c| format!("'{c}'")).unwrap_or(format!("0x{v:02x}"));
        let short = c.map(|c| c.to_string()).unwrap_or(format!("{v:02x}"));
        return (s, short);
    }
    if let (Some(h), true) = (it.get("hex").and_then(|h| h.as_str()), only(&["hex"])) {
        return (h.to_string(), h.to_string());
    }
    // a UART's text line (`text_lines`): as it reads
    if let (Some(t), true) = (it.get("text").and_then(|h| h.as_str()), only(&["text"])) {
        return (t.to_string(), t.chars().take(8).collect());
    }
    // an SWD packet: its port, read or write, the register (a DP's by name, an AP's by A[3:2] as a byte address), the
    // target's answer where that is not OK, and the word ("DP W SELECT FAULT", "AP R 0x04 0x12345678")
    if let (Some(port), Some(rnw), Some(a)) = (
        it.get("apndp").and_then(|v| v.as_str()),
        it.get("rnw").and_then(|v| v.as_str()),
        it.get("a").and_then(|v| v.as_i64()),
    ) {
        let mut s = match crate::names::swd_dp(a * 4, rnw == "R").filter(|_| port == "DP") {
            Some(name) => format!("{port} {rnw} {name}"),
            None => format!("{port} {rnw} 0x{:02X}", a * 4),
        };
        let mut short = format!("{}{} {:X}", &port[..1.min(port.len())], rnw, a * 4);
        // (an answer that is no data's: what is wrong)
        if it.get("answered").is_some_and(|a| a == false) {
            return (format!("{s} no answer"), "no answer".into());
        }
        if let Some(ack) = it.get("ack").and_then(|v| v.as_str()).filter(|a| *a != "OK") {
            s += " ";
            s += ack;
            short = ack.into();
        }
        if let Some(d) = it.get("data").and_then(|v| v.as_i64()) {
            s += &format!(" 0x{d:08X}");
        }
        return (s, short);
    }
    // a START / STOP framing's event ({"s", "kind": "S" | "Sr" | "P"}): its name, not "kind=P"
    if let (Some(k), true) = (it.get("kind").and_then(|v| v.as_str()), only(&["kind"])) {
        let full = match k {
            "S" => "START",
            "Sr" => "repeated START",
            "P" => "STOP",
            x => x,
        };
        return (full.to_string(), k.to_string());
    }
    // a clocked reading's frame ({"s", "e", "bits"}): its length
    if let (Some(n), true) = (it.get("bits").and_then(|v| v.as_u64()), only(&["bits"])) {
        return (format!("{n} bits"), format!("{n}b"));
    }
    // a word of a data line ({"s", "e", "pin", "value"}): the value in hex (the line is its layer's: `Layer::pin`)
    if let (Some(_), Some(v), true) = (
        it.get("pin").and_then(|v| v.as_str()),
        it.get("value").and_then(|v| v.as_u64()),
        only(&["pin", "value"]),
    ) {
        return (format!("0x{v:02x}"), format!("{v:02x}"));
    }
    // a stretch a UART read at one bit time ({"s", "e", "unit_samples"}): the bit time in ticks (the rate turns it
    // into a time and a baud: `item_text_at`)
    if let (Some(u), true) = (it.get("unit_samples").and_then(|v| v.as_f64()), only(&["unit_samples"])) {
        return (format!("1 bit = {u:.2} ticks"), format!("{u:.1}"));
    }
    let mut parts = vec![];
    let mut short = String::new();
    if let Some(o) = it.as_object() {
        // the reading's own measures (a clock's period, an SCL's low time) are in the row, not in its text, while
        // there is anything else to say
        let measure = |k: &str| k.ends_with("_ns") || k.ends_with("_ticks") || k.ends_with("_samples");
        let other = o
            .iter()
            .any(|(k, v)| !matches!(k.as_str(), "s" | "e") && !measure(k) && scalar(v).is_some());
        for (k, v) in o {
            if matches!(k.as_str(), "s" | "e") || (other && measure(k)) {
                continue;
            }
            if let Some(x) = scalar(v) {
                if short.is_empty() {
                    short = x.chars().take(8).collect();
                }
                parts.push(format!("{k}={x}"));
            }
            if parts.len() >= 6 {
                break;
            }
        }
    }
    (parts.join(" "), short)
}

/// A layer's items as rows: an array of objects with "s", or an object of columns ({"s": [...], ...}).
fn rows_of(v: &Value) -> Option<Cow<'_, [Value]>> {
    match v {
        Value::Array(a) if a.first().is_some_and(|x| x.get("s").is_some_and(|s| s.is_number())) => {
            Some(Cow::Borrowed(a))
        }
        Value::Object(o) if o.get("s").is_some_and(|x| x.is_array()) => {
            let n = o["s"].as_array().map(|s| s.len()).unwrap_or(0);
            let mut rows = Vec::with_capacity(n);
            for i in 0..n {
                let mut r = serde_json::Map::new();
                for (k, vv) in o {
                    match vv {
                        Value::Array(a) if a.len() == n => {
                            r.insert(k.clone(), a[i].clone());
                        }
                        Value::String(h) if k == "hex" && h.len() >= 2 * n && h.is_ascii() => {
                            r.insert("hex".into(), Value::String(h[2 * i..2 * i + 2].into()));
                        }
                        _ => {}
                    }
                }
                rows.push(Value::Object(r));
            }
            Some(Cow::Owned(rows))
        }
        _ => None,
    }
}

/// `rows_of` a layer the document gives up: rows it has as they are moved out of it, not copied (a long recording's
/// are most of what its document holds).
fn take_rows(v: &mut Value) -> Vec<Value> {
    let as_they_are = matches!(rows_of(v), Some(Cow::Borrowed(_)));
    match v {
        Value::Array(a) if as_they_are => std::mem::take(a),
        v => rows_of(v).map(Cow::into_owned).unwrap_or_default(),
    }
}

fn tick_of(v: Option<&Value>) -> Option<Tick> {
    v.and_then(|x| x.as_f64()).map(|x| x.round() as Tick)
}

/// A layer from its rows (any order): the track sorted by start, the rows in the track's order.
pub fn layer_of(name: &str, items: Vec<Value>) -> Layer {
    layer_with(name, items, &Ends::Next, None, "")
}

/// Where an item the document gives no end ("e") ends.
pub enum Ends {
    /// at the next item's start (a layer whose items follow on)
    Next,
    /// where it starts: an event at an instant (a START or a STOP)
    Instant,
    /// this many ticks after its start (a UART's character: its frame, start bit to stop bit), never past the next
    /// item's start
    After(Box<dyn Fn(Tick) -> f64>),
}

/// A layer from its rows as `layer_of` makes it, the items without an end ended as `ends` says, their text written
/// with the document's tick rate and for the claim's protocol (`item_text_at`).
pub fn layer_with(name: &str, items: Vec<Value>, ends: &Ends, rate: Option<f64>, protocol: &str) -> Layer {
    let mut columns: Vec<String> = vec![];
    for it in items.iter().take(2000) {
        if let Some(o) = it.as_object() {
            for (k, v) in o {
                if matches!(k.as_str(), "s" | "e") || scalar(v).is_none() || columns.contains(k) {
                    continue;
                }
                columns.push(k.clone());
            }
        }
    }
    // (what it says first, whom it asks and which way beside it, how it began and ended after what it carried, how its
    // clock was last)
    columns.sort_by_key(|k| match k.as_str() {
        "text" => 0,
        "addr" => 1,
        "rw" => 2,
        "addr_ack" => 3,
        "start_cond" => 5,
        "end_cond" => 6,
        "high_ns" | "period_ns" | "scl_low_ticks" => 7,
        _ => 4,
    });
    let starts: Vec<Tick> = items.iter().map(|x| tick_of(x.get("s")).unwrap_or(0)).collect();
    let (mut restored, mut repaired, mut incomplete) = (0, 0, 0);
    let mut tr = Vec::with_capacity(items.len());
    for (i, it) in items.iter().enumerate() {
        let s = starts[i];
        // its end (inclusive in the document), else as `ends` says
        let e = tick_of(it.get("e")).map(|e| e + 1).unwrap_or_else(|| {
            let next = starts.get(i + 1).copied().filter(|n| *n > s);
            match ends {
                Ends::Next => next.unwrap_or(s + 1),
                Ends::Instant => s + 1,
                Ends::After(len) => {
                    let e = s + (len(s).round() as Tick).max(1);
                    next.map_or(e, |n| e.min(n))
                }
            }
        });
        let has = |k: &str| {
            it.get(k)
                .is_some_and(|v| v.as_array().is_some_and(|a| !a.is_empty()) || v == &Value::Bool(true))
        };
        restored += has("restored") as usize;
        repaired += has("repaired") as usize;
        incomplete += (it.get("complete") == Some(&Value::Bool(false))) as usize;
        let (full, short) = item_text_at(it, rate, protocol);
        tr.push((
            Item {
                s,
                e,
                status: status_of(it),
                id: i as u32,
            },
            full,
            short,
        ));
    }
    // events at an instant laid out as marks (`ann::AnnShape::Mark`)
    let track = Track::new(name, tr).with_instant(matches!(ends, Ends::Instant));
    let bits_only = columns == ["bit"];
    let rows = if bits_only {
        Rows::Bits(
            track
                .items()
                .iter()
                .map(|it| items[it.id as usize]["bit"].as_u64().unwrap_or(0) as u8)
                .collect(),
        )
    } else {
        let mut items: Vec<Option<Value>> = items.into_iter().map(Some).collect();
        Rows::Json(
            track
                .items()
                .iter()
                .map(|it| items[it.id as usize].take().unwrap_or(Value::Null))
                .collect(),
        )
    };
    Layer {
        name: name.into(),
        rows,
        track,
        columns,
        pin: None,
        restored,
        repaired,
        incomplete,
    }
}

/// The layers a reading frames its content with (a UART's stretches at one bit time and its breaks, a clocked
/// reading's frames, words and bits, I2C's START and STOP events): shown under what was read, the first left out
/// when fewer layers are shown (`Layout::ann_layers`).
/// In this order among themselves: I2C's START and STOP, the words each data line carried, then the frames (one a
/// transfer, as long as what it carried) and their bits.
pub const FRAMING_LAYERS: [&str; 6] = ["conditions", "words", "frames", "bits", "blocks", "breaks"];

/// Where a layer of a claim goes among its layers, first first: 0 a device's or a table's messages, 1 the
/// protocol's final reading (`wireskein_analysis::final_layers`: I2C's transactions, a UART's text lines and
/// bytes), 2 the others, 3 the reading's framing (`FRAMING_LAYERS`).
pub fn layer_rank(protocol: &str, name: &str) -> u8 {
    if wireskein_analysis::final_layers(protocol).contains(&name) {
        1
    } else if FRAMING_LAYERS.contains(&name) {
        3
    } else {
        2
    }
}

/// How a layer's items without an end end: a UART's characters and bytes after their frame (start bit, data
/// bits, parity, stop bits: its `L` bits at the bit time of the stretch they are in, else at its baud), I2C's
/// START and STOP events at their instant, the others at the next item's start.
fn ends_of(
    protocol: &str,
    layer: &str,
    lay: &serde_json::Map<String, Value>,
    params: &Value,
    rate: Option<f64>,
) -> Ends {
    match (protocol, layer) {
        (_, "conditions") => Ends::Instant,
        ("uart", "chars" | "bytes") => {
            let bits = params["L"].as_f64().filter(|l| *l > 0.0).unwrap_or(10.0);
            let blocks: Vec<(f64, f64, f64)> = lay
                .get("blocks")
                .and_then(|b| b.as_array())
                .into_iter()
                .flatten()
                .filter_map(|b| Some((b["s"].as_f64()?, b["e"].as_f64()?, b["unit_samples"].as_f64()?)))
                .filter(|b| b.2 > 0.0)
                .collect();
            let unit = match (params["baud"].as_f64(), rate) {
                (Some(b), Some(r)) if b > 0.0 && r > 0.0 => Some(r / b),
                _ => None,
            };
            if blocks.is_empty() && unit.is_none() {
                return Ends::Next;
            }
            Ends::After(Box::new(move |s| {
                let s = s as f64;
                let u = blocks
                    .iter()
                    .find(|b| b.0 <= s && s <= b.1)
                    .map(|b| b.2)
                    .or(unit)
                    .or(blocks.first().map(|b| b.2))
                    .unwrap_or(1.0);
                bits * u
            }))
        }
        _ => Ends::Next,
    }
}

/// The roles whose line a claim's annotations go under, in turn.
pub const DATA_ROLES: [&str; 10] = ["sda", "data", "dio", "mosi", "miso", "rx", "tx", "swdio", "cmd", "io"];

fn uninterpreted(v: Option<&Value>) -> Option<Track> {
    let a = v?.as_array()?;
    Some(Track::new(
        "unread",
        a.iter()
            .map(|u| {
                let s = tick_of(u.get("s")).unwrap_or(0);
                let e = tick_of(u.get("e")).unwrap_or(s) + 1;
                let n = u.get("edges").map(|x| x.to_string()).unwrap_or_default();
                (
                    Item {
                        s,
                        e,
                        status: Status::Unread,
                        id: 0,
                    },
                    format!("unread {n} changes"),
                    "?".into(),
                )
            })
            .collect(),
    ))
}

/// A claim's result's layers counted as the analysis's final mode gives them: a document's result as it is (final
/// mode, a decode's), or of its layers (all mode) the one its result would give (`wireskein_analysis::final_name`).
fn final_items(c: &Value) -> std::collections::BTreeMap<String, usize> {
    let mut out = std::collections::BTreeMap::new();
    if let Some(o) = c["result"].as_object() {
        for (k, v) in o.iter().filter(|(k, _)| *k != "errors") {
            if let Some(n) = crate::summary::items_of(v) {
                out.insert(k.clone(), n);
            }
        }
    } else if let Some(lay) = c["layers"].as_object()
        && let Some(k) = wireskein_analysis::final_name(c["protocol"].as_str().unwrap_or(""), lay)
        && let Some(n) = crate::summary::items_of(&lay[&k])
    {
        out.insert(k, n);
    }
    out
}

/// A UART's text lines (its `lines`, strings) as rows with their times, from its bytes
/// (`wireskein_analysis::segments::text_lines`, docs/analysis-format.md §3.2: {"s": its first byte's start, "e": the
/// end of its LF, the terminator inside its time, "text": without it}); None when the layers have no such lines or
/// no bytes to time them. A character's frame (the LF's) is its `L` bits at its baud and the document's tick rate,
/// else the shortest step between two bytes' starts (a document without its rate).
fn text_lines(lay: &serde_json::Map<String, Value>, params: &Value, rate: Option<f64>) -> Option<Vec<Value>> {
    let lines = lay.get("lines")?.as_array()?;
    let bytes = lay.get("bytes").filter(|b| b.is_object())?;
    if !lines.first().is_some_and(|x| x.is_string()) {
        return None;
    }
    let bits = params["L"].as_f64().filter(|l| *l > 0.0).unwrap_or(10.0);
    let frame = match (params["baud"].as_f64(), rate) {
        (Some(b), Some(r)) if b > 0.0 && r > 0.0 => Some(wireskein_io::pyfmt::round(bits * r / b)),
        _ => None,
    }
    .or_else(|| {
        let st: Vec<i64> = bytes["s"].as_array()?.iter().filter_map(|x| x.as_i64()).collect();
        st.windows(2).map(|w| w[1] - w[0]).filter(|d| *d > 0).min()
    })
    .unwrap_or(1);
    let rows: Vec<Value> = wireskein_analysis::segments::text_lines(bytes, frame)
        .into_iter()
        .map(|(text, s, e)| serde_json::json!({"s": s, "e": (e - 1).max(s), "text": text}))
        .collect();
    (!rows.is_empty()).then_some(rows)
}

/// A UART's text sent without line ends (`print("T=25.4 ")`, a command typed), as rows like `text_lines`': what is sent
/// in one go each, up to a pause or a line's end. None where not all of it is text, or too little of it to say so.
fn unended_text(lay: &serde_json::Map<String, Value>, params: &Value, rate: Option<f64>) -> Option<Vec<Value>> {
    const PAUSE: f64 = 5.0; // characters
    let bytes = lay.get("bytes").filter(|b| b.is_object())?;
    let starts: Vec<i64> = bytes["s"].as_array()?.iter().filter_map(|x| x.as_i64()).collect();
    let hex = bytes["hex"].as_str()?.as_bytes().as_chunks::<2>().0;
    let text: Vec<u8> = (hex.iter())
        .filter_map(|x| u8::from_str_radix(std::str::from_utf8(x).ok()?, 16).ok())
        .collect();
    let plain = |c: &u8| matches!(c, 0x20..0x7F | b'\t' | b'\r' | b'\n');
    if text.len() != starts.len() || !text.iter().all(plain) {
        return None;
    }
    let words: usize = (text.split(|c| !c.is_ascii_alphabetic()).map(<[u8]>::len))
        .filter(|n| *n >= 3)
        .sum();
    let values = text.iter().collect::<std::collections::BTreeSet<_>>().len();
    if !(text.len() >= 16 && values >= 6 || text.len() >= 8 && words * 10 >= text.len() * 3) {
        return None;
    }
    let baud = params["baud"].as_f64().filter(|b| *b > 0.0)?;
    let frame = params["L"].as_f64().filter(|l| *l > 0.0).unwrap_or(10.0) * rate? / baud;
    let mut rows = vec![];
    let mut from = 0;
    for k in 1..=text.len() {
        let goes_on = k < text.len()
            && ((starts[k] - starts[k - 1]) as f64) < (1.0 + PAUSE) * frame
            && !(text[k - 1] == b'\n' || text[k - 1] == b'\r' && text[k] != b'\n');
        if goes_on {
            continue;
        }
        let said: String = text[from..k].iter().map(|c| *c as char).collect();
        let end = starts[k - 1] + (frame.round() as i64 - 1).max(0);
        rows.push(serde_json::json!({"s": starts[from], "e": end, "text": said.trim_end_matches(['\r', '\n'])}));
        from = k;
    }
    Some(rows)
}

/// An LED strip's LEDs as rows of their own, from its sendings (`frames`, docs/analysis-format.md §3.2): {"s", "e",
/// "led": its place on the strip, 0 first, "data": its bytes in the order sent}. A sending of no whole number of LEDs
/// has none; None: no sending has.
fn led_rows(lay: &serde_json::Map<String, Value>, params: &Value, rate: Option<f64>) -> Option<Vec<Value>> {
    let bit = params["bit_s"].as_f64().zip(rate).map(|(b, r)| b * r);
    let mut rows = vec![];
    for f in lay.get("frames")?.as_array()? {
        let (Some(s), Some(data)) = (f["s"].as_f64(), f["data"].as_str()) else {
            continue;
        };
        let Some(k) = crate::frame_text::led_bytes(data) else {
            continue;
        };
        // (each bit takes as long as the next; a document of before a frame's end was told: by the bit's time)
        let long = f["e"]
            .as_f64()
            .zip(f["bits"].as_f64())
            .map(|(e, n)| (e - s) / n.max(1.0));
        let Some(bit) = long.or(bit) else {
            continue;
        };
        let at = |led: usize| (s + (led * k * 8) as f64 * bit).round() as Tick;
        rows.extend((0..data.len() / 2 / k).map(|i| {
            serde_json::json!({"s": at(i), "e": at(i + 1) - 1, "led": i, "data": &data[2 * k * i..2 * k * (i + 1)]})
        }));
    }
    (!rows.is_empty()).then_some(rows)
}

/// A layer of a claim: made, or its rows still in the document (its key there and its name, how its items end, the rows
/// beside them), taken out of it once all else has been read from it.
enum Slot<'k> {
    Made(u8, Box<Layer>),
    Rows(&'k str, String, Ends, Vec<Value>),
}

fn claim_of(
    c: &mut Value,
    roles_key: &str,
    layers_of: &[&str],
    verdict: Verdict,
    line_names: &[String],
    rate: Option<f64>,
) -> Claim {
    let roles: Vec<(String, String)> = c[roles_key]
        .as_object()
        .map(|o| {
            o.iter()
                .map(|(k, v)| (k.clone(), scalar(v).unwrap_or_default()))
                .collect()
        })
        .unwrap_or_default();
    let anchor = roles
        .iter()
        .find(|(r, _)| DATA_ROLES.contains(&r.as_str()))
        // (a JTAG's scans: under the last of its data)
        .or(roles.iter().rfind(|(r, _)| r == "tdo" || r == "tdi"))
        .or(roles.iter().rfind(|(r, _)| r.starts_with("data")))
        // (lines read together, a panel's or a display's: under the last of them on the screen)
        .or(roles.iter().max_by_key(|(_, n)| line_names.iter().position(|l| l == n)))
        .map(|(_, n)| n.clone())
        .filter(|n| line_names.contains(n));
    let protocol = c["protocol"].as_str().unwrap_or("?").to_string();
    let protocol = protocol.as_str();
    // a document without its rate (a part's analysis run apart): a UART's baud is its rate over its first
    // stretch's bit time, so they give the rate back
    let rate = rate.or_else(|| {
        let u = c["layers"]["blocks"][0]["unit_samples"].as_f64()?;
        let b = c["params"]["baud"].as_f64()?;
        (u > 0.0 && b > 0.0).then_some(u * b)
    });
    let first_bit = protocol == "spi" && c["params"]["dc"] == "first_bit";
    // (a chip framed as I2C is, with no address and each byte its lowest bit first)
    let mut turned = false;
    // each layer with its rank (`layer_rank`)
    let mut slots: Vec<Slot> = vec![];
    let mut reads = None;
    let mut silent = None;
    let mut parts = vec![];
    let mut measured = vec![];
    for key in layers_of {
        if let Some(o) = c[*key].as_object() {
            silent = silent.or_else(|| unanswered(protocol, &c["params"], o));
            if parts.is_empty() {
                parts = parts_of(o.get("devices"));
            }
            if measured.is_empty() {
                measured = wireskein_analysis::measured(protocol, o, o.get("devices").or(c.get("devices")));
            }
            turned = protocol == "i2c"
                && o.get("devices")
                    .and_then(|d| d.as_array())
                    .is_some_and(|d| d.iter().any(|d| d["device"] == "TM1637" && d["level"] == "identified"));
            // where a clocked reading took its bits (in columns by `t`: not a layer of rows)
            reads = reads.or_else(|| o.get("bits").and_then(crate::reads::Reads::of));
            // (a CAN's frames broken by an error flag are among its frames, as they came)
            let broken = |k: &str| {
                (protocol == "can" && k == "frames")
                    .then(|| rows_of(o.get("errors")?).map(Cow::into_owned))
                    .flatten()
            };
            for (k, v) in o.iter().filter(|(k, _)| protocol != "can" || *k != "errors") {
                if let Some(rows) = rows_of(v).filter(|r| !r.is_empty()) {
                    let ends = ends_of(protocol, k, o, &c["params"], rate);
                    if let Some((_, dc)) = roles.iter().find(|(r, _)| protocol == "spi" && r == "dc") {
                        for (pin, rows) in by_pin(display_rows(rows.into_owned(), dc), &roles) {
                            let mut l = layer_with(k, rows, &ends, rate, protocol);
                            l.pin = pin;
                            slots.push(Slot::Made(layer_rank(protocol, k), l.into()));
                        }
                    } else {
                        slots.push(Slot::Rows(key, k.clone(), ends, broken(k).unwrap_or_default()));
                    }
                } else if let Some(rows) = text_lines(o, &c["params"], rate).filter(|_| k == "lines") {
                    // a UART's text lines, timed by its bytes
                    slots.push(Slot::Made(layer_rank(protocol, k), layer_of(k, rows).into()));
                } else if let Some(rows) = v.get("messages").and_then(rows_of).filter(|r| !r.is_empty()) {
                    // a protocol of one's own's messages (a table's: `drafts`, `wireskein --definitions`)
                    slots.push(Slot::Made(0, layer_of(k, rows.into_owned()).into()));
                } else if k == "devices"
                    && let Some(a) = v.as_array()
                {
                    // each device a pack identified on the bus, its messages; several of a kind by where they are
                    let said = |d: &Value| d["messages"].as_array().is_some_and(|m| !m.is_empty());
                    for d in a.iter().filter(|d| said(d)) {
                        let name = d["device"].as_str().unwrap_or("device");
                        let alike = a.iter().filter(|o| said(o) && o["device"] == d["device"]).count();
                        let called = part_of(d).filter(|_| alike > 1).map_or(name.into(), |p| p.text());
                        if let Some(rows) = d.get("messages").and_then(rows_of).filter(|r| !r.is_empty()) {
                            slots.push(Slot::Made(0, layer_of(&called, rows.into_owned()).into()));
                        }
                    }
                }
            }
            if protocol == "uart"
                && !["lines", "devices"].iter().any(|k| o.contains_key(*k))
                && let Some(rows) = unended_text(o, &c["params"], rate)
            {
                slots.push(Slot::Made(
                    layer_rank(protocol, "lines"),
                    layer_of("lines", rows).into(),
                ));
            }
            if protocol == "rgb_led"
                && let Some(rows) = led_rows(o, &c["params"], rate)
            {
                slots.push(Slot::Made(
                    layer_rank(protocol, "leds"),
                    layer_with("leds", rows, &Ends::Next, rate, protocol).into(),
                ));
            }
            if !slots.is_empty() {
                break;
            }
        }
    }
    if parts.is_empty() {
        parts = parts_of(c.get("devices"));
    }
    let mut claim = Claim {
        protocol: protocol.into(),
        verdict,
        score: c["score"].as_f64().unwrap_or(0.0),
        margin: c["margin"].as_f64(),
        roles: vec![],
        anchor,
        layers: vec![],
        items: final_items(c),
        unread: uninterpreted(c.get("uninterpreted")),
        bus: c.get("bus").and_then(scalar),
        params: c.get("params").cloned().unwrap_or(Value::Null),
        reading: c.get("reading").cloned().unwrap_or(Value::Null),
        undersampled: c.get("undersampled").cloned().unwrap_or(Value::Null),
        clock_hz: clock_hz(c),
        clock_ticks: clock_ticks(c),
        reads,
        unanswered: silent,
        parts,
        measured,
    };
    let mut layers: Vec<(u8, Layer)> = vec![];
    for slot in slots {
        let (key, k, ends, more) = match slot {
            Slot::Made(rank, l) => {
                layers.push((rank, *l));
                continue;
            }
            Slot::Rows(key, k, ends, more) => (key, k, ends, more),
        };
        let mut rows = take_rows(&mut c[key][&k]);
        if !more.is_empty() {
            rows.extend(more);
            rows.sort_by_key(|r| r["s"].as_i64());
        }
        if first_bit {
            // (a display on three wires: a word that is a command says so itself)
            for w in rows.iter_mut().filter(|r| r["pin"].is_string()) {
                if let Some(dc) = w.as_object_mut().and_then(|w| w.remove("dc"))
                    && dc == 0
                {
                    w["command"] = true.into();
                }
            }
        }
        if turned {
            rows = rows.into_iter().map(turned_row).collect();
        }
        for (pin, rows) in by_pin(rows, &roles) {
            let mut l = layer_with(&k, rows, &ends, rate, protocol);
            l.pin = pin;
            layers.push((layer_rank(protocol, &k), l));
        }
    }
    // (a flash's transfers, each line's bits by themselves, say less than its commands and their parts: after them)
    if layers.iter().any(|(_, l)| l.name == "commands") {
        layers
            .iter_mut()
            .filter(|(_, l)| l.name == "transfers")
            .for_each(|(rank, _)| *rank = 3);
    }
    // what was read first (a device's messages, the final reading), the reading's own framing last; of a rank,
    // coarse first: fewer items
    // the reading's framing in `FRAMING_LAYERS`' order
    layers.sort_by_key(|(rank, l)| {
        let framing = FRAMING_LAYERS.iter().position(|f| *f == l.name).unwrap_or(0);
        (*rank, framing, l.len())
    });
    claim.layers = layers.into_iter().map(|(_, l)| l).collect();
    claim.roles = roles;
    claim
}

/// A layer's rows split by the data line they are of (`pin`: a clocked reading's words), the lines in the order of
/// their roles in `DATA_ROLES` (MOSI before MISO); rows not all of a line: as they are, of no line.
fn by_pin(rows: Vec<Value>, roles: &[(String, String)]) -> Vec<(Option<String>, Vec<Value>)> {
    if !rows.iter().all(|r| r["pin"].is_string()) {
        return vec![(None, rows)];
    }
    let mut groups: Vec<(Option<String>, Vec<Value>)> = vec![];
    for r in rows {
        let p = r["pin"].as_str().map(str::to_string);
        match groups.iter_mut().find(|g| g.0 == p) {
            Some(g) => g.1.push(r),
            None => groups.push((p, vec![r])),
        }
    }
    let rank = |p: &Option<String>| {
        roles
            .iter()
            .find(|(_, n)| Some(n) == p.as_ref())
            .and_then(|(r, _)| DATA_ROLES.iter().position(|d| d == r))
            .unwrap_or(DATA_ROLES.len())
    };
    groups.sort_by_key(|g| rank(&g.0));
    groups
}

/// A row of an I2C reading of a TM1637 (`wireskein_core::tm1637`) with its bytes as the chip means them: a word's
/// turned round, a transaction's all together (`data`; its first is no address).
fn turned_row(mut r: Value) -> Value {
    let turn = |b: u8| b.reverse_bits();
    if let Some(v) = r["value"].as_u64().filter(|v| *v < 0x200) {
        r["value"] = (u64::from(turn((v >> 1) as u8)) << 1 | v & 1).into();
    } else if let (Some(a), Some(rw), Some(bytes)) = (
        r["addr"].as_u64().filter(|a| *a < 0x80),
        r["rw"].as_str(),
        r["bytes"].as_str(),
    ) {
        let first = (a as u8) << 1 | u8::from(rw == "read");
        let rest = (0..bytes.len() / 2).filter_map(|k| u8::from_str_radix(bytes.get(2 * k..2 * k + 2)?, 16).ok());
        let data: String = std::iter::once(first)
            .chain(rest)
            .map(|b| format!("{:02x}", turn(b)))
            .collect();
        return serde_json::json!({"s": r["s"], "e": r["e"], "ack": r["addr_ack"], "data": data});
    }
    r
}

/// A display's words and transfers (an SPI bus with a line `dc` that tells its commands from what goes with them): the
/// words of that line left out and those sent with it low marked (`command`), a transfer's bytes of it under "dc".
fn display_rows(rows: Vec<Value>, dc: &str) -> Vec<Value> {
    let low: std::collections::HashSet<i64> = rows
        .iter()
        .filter(|r| r["pin"] == dc && r["value"] == 0)
        .filter_map(|r| r["s"].as_i64())
        .collect();
    rows.into_iter()
        .filter(|r| r["pin"] != dc)
        .map(|mut r| {
            let command = r["pin"].is_string() && r["s"].as_i64().is_some_and(|s| low.contains(&s));
            if let Some(o) = r.as_object_mut() {
                if let Some(v) = o.remove(dc) {
                    o.insert("dc".into(), v);
                }
                if command {
                    o.insert("command".into(), Value::Bool(true));
                }
            }
            r
        })
        .collect()
}

/// The rate a claim's clock ran at (Hz), as its document tells it: its fastest clock speed (§3.1 `clock_speeds`, a
/// bus with a `clk` role), else its `params.clock_hz` (SWD's, MDIO's, PS/2's), else the median of its frames'
/// `period_ns` (an SPI transfer's). None: none of them.
pub fn clock_hz(c: &Value) -> Option<f64> {
    if let Some(f) = [&c["clock_speeds"][0]["freq_hz"], &c["params"]["clock_hz"]]
        .into_iter()
        .find_map(|v| v.as_f64().filter(|f| *f > 0.0))
    {
        return Some(f);
    }
    let lower = wireskein_analysis::report::lower(c["protocol"].as_str().unwrap_or(""));
    let periods: Vec<f64> = claim_rows(c, lower)
        .iter()
        .filter_map(|r| r["period_ns"].as_f64().filter(|p| *p > 0.0))
        .collect();
    median_of(periods).map(|p| 1e9 / p)
}

/// A claim's clock period in ticks from its frames' bits: each frame's first and last sampling edges (`s`, `e`)
/// `bits - 1` clocks apart (I2C's frames: its SCL has no `clk` role, so no `clock_speeds`), the median of those
/// pitches. None: no frames of two bits or more.
pub fn clock_ticks(c: &Value) -> Option<f64> {
    let pitches: Vec<f64> = claim_rows(c, "frames")
        .iter()
        .filter_map(|f| {
            let (s, e, n) = (f["s"].as_f64()?, f["e"].as_f64()?, f["bits"].as_f64()?);
            (n >= 2.0 && e > s).then(|| (e - s) / (n - 1.0))
        })
        .collect();
    median_of(pitches)
}

/// A claim's layer `k` as rows (its "all" mode layers, else its result).
fn claim_rows<'a>(c: &'a Value, k: &str) -> Cow<'a, [Value]> {
    c["layers"]
        .as_object()
        .or(c["result"].as_object())
        .and_then(|o| o.get(k))
        .and_then(rows_of)
        .unwrap_or_default()
}

/// The median of `v` (the upper of the two middle ones; None: empty).
fn median_of(mut v: Vec<f64>) -> Option<f64> {
    if v.is_empty() {
        return None;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    Some(v[v.len() / 2])
}

/// A document's tick rate: its capture's `tick_hz` ([n, d]), else its `rate`.
fn rate_of(doc: &Value) -> Option<f64> {
    let t = &doc["capture"]["tick_hz"];
    match (t[0].as_f64(), t[1].as_f64()) {
        (Some(n), Some(d)) if d > 0.0 => Some(n / d),
        _ => doc["rate"].as_f64(),
    }
}

/// The claims of an analysis document's part `part` (its first part when it has no such one): each claim's layers
/// ("all" mode) or its result (a part read in pieces gives the final layer as the result).
pub fn from_document(mut doc: Value, part: usize, line_names: &[String]) -> Analysis {
    let rate = rate_of(&doc);
    let mut p = doc["parts"].as_array_mut().and_then(|parts| {
        let i = parts.iter().position(|p| p["part"].as_u64() == Some(part as u64));
        parts.get_mut(i.unwrap_or(0)).map(Value::take)
    });
    let claims = p
        .as_mut()
        .and_then(|p| p["claims"].as_array_mut())
        .map(|cs| {
            cs.iter_mut()
                .map(|c| {
                    let verdict = Verdict::of(c["verdict"].as_str().unwrap_or(""));
                    claim_of(c, "roles", &["layers", "result"], verdict, line_names, rate)
                })
                .collect()
        })
        .unwrap_or_default();
    let p = p.as_ref();
    Analysis {
        claims,
        origin: Origin::Analyze,
        error: None,
        relations: p.and_then(|p| p["relations"].as_array()).cloned().unwrap_or_default(),
        findings: p.map(crate::findings::of_part).unwrap_or_default(),
        other_lines: p.and_then(|p| p["other_lines"].as_array()).cloned().unwrap_or_default(),
        tables: p
            .and_then(|p| p.get("tables"))
            .and_then(|t| serde_json::from_value(t.clone()).ok())
            .unwrap_or_default(),
        segments: p
            .and_then(|p| p.get("segments"))
            .and_then(|t| serde_json::from_value(t.clone()).ok()),
        segment: p.and_then(|p| {
            let s = p.get("segment")?;
            let w = p["window"].as_array()?;
            Some(crate::drafts::SegmentRow {
                path: s["path"].as_str()?.to_string(),
                depth: 0,
                s: w.first()?.as_i64()?,
                e: w.get(1)?.as_i64()?,
                problems: s["issues"].as_array().map_or(0, |a| a.len()),
            })
        }),
    }
}

/// The buses of a decode document's part (`decode::part`'s result: {"buses": [{protocol, pins, result, ...}]}),
/// each a claim as declared, after those found on the other lines (its `rest`, an analysis document:
/// `job::DecodeWork`), whose places what is told of them names.
pub fn from_decode(mut part_doc: Value, line_names: &[String]) -> Analysis {
    let rate = rate_of(&part_doc);
    let rest = part_doc.get_mut("rest").map(Value::take);
    let declared: Vec<Claim> = part_doc["buses"]
        .as_array_mut()
        .map(|bs| {
            bs.iter_mut()
                .filter(|b| b["decoded"].as_bool() != Some(false))
                .map(|b| claim_of(b, "pins", &["layers", "result"], Verdict::Declared, line_names, rate))
                .collect()
        })
        .unwrap_or_default();
    let mut a = match rest {
        // (a document of one part)
        Some(doc) => from_document(doc, 0, line_names),
        None => Analysis {
            claims: vec![],
            origin: Origin::Decode,
            error: None,
            relations: vec![],
            findings: vec![],
            other_lines: vec![],
            tables: vec![],
            segments: None,
            segment: None,
        },
    };
    a.origin = Origin::Decode;
    a.claims.extend(declared);
    a
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_part_s_message_in_short() {
        let short = |it: Value| item_text(&it).1;
        let time =
            json!({"read": "Seconds", "time": "2026-12-27 15:31:05", "text": "read the time: 2026-12-27 15:31:05"});
        assert_eq!(short(time), "15:31:05");
        let i3c = |kind: &str, rw: &str, text: &str| json!({"kind": kind, "addr": 8, "rw": rw, "text": text});
        assert_eq!(short(i3c("transfer", "read", "0x08 read 12 34")), "R 0x08");
        assert_eq!(short(i3c("transfer", "write", "0x08 write 12")), "W 0x08");
        assert_eq!(
            short(i3c("give", "read", "0x09 is given to 0123, BCR 00, DCR 00")),
            "give 0x09"
        );
        let values = json!([{"name": "CO2", "value": 612.5, "unit": "ppm"}]);
        assert_eq!(
            short(json!({"response_to": "read", "values": values, "text": "read: CO2 612.5 ppm"})),
            "612.5 ppm"
        );
        assert_eq!(
            short(json!({"read": "WHO_AM_I", "value": "68", "text": "read WHO_AM_I: 68"})),
            "WHO_AM_I"
        );
        assert_eq!(
            short(json!({"command": "TEXT", "text": "\"Hello, World!\""})),
            "\"Hello"
        );
        // (whom it is of is in every message: left out)
        assert_eq!(
            short(json!({"unit": 1, "text": "unit 1: register 5 written"})),
            "register"
        );
        assert_eq!(short(json!({"unit": 1, "text": "unit 1: read coils 1 to 9"})), "read");
        assert_eq!(
            short(json!({"channel": 1, "text": "ch 1 C4 on, velocity 100"})),
            "C4 on"
        );
    }

    #[test]
    fn the_parts_of_a_bus_by_their_addresses() {
        let d = json!([
            {"device": "SHT30", "level": "identified", "evidence": {"address": 0x44}},
            {"device": "candidates", "level": "address_only", "evidence": {"address": 0x29, "chips": ["VL53L0X"]}},
            {"device": "SPI NOR flash", "level": "identified", "evidence": {}},
        ]);
        let got: Vec<(String, bool)> = parts_of(Some(&d)).iter().map(|p| (p.text(), p.known)).collect();
        assert_eq!(
            got,
            [
                ("SPI NOR flash".into(), true),
                ("VL53L0X 0x29".into(), false),
                ("SHT30 0x44".into(), true)
            ]
        );
        // (beside a final reading)
        let short = json!([{"device": "SHT30", "level": "identified", "address": 0x44}]);
        assert_eq!(parts_of(Some(&short))[0].text(), "SHT30 0x44");
        // behind a switch: its channel too
        let at = |c: i64| json!({"channel": c, "switch": 0x70});
        let two = json!([{"device": "SHT30", "level": "identified", "address": 0x44, "behind": at(5)},
                         {"device": "SHT30", "level": "identified", "evidence": {"address": 0x44, "behind": at(0)}}]);
        let two: Vec<String> = parts_of(Some(&two)).iter().map(Part::text).collect();
        assert_eq!(two, ["SHT30 0x44 ch 0", "SHT30 0x44 ch 5"]);
        assert!(parts_of(None).is_empty());
    }

    #[test]
    fn who_does_not_answer_on_a_bus() {
        let on =
            |protocol: &str, params: Value, layers: Value| unanswered(protocol, &params, layers.as_object().unwrap());
        let of = |protocol: &str, layers: Value| on(protocol, json!({}), layers);
        let can = |acks: &[bool]| json!({"frames": acks.iter().map(|a| json!({"s": 1, "id": 5, "ack": a})).collect::<Vec<_>>()});
        assert_eq!(of("can", can(&[false, false])), Some(Unanswered::Frames(2)));
        assert_eq!(of("can", can(&[false, true])), None);
        let i2c = |t: &[(i64, bool)]| {
            let rows: Vec<Value> = t
                .iter()
                .map(|(a, k)| json!({"s": 1, "addr": a, "addr_ack": k}))
                .collect();
            json!({ "transactions": rows })
        };
        // (an address that answers later, an EEPROM done writing, is there)
        let some = of("i2c", i2c(&[(0x48, false), (0x50, false), (0x48, false), (0x50, true)]));
        assert_eq!(some, Some(Unanswered::Addresses(vec![0x48])));
        assert_eq!(of("i2c", i2c(&[(0x50, true)])), None);
        // (a scan of the bus)
        let scan: Vec<(i64, bool)> = (8..120).map(|a| (a, a == 0x50)).collect();
        assert_eq!(of("i2c", i2c(&scan)), None);
        assert_eq!(of("uart", can(&[false])), None);
        // (a chip with no address: by its name)
        let tm = |t: &[(i64, bool)]| on("i2c", json!({"device": "TM1637"}), i2c(t));
        let silent = tm(&[(1, false), (0x78, false)]);
        assert_eq!(silent, Some(Unanswered::Device("TM1637".into())));
        assert_eq!(silent.unwrap().text(crate::text::Lang::En), "no answer from TM1637");
        assert_eq!(tm(&[(1, true), (0x78, false)]), None);
    }

    #[test]
    fn a_can_frame_broken_by_an_error_flag_is_among_the_frames() {
        let frame = |s: i64, id: i64| serde_json::json!({"s": s, "e": s + 90, "id": id, "ide": 0, "dlc": 1, "data": "07", "ack": true, "ok": true});
        for key in ["layers", "result"] {
            let mut claim =
                serde_json::json!({"protocol": "can", "verdict": "confirmed", "score": 0.99, "roles": {"data": "RX"}});
            claim[key] = serde_json::json!({
                "frames": [frame(100, 0x120), frame(400, 0x2a4)],
                "errors": [{"s": 250, "e": 300, "id": 0x2a4, "ide": 0, "ok": false, "error": "data"}]
            });
            let doc =
                serde_json::json!({"capture": {"tick_hz": [1_000_000, 1]}, "parts": [{"part": 0, "claims": [claim]}]});
            let c = from_document(doc.clone(), 0, &["RX".into()]).claims.remove(0);
            assert_eq!(c.items, [("frames".to_string(), 2)].into_iter().collect());
            assert_eq!(c.layers.len(), 1);
            let t = &c.layers[0].track;
            let texts: Vec<&str> = (0..t.items().len()).map(|i| t.text(i)).collect();
            assert_eq!(texts, ["0x120 07", "0x2a4 ERROR", "0x2a4 07"]);
            assert_eq!((t.item(1).status, t.item(1).e), (Status::Error, 301));
        }
    }

    #[test]
    fn an_swd_packet_is_written_as_a_debugger_writes_it() {
        let it = serde_json::json!({"a": 3, "ack": "FAULT", "apndp": "DP", "data": null, "rnw": "W", "s": 1, "e": 2});
        assert_eq!(item_text(&it), ("DP W TARGETSEL FAULT".into(), "FAULT".into()));
        let it = serde_json::json!({"a": 0, "ack": "NONE", "answered": false, "apndp": "DP", "data": null, "rnw": "R"});
        assert_eq!(item_text(&it), ("DP R DPIDR no answer".into(), "no answer".into()));
        let it = serde_json::json!({"a": 1, "ack": "OK", "apndp": "AP", "data": 305419896, "rnw": "R"});
        assert_eq!(item_text(&it), ("AP R 0x04 0x12345678".into(), "AR 4".into()));
    }

    #[test]
    fn a_uart_s_character_and_byte_are_written_as_themselves() {
        let it = serde_json::json!({"s": 1000, "value": 72, "ok": true});
        assert_eq!(item_text(&it), ("'H'".into(), "H".into()));
        let odd = serde_json::json!({"s": 1000, "value": 72, "ok": true, "parity_ok": false});
        assert_eq!(item_text(&odd), ("'H'".into(), "H".into()));
        assert_eq!((status_of(&it), status_of(&odd)), (Status::Ok, Status::Error));
        let (card, phy) = (
            serde_json::json!({"cmd": "CMD0", "r1": null, "answered": false}),
            serde_json::json!({"op": "R", "phy": 4, "answered": false}),
        );
        assert_eq!((status_of(&card), status_of(&phy)), (Status::Error, Status::Note));
        let it = serde_json::json!({"s": 1000, "value": 10, "ok": true});
        assert_eq!(item_text(&it), ("\\n".into(), "\\n".into()));
        let it = serde_json::json!({"s": 1000, "value": 27, "ok": true});
        assert_eq!(item_text(&it), ("0x1b".into(), "1b".into()));
        let it = serde_json::json!({"s": 1000, "e": 1100, "hex": "48"});
        assert_eq!(item_text(&it), ("48".into(), "48".into()));
        // another item with a value keeps its fields
        let it = serde_json::json!({"s": 1, "value": 3, "ok": true, "kind": "x"});
        assert!(item_text(&it).0.contains("kind=x"));
    }
    use serde_json::json;

    #[test]
    fn a_document_read_into_claims_and_layers() {
        let doc = json!({"parts": [{"part": 0, "claims": [{
            "protocol": "i2c", "verdict": "likely", "score": 0.8, "roles": {"scl": "D0", "sda": "D1"},
            "layers": {
                "transactions": [
                    {"s": 100, "e": 199, "addr": 80, "rw": "write", "addr_ack": true, "bytes": "0a0b"},
                    {"s": 300, "e": 399, "addr": 72, "rw": "read", "addr_ack": false, "bytes": ""}
                ],
                "bits": {"s": [100, 110, 120], "e": [109, 119, 129], "bit": [1, 0, 1]},
                "frames": [{"s": 100, "e": 150, "byte": 160, "ack": true, "restored": [3]}]
            },
            "uninterpreted": [{"s": 500, "e": 600, "edges": 7}]
        }]}]});
        let a = from_document(doc.clone(), 0, &["D0".into(), "D1".into()]);
        assert_eq!(a.claims.len(), 1);
        let c = &a.claims[0];
        assert_eq!(c.anchor.as_deref(), Some("D1"));
        assert_eq!(c.verdict, Verdict::Likely);
        let names: Vec<&str> = c.layers.iter().map(|l| l.name.as_str()).collect();
        // what was read first (the final reading), the reading's framing after it
        assert_eq!(names, ["transactions", "frames", "bits"]);
        let tr = &c.layers[0];
        assert_eq!(tr.track.text(0), "W 0x50 0a 0b");
        assert_eq!(tr.track.item(1).status, Status::Note);
        assert_eq!(tr.track.item(0).e, 200);
        assert!(matches!(c.layers[2].rows, Rows::Bits(_)));
        assert_eq!(c.layers[2].value(1)["bit"], json!(0));
        let conf = c.confidence();
        assert_eq!((conf.unread, conf.restored), (1, 1));
        assert_eq!(c.layers[1].track.item(0).status, Status::Warn);
        // the summary's items: the result final mode gives (an I2C's transactions), not every layer
        assert_eq!(c.items, [("transactions".to_string(), 2)].into_iter().collect());
    }

    #[test]
    fn a_uart_s_lines_as_rows_timed_by_its_bytes_and_its_items_the_lines() {
        // "OK\r\n" twice at 1000 baud, 10 ticks a bit at 10 kHz: a character 100 ticks
        let doc = json!({"capture": {"tick_hz": [10000, 1]}, "parts": [{"part": 0, "claims": [{
            "protocol": "uart", "verdict": "confirmed", "score": 1.0, "roles": {"data": "RX"},
            "params": {"baud": 1000.0},
            "layers": {
                "bytes": {"s": [0, 100, 200, 300, 1000, 1100, 1200, 1300], "hex": "4f4b0d0a4f4b0d0a"},
                "lines": ["OK", "OK"],
                "chars": [{"s": 0, "e": 99, "value": 79, "ok": true}]
            }
        }]}]});
        let a = from_document(doc.clone(), 0, &["RX".into()]);
        let c = &a.claims[0];
        assert_eq!(c.items, [("lines".to_string(), 2)].into_iter().collect());
        let l = c
            .layers
            .iter()
            .find(|l| l.name == "lines")
            .expect("the lines as a layer");
        assert_eq!(l.len(), 2);
        assert_eq!(l.track.text(1), "OK");
        assert_eq!((l.track.item(1).s, l.track.item(1).e), (1000, 1400));
    }

    /// A flash's rows: its commands, their parts, and only then each line's bits by themselves.
    #[test]
    fn a_flash_s_commands_and_their_parts_stand_before_its_transfers() {
        let part = |s: i64, kind: &str, v: &str| json!({"s": s, "e": s + 10, "kind": kind, "value": v});
        let doc = json!({"parts": [{"part": 0, "claims": [{
            "protocol": "spi", "verdict": "confirmed", "score": 1.0,
            "roles": {"clk": "C", "cs": "S", "data0": "IO0", "data1": "IO1"},
            "layers": {
                "commands": [{"s": 0, "e": 40, "command": "eb", "name": "QUAD_IO_READ", "lines": "1-4-4",
                              "address": "001000", "data": "4865", "ok": true}],
                "phases": [part(0, "command", "eb"), part(10, "address", "001000"), part(20, "data", "48"),
                           part(30, "data", "65")],
                "transfers": [{"s": 0, "e": 40, "IO0": "eb", "IO1": "ff"}]
            }
        }]}]});
        let a = from_document(doc.clone(), 0, &["C".into(), "S".into(), "IO0".into(), "IO1".into()]);
        let names: Vec<&str> = a.claims[0].layers.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, ["commands", "phases", "transfers"]);
        assert_eq!(a.claims[0].layers[0].track.text(0), "QUAD_IO_READ 0x001000 48 65");
        assert_eq!(a.claims[0].layers[1].track.text(2), "48");
    }

    fn line_spans(a: &Analysis) -> Vec<(String, Tick, Tick)> {
        let l = a.claims[0]
            .layers
            .iter()
            .find(|l| l.name == "lines")
            .expect("the lines as a layer");
        (0..l.len())
            .map(|i| (l.track.text(i).to_string(), l.track.item(i).s, l.track.item(i).e))
            .collect()
    }

    #[test]
    fn a_text_line_s_time_ends_with_its_lf_in_a_decode_of_the_session() {
        // "OK\r\n", a blank "\r\n", "a\rb\n" (a lone CR no line end) and "rest" not ended, at 1000 baud and 10 kHz:
        // a character 100 ticks, back to back; a decode's part as the session makes it, its rate beside it and no
        // blocks (its result only)
        let s: Vec<i64> = (0..14).map(|i| 100 * i).collect();
        let bus = json!({"protocol": "uart", "pins": {"data": "RX"}, "params": {"baud": 1000.0},
            "result": {"bytes": {"s": s, "hex": "4f4b0d0a0d0a610d620a72657374"},
                       "lines": ["OK", "", "a\rb"]}});
        let doc = json!({"part": 0, "rate": 10000.0, "buses": [bus.clone()]});
        let want: Vec<(String, Tick, Tick)> =
            vec![("OK".into(), 0, 400), ("".into(), 400, 600), ("a\rb".into(), 600, 1000)];
        assert_eq!(line_spans(&from_decode(doc.clone(), &["RX".into()])), want);
        // without its rate: a character as long as the shortest step between two bytes
        let doc = json!({"part": 0, "buses": [bus]});
        assert_eq!(line_spans(&from_decode(doc.clone(), &["RX".into()])), want);
    }
}
