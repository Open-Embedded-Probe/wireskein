//! The rows a bus is drawn in under its lines (docs/design.md §6): which of its reading's layers make a row, which
//! are shown, and what a row made of several layers shows at a zoom.
//!
//! A row says what the bus carried. The bits it was read from are no row: each is written on the data line itself,
//! where it was read (`reads::bits_in`), the same for every bus.
//!
//! What was read of a line stands right under that line, whatever the bus (`line_of_row`: an SPI bus's MOSI words under
//! MOSI, its MISO words under MISO); what the bus carried as a whole, under its data line.
//!
//! A bus's rows are its layers, one each, in their order (`analysis::layer_rank`), but for the buses met most, whose
//! layers go together. An I2C bus: "I2C", its transactions, its words and its START / STOP events in one row that
//! follows the zoom (a transaction whose words have room is drawn as its words, "W 0x50", "0x1f", "0x00 NAK", with
//! S / Sr / P at their instants between them; one whose words have not is one box with its summary; closer still,
//! transactions merge into "×N"). An SPI bus: a row for each
//! data line ("SPI MOSI", "SPI MISO"), its words where they have room, what it carried in the transfer as one box
//! where not. A UART of text: "UART", its characters where they have room, its text line as one box where not (the
//! text after its last line's end too, which is no line yet), and "bytes", in hex. An RGB LED strip: "RGB LED", each
//! LED's bytes where they have room, how many LEDs a sending is for as one box where not. The layers themselves, the
//! results lists and the analysis are as they are: only the rows on the waveform are made here.
//!
//! Which rows are shown: the first `Layout::ann_layers` of a bus's rows, less those the user hid
//! (`Layout::hidden_rows`: by the bus's protocol and lines, so the same kind of bus on the next capture has them
//! hidden too). Hidden wins: a row hidden stays hidden whatever the count is, and the count is of the rows before
//! any is hidden. The bus's first row shown says how many are hidden (`Lane::more`).

use crate::analysis::{Claim, Rows};
use crate::ann::{AnnShape, MARK_GAP, MARK_HALF, Status, Tally};
use crate::layout::Layout;
use crate::scene::{AnnBox, LaneContent};
use crate::search::ItemRef;
use crate::{Tick, Viewport};
use serde::{Deserialize, Serialize};

/// A transaction's words are drawn when the narrowest of them is at least this wide, in pixels (room for a byte's
/// two digits); narrower, the transaction is one box.
pub const WORD_PX: f32 = 20.0;
/// As `WORD_PX`, a UART's character (one letter).
pub const CHAR_PX: f32 = 11.0;
/// As `WORD_PX`, an LED of a strip (its three bytes).
pub const LED_PX: f32 = 44.0;

/// Several layers drawn as one row: the coarse one (`over`: transactions), the finer one shown where it has room
/// (`words`) and the events at instants drawn between them (`marks`: START, STOP). Indices of the claim's layers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Merge {
    pub of: Of,
    /// the layer the row's lane is of, one a row (`LaneKind::Ann`): the coarse one's, or its words' where another
    /// row has the same coarse one (an SPI bus's two data lines)
    pub lane: usize,
    pub over: usize,
    pub words: usize,
    pub marks: Option<usize>,
}

/// The buses with a row of several layers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Of {
    I2c,
    /// a data line of an SPI bus: its words under its transfers
    Spi,
    /// a UART's text: its characters under its lines
    Text,
    /// an LED strip's sendings: the LEDs under them
    Leds,
    /// a parallel bus's transfers, what is written to a display on one: each word under them
    Words,
}

impl Merge {
    /// Whether layer `li` is one of the row's.
    pub fn has(&self, li: usize) -> bool {
        li == self.lane || li == self.words || Some(li) == self.marks || (li == self.over && self.of != Of::Spi)
    }
    /// The least width of its finer items to be drawn, in pixels.
    fn room(&self) -> f32 {
        match self.of {
            Of::Text => CHAR_PX,
            Of::Leds => LED_PX,
            Of::I2c | Of::Spi | Of::Words => WORD_PX,
        }
    }
}

/// What a row of a bus shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    /// a layer of the claim, as it is
    Layer(usize),
    /// several layers in one row that follows the zoom; its lane is `Merge::lane`'s
    Merged(Merge),
}

/// A row of a bus.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// what it is hidden by (`HiddenRows::rows`): its layer's name (with its line's after ":" where another layer
    /// has the name: "words:MOSI"),
    pub key: String,
    pub kind: RowKind,
}

/// The rows of a kind of bus the user hid: a bus of this protocol on these lines (`view/layout.json`,
/// docs/wireskein-format.md §5.5).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HiddenRows {
    pub protocol: String,
    /// the bus's lines by name, sorted
    pub lines: Vec<String>,
    /// the rows' keys (`Row::key`)
    pub rows: Vec<String>,
}

/// A bus in any reading of its lines, whatever its place there (`view/layout.json`'s `hidden_buses`,
/// docs/wireskein-format.md §5.5; `follow`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BusId {
    pub protocol: String,
    /// the bus's lines by name, sorted
    pub lines: Vec<String>,
    /// which of the buses of this protocol on these lines it is (0: the first, left out of a file)
    #[serde(default, skip_serializing_if = "is_first")]
    pub nth: usize,
}

/// Which bus a place of a reading is, as a file keeps it beside what names a bus by its place
/// (`view/measures.json`'s `claims`, docs/wireskein-format.md §5.7).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BusAt {
    pub claim: usize,
    #[serde(flatten)]
    pub bus: BusId,
}

fn is_first(nth: &usize) -> bool {
    *nth == 0
}

/// The buses of a reading, by their places.
pub fn ids_of(claims: &[Claim]) -> Vec<BusId> {
    let mut out: Vec<BusId> = vec![];
    for c in claims {
        let mut b = BusId {
            protocol: c.protocol.clone(),
            lines: lines_of(c),
            nth: 0,
        };
        b.nth = (out.iter())
            .filter(|o| o.protocol == b.protocol && o.lines == b.lines)
            .count();
        out.push(b);
    }
    out
}

/// A bus's lines by name, sorted: with its protocol, what its hidden rows are kept by.
pub fn lines_of(c: &Claim) -> Vec<String> {
    let mut v: Vec<String> = c.roles.iter().map(|(_, l)| l.clone()).collect();
    v.sort();
    v.dedup();
    v
}

impl Layout {
    /// The bus at a place of a reading hidden, or shown again.
    pub fn hide_bus(&mut self, claims: &[Claim], claim: usize, hidden: bool) -> Option<()> {
        let b = ids_of(claims).into_iter().nth(claim)?;
        self.find_hidden(claims);
        self.hidden_buses.retain(|x| *x != b);
        if hidden {
            self.hidden_buses.push(b);
        }
        // (the places are the names' now: with no bus hidden, none is taken for an older file's)
        self.hidden_claims.clear();
        self.find_hidden(claims);
        Some(())
    }

    /// Where the buses hidden are in this reading (`hidden_claims`).
    pub fn find_hidden(&mut self, claims: &[Claim]) {
        if claims.is_empty() {
            return;
        }
        let all = ids_of(claims);
        if self.hidden_buses.is_empty() {
            // (as a file written before the buses were named has them: by their places alone)
            self.hidden_buses = (self.hidden_claims.iter())
                .filter_map(|&i| all.get(i).cloned())
                .collect();
        }
        self.hidden_claims = (0..all.len())
            .filter(|&i| self.hidden_buses.contains(&all[i]))
            .collect();
    }

    /// The rows of bus `c` the user hid, by key.
    pub fn hidden_rows_of(&self, c: &Claim) -> &[String] {
        let lines = lines_of(c);
        self.hidden_rows
            .iter()
            .find(|h| h.protocol == c.protocol && h.lines == lines)
            .map(|h| &h.rows[..])
            .unwrap_or(&[])
    }

    /// Row `key` of the kind of bus (its protocol, its lines by name sorted: `lines_of`) hidden or shown again.
    pub fn hide_row(&mut self, protocol: &str, lines: Vec<String>, key: &str, hidden: bool) {
        let at = self
            .hidden_rows
            .iter()
            .position(|h| h.protocol == protocol && h.lines == lines);
        let i = match at {
            Some(i) => i,
            None if hidden => {
                self.hidden_rows.push(HiddenRows {
                    protocol: protocol.to_string(),
                    lines,
                    rows: vec![],
                });
                self.hidden_rows.len() - 1
            }
            None => return,
        };
        let rows = &mut self.hidden_rows[i].rows;
        rows.retain(|r| r != key);
        if hidden {
            rows.push(key.to_string());
        }
        if rows.is_empty() {
            self.hidden_rows.remove(i);
        }
    }
}

/// The rows of a bus made of several layers, first first (none: a bus whose layers are a row each, or one without the
/// layers they are made of).
pub fn merges_of(c: &Claim) -> Vec<Merge> {
    let at = |name: &str| c.layers.iter().position(|l| l.name == name);
    match c.protocol.as_str() {
        "i2c" => at("transactions")
            .zip(at("words"))
            .map(|(over, words)| Merge {
                of: Of::I2c,
                lane: over,
                over,
                words,
                marks: at("conditions").filter(|&i| c.layers[i].track.instant()),
            })
            .into_iter()
            .collect(),
        "spi" => {
            let Some(over) = at("transfers") else {
                return vec![];
            };
            (0..c.layers.len())
                .filter(|&i| c.layers[i].name == "words" && c.layers[i].pin.is_some())
                .map(|words| Merge {
                    of: Of::Spi,
                    lane: words,
                    over,
                    words,
                    marks: None,
                })
                .collect()
        }
        "uart" => at("lines")
            .zip(at("chars"))
            .map(|(over, words)| Merge {
                of: Of::Text,
                lane: over,
                over,
                words,
                marks: None,
            })
            .into_iter()
            .collect(),
        "rgb_led" => at("frames")
            .zip(at("leds"))
            .map(|(over, words)| Merge {
                of: Of::Leds,
                lane: over,
                over,
                words,
                marks: None,
            })
            .into_iter()
            .collect(),
        "parallel" | "lcd8080" => at("transfers")
            .or_else(|| at("writes"))
            .zip(at("words"))
            .map(|(over, words)| Merge {
                of: Of::Words,
                lane: over,
                over,
                words,
                marks: None,
            })
            .into_iter()
            .collect(),
        _ => vec![],
    }
}

/// The row of several layers whose lane is layer `layer`'s (None: that lane is its layer as it is).
pub fn merge_at(c: &Claim, layer: usize) -> Option<Merge> {
    merges_of(c).into_iter().find(|m| m.lane == layer)
}

/// A layer's key among its claim's.
fn key_of(c: &Claim, li: usize) -> String {
    let l = &c.layers[li];
    let pin = l.pin.as_deref();
    match pin.filter(|_| c.layers.iter().any(|o| o.name == l.name && o.pin.as_deref() != pin)) {
        Some(p) => format!("{}:{p}", l.name),
        None => l.name.clone(),
    }
}

/// Every row of a bus, first first.
pub fn rows_of(c: &Claim) -> Vec<Row> {
    let layer = |li: usize| Row {
        key: key_of(c, li),
        kind: RowKind::Layer(li),
    };
    let merges = merges_of(c);
    // (what was found worth a look is framed where it is, `findings`: no row of its own)
    let found = |li: usize| c.layers[li].name == crate::findings::LAYER;
    if merges.is_empty() {
        // how the bus was cut into what it carried (its frames, its stretches of one bit time) is no row where that
        // is, nor a UART's characters where they are the same bytes again (one of no text)
        let bytes = c.layers.iter().any(|l| l.name == "bytes");
        let says_less = |li: usize| {
            let name = c.layers[li].name.as_str();
            let framing = ["frames", "blocks", "bits"].contains(&name);
            framing && crate::analysis::layer_rank(&c.protocol, name) == 3 || bytes && name == "chars"
        };
        let all: Vec<usize> = (0..c.layers.len()).filter(|&li| !found(li)).collect();
        let mut rows: Vec<usize> = all.iter().copied().filter(|&li| !says_less(li)).collect();
        if rows.is_empty() {
            rows = all;
        }
        return rows.into_iter().map(layer).collect();
    }
    // what was read of the bus above (a device's messages, an SD card's), then its rows of several layers; the layers
    // in them, its frames and its stretches of one bit time (in its details) have none of their own
    let mut out = vec![];
    for li in 0..c.layers.len() {
        if let Some(&m) = merges.iter().find(|m| m.lane == li) {
            out.push(Row {
                key: key_of(c, li),
                kind: RowKind::Merged(m),
            });
        } else if !merges.iter().any(|m| m.over == li || m.has(li))
            && !["frames", "conditions", "blocks"].contains(&c.layers[li].name.as_str())
            && !found(li)
        {
            out.push(layer(li));
        }
    }
    out
}

/// The line a row of a bus stands under, by its name: the one it was read of (an SPI bus's MISO words, under MISO),
/// else, for what the bus carried as a whole, its data line.
pub fn line_of_row<'a>(c: &'a Claim, r: &Row) -> Option<&'a str> {
    let li = match r.kind {
        RowKind::Layer(li) => li,
        RowKind::Merged(m) => m.words,
    };
    c.layers[li].pin.as_deref().or(c.anchor.as_deref())
}

/// A bus's layers in the order of its rows on the waveform (a results list offers them so): a row of several layers
/// as the zoom goes through them, the coarse one first (a UART's text lines, its characters; then its bytes), and
/// after the rows what has none.
pub fn layers_in_order(c: &Claim) -> Vec<usize> {
    let mut out = vec![];
    for r in rows_of(c) {
        match r.kind {
            RowKind::Layer(li) => out.push(li),
            RowKind::Merged(m) => out.extend([Some(m.over), Some(m.words), m.marks].into_iter().flatten()),
        }
    }
    out.extend(0..c.layers.len());
    let mut seen = std::collections::HashSet::new();
    out.retain(|li| seen.insert(*li));
    out
}

/// A bus's rows as the screen has them: the first `ann_layers` of them less those hidden by the user (hidden
/// wins), and how many of those the user hid.
pub fn shown_of(c: &Claim, layout: &Layout) -> (Vec<Row>, usize) {
    let hidden = layout.hidden_rows_of(c);
    let mut more = 0;
    let rows = rows_of(c)
        .into_iter()
        .take(layout.ann_layers)
        .filter(|r| {
            let h = hidden.contains(&r.key);
            more += h as usize;
            !h
        })
        .collect();
    (rows, more)
}

/// A row of a bus as a place that lists them shows it (the bus's details: a tick each).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct BusRow {
    pub key: String,
    /// in words: "text lines", "bytes"; an I2C bus's one row by the bus, "I2C"
    pub label: String,
    pub shown: bool,
}

/// What a row of several layers is called: the bus ("I2C", "UART"), and of an SPI bus's the data line's role
/// ("MOSI"), or its name where which of the two it is was not told ("D3", not "DATA0").
fn merged_name(c: &Claim, m: Merge) -> (String, Option<String>) {
    let line = c.layers[m.words].pin.as_deref().filter(|_| m.of == Of::Spi).map(|p| {
        let role = c
            .roles
            .iter()
            .find(|(r, l)| l == p && matches!(r.as_str(), "mosi" | "miso"));
        role.map_or_else(|| p.to_string(), |(r, _)| r.to_uppercase())
    });
    (crate::lane_info::protocol_name(&c.protocol), line)
}

/// The label of the lane of a row of several layers: "I2C", "UART", "SPI MOSI".
pub fn merged_label(c: &Claim, m: Merge) -> String {
    match merged_name(c, m) {
        (p, Some(l)) => format!("{p} {l}"),
        (p, None) => p,
    }
}

/// The label of a row of bus `c` beside its fellows (the protocol left out: they are under the bus's name).
pub fn row_label(c: &Claim, r: &Row, lang: crate::text::Lang) -> String {
    match r.kind {
        RowKind::Merged(m) => merged_name(c, m)
            .1
            .unwrap_or_else(|| crate::lane_info::protocol_name(&c.protocol)),
        RowKind::Layer(li) => {
            let l = &c.layers[li];
            let name = crate::lane_info::layer_name(&l.name, lang);
            match r.key.split_once(':') {
                Some((_, pin)) => format!("{name} {pin}"),
                None => name,
            }
        }
    }
}

/// Whether a transaction's words are drawn in view `vp` (else the transaction as one box): it has words and the
/// narrowest has its room (`Merge::room`). The words' indices.
fn words_shown(c: &Claim, m: Merge, tx: usize, vp: &Viewport) -> Option<std::ops::Range<usize>> {
    let it = c.layers[m.over].track.item(tx);
    let words = &c.layers[m.words].track;
    let r = words.range(it.s, it.e + 1);
    let items = &words.items()[r.clone()];
    // (those of this transaction alone)
    let a = r.start + items.iter().position(|w| w.s >= it.s)?;
    let b = r.start + items.iter().rposition(|w| w.e <= it.e + 1)? + 1;
    if a >= b {
        return None;
    }
    roomy(words, a..b, vp, m.room()).then_some(a..b)
}

/// Whether each of `items` of track `t` is `room` pixels wide in view `vp`.
fn roomy(t: &crate::ann::Track, items: std::ops::Range<usize>, vp: &Viewport, room: f32) -> bool {
    let px = vp.x_of(1.0) - vp.x_of(0.0);
    let v = &t.items()[items];
    let (Some(a), Some(b)) = (v.first(), v.last()) else {
        return false;
    };
    // (the narrowest is no wider than the mean: a long transfer seen whole is told without going through it)
    (b.e - a.s) as f32 * px >= room * v.len() as f32 && v.iter().all(|w| (w.e - w.s) as f32 * px >= room)
}

/// The words of a UART's text after its last line's end: no line yet (a prompt, a line cut by the recording's end),
/// so of no item of the coarse layer (`merged_content` draws them all the same). None: none.
fn tail_of(c: &Claim, m: Merge) -> Option<std::ops::Range<usize>> {
    if m.of != Of::Text {
        return None;
    }
    let (over, words) = (&c.layers[m.over].track, &c.layers[m.words].track);
    let end = over.items().last()?.e;
    // (a line's end is its LF's frame's, estimated: a word that starts a little before it is the next's)
    let a = words.items().partition_point(|w| (w.s + w.e) / 2 < end);
    (a < words.len()).then_some(a..words.len())
}

/// `t` in `room` pixels: whole, or its beginning with "…" after it; None where not even that says anything.
fn clip(t: &str, room: f32, char_px: f32) -> Option<String> {
    let max = ((room - 4.0) / char_px.max(1.0)).floor().max(0.0) as usize;
    if t.chars().nth(max).is_none() {
        return Some(t.to_string());
    }
    (max >= 4).then(|| t.chars().take(max - 1).chain(['…']).collect())
}

/// A UART's line `i` as its row writes it: its text (no more of it than has room), a control character in it by its
/// name, and the end it has on the wire, `\n` or `\r\n` (the line's own text is without it).
fn line_text(c: &Claim, m: Merge, i: usize, room: f32, char_px: f32) -> String {
    let (lines, words) = (&c.layers[m.over].track, &c.layers[m.words].track);
    let n = (room / char_px.max(1.0)).max(0.0) as usize + 2;
    let mut out = String::new();
    for ch in lines.text(i).chars().take(n) {
        match crate::analysis::control_name(ch) {
            Some(name) => out.push_str(name),
            None => out.push(if ch.is_control() { ' ' } else { ch }),
        }
    }
    let it = lines.item(i);
    let last = words.items().partition_point(|w| w.s <= it.e);
    let first = words.items()[..last].partition_point(|w| w.s < it.s);
    if last > first && words.short(last - 1) == "\\n" {
        if last - first > 1 && words.short(last - 2) == "\\r" {
            out.push_str("\\r");
        }
        out.push_str("\\n");
    }
    out
}

/// What item `i` of the coarse layer says as one box, where the row writes its own: of an SPI bus what the row's data
/// line carried ("9f 00 00 00"), of a UART its text; as much as `room` has. None: the layer's own text.
fn over_text(c: &Claim, m: Merge, i: usize, room: f32, char_px: f32) -> Option<Option<String>> {
    match m.of {
        Of::I2c | Of::Leds => None,
        Of::Words => Some(clip(c.layers[m.over].track.text(i), room, char_px)),
        Of::Text => Some(clip(&line_text(c, m, i, room, char_px), room, char_px)),
        Of::Spi => {
            let Rows::Json(rows) = &c.layers[m.over].rows else {
                return None;
            };
            let hex = rows.get(i)?.get(c.layers[m.words].pin.as_deref()?)?.as_str()?;
            if !hex.is_ascii() {
                return None;
            }
            // (no more of a long transfer than has room)
            let bytes = (room / char_px.max(1.0) / 3.0).max(0.0) as usize + 2;
            // (a display's: its commands told from what goes with them)
            if let Some(dc) = rows.get(i)?.get("dc").and_then(|v| v.as_str()) {
                return Some(clip(&crate::frame_text::commands_apart(hex, dc, bytes), room, char_px));
            }
            let t: Vec<&str> = (0..hex.len().div_ceil(2).min(bytes))
                .map(|k| &hex[2 * k..(2 * k + 2).min(hex.len())])
                .collect();
            Some(clip(&t.join(" "), room, char_px))
        }
    }
}

/// The ticks whose events (START, STOP) are transaction `i`'s: from halfway to the one before to halfway to the one
/// after (a transaction's own span may begin after its START and end before its STOP).
fn events_span(tx: &crate::ann::Track, i: usize) -> (Tick, Tick) {
    let it = tx.item(i);
    let lo = match i.checked_sub(1) {
        Some(p) => (tx.item(p).e + it.s) / 2,
        None => Tick::MIN / 2,
    };
    let hi = match tx.items().get(i + 1) {
        Some(n) => (it.e + n.s) / 2,
        None => Tick::MAX / 2,
    };
    (lo, hi)
}

/// An I2C word as the row writes it (its full and short text): the word after a START or a repeated START is the
/// address with its direction ("W 0x50", "R 0x50"), the others the byte ("0x1f"); "NAK" after one not
/// acknowledged. None: not a word of 9 bits (the layer's own text is used).
fn word_text(c: &Claim, m: Merge, i: usize, address: bool) -> Option<(String, String)> {
    if m.of != Of::I2c {
        return None;
    }
    let Rows::Json(rows) = &c.layers[m.words].rows else {
        return None;
    };
    let v = rows.get(i)?.get("value")?.as_u64().filter(|v| *v < 0x200)?;
    let (b, ack) = (v >> 1, v & 1 == 0);
    let (nak, bang) = if ack { ("", "") } else { (" NAK", "!") };
    // (a chip's with no address: every one a byte)
    let addressed = match &c.layers[m.over].rows {
        Rows::Json(over) => over.first().is_none_or(|t| t.get("addr").is_some()),
        _ => true,
    };
    Some(if address && addressed {
        let d = if b & 1 == 1 { 'R' } else { 'W' };
        (format!("{d} 0x{:02x}{nak}", b >> 1), format!("{d}{:02x}{bang}", b >> 1))
    } else {
        (format!("0x{b:02x}{nak}"), format!("{b:02x}{bang}"))
    })
}

fn fit(full: &str, short: &str, room: f32, char_px: f32) -> Option<String> {
    let fits = |t: &str| t.chars().count() as f32 * char_px <= room - 4.0;
    if fits(full) {
        Some(full.to_string())
    } else if !short.is_empty() && fits(short) {
        Some(short.to_string())
    } else {
        None
    }
}

/// A row of several layers (an I2C bus's one row, an SPI bus's data line, a UART's text) in view `vp`: each transaction as its words where they have room (with the START and
/// STOP events at their instants), as one box where not, merged where closer still. `mark(layer, row)`: whether
/// the item is a search's hit and whether it is the one chosen. Each box says the layer its item is of
/// (`AnnBox::layer`).
pub fn merged_content(
    c: &Claim,
    m: Merge,
    vp: &Viewport,
    char_px: f32,
    mark: impl Fn(usize, usize) -> (bool, bool),
) -> LaneContent {
    let tx = &c.layers[m.over].track;
    let words = &c.layers[m.words].track;
    let mut shapes = vec![];
    tx.layout(vp, char_px, &mut shapes);
    let mut out: Vec<AnnBox> = vec![];
    let x = |t: Tick| vp.x_of(t as f64);
    let mut marked: Option<usize> = None;
    for s in &shapes {
        match *s {
            AnnShape::Busy {
                x0,
                x1,
                n,
                status,
                tally,
            } => {
                // (how many: a frontend writes a merge's count as "×N")
                let t = n.to_string();
                out.push(AnnBox {
                    x0,
                    x1,
                    status,
                    text: ((t.len() + 1) as f32 * char_px <= x1 - x0 - 4.0).then_some(t),
                    row: None,
                    count: n,
                    tally,
                    hit: false,
                    selected: false,
                    at: None,
                    layer: None,
                });
            }
            AnnShape::Box {
                x0,
                x1,
                idx,
                fit: f,
                status,
            }
            | AnnShape::Mark {
                x: x0,
                room: x1,
                idx,
                fit: f,
                status,
            } => {
                let i = idx as usize;
                let Some(r) = words_shown(c, m, i, vp) else {
                    let text = over_text(c, m, i, x1 - x0, char_px).unwrap_or_else(|| tx.said(i, f));
                    let (hit, selected) = mark(m.over, i);
                    out.push(AnnBox {
                        x0,
                        x1,
                        status,
                        text,
                        row: Some(i),
                        count: 1,
                        tally: Tally::of(status),
                        hit,
                        selected,
                        at: None,
                        layer: None,
                    });
                    continue;
                };
                let it = *tx.item(i);
                // its START / STOP events, at their instants: those nearer to it than to the transactions beside it
                let (lo, hi) = events_span(tx, i);
                let conds: Vec<(usize, Tick)> = m
                    .marks
                    .map(|mi| {
                        let t = &c.layers[mi].track;
                        t.range(lo, hi)
                            .filter(|&k| marked.is_none_or(|last| k > last))
                            .map(|k| (k, t.item(k).s))
                            .collect()
                    })
                    .unwrap_or_default();
                if let Some(&(k, _)) = conds.last() {
                    marked = Some(k);
                }
                // its words: the first, and the first after a repeated START, the address
                let first = r.start;
                let mut boxes: Vec<AnnBox> = vec![];
                for w in inside(words, r, vp) {
                    let wi = *words.item(w);
                    let (a, b) = (x(wi.s), x(wi.e));
                    if b < 0.0 || a > vp.width {
                        continue;
                    }
                    let after_start = w == first
                        || conds
                            .iter()
                            .any(|&(_, t)| t > it.s + 1 && t <= wi.s && words.item(w - 1).e <= t);
                    let (full, short) = word_text(c, m, w, after_start)
                        .unwrap_or_else(|| (words.text(w).to_string(), words.short(w).to_string()));
                    let (hit, selected) = mark(m.words, w);
                    boxes.push(AnnBox {
                        x0: a,
                        x1: b,
                        status: wi.status,
                        text: fit(&full, &short, b - a, char_px),
                        row: Some(w),
                        count: 1,
                        tally: Tally::of(wi.status),
                        hit,
                        selected,
                        at: None,
                        layer: Some(m.words),
                    });
                }
                if let Some(mi) = m.marks {
                    let t = &c.layers[mi].track;
                    for &(k, at) in &conds {
                        let cx = x(at);
                        if cx < -MARK_HALF || cx > vp.width + MARK_HALF {
                            continue;
                        }
                        // (its letter is put beside it once every box is there: `letters`)
                        let st = t.item(k).status;
                        let (hit, selected) = mark(mi, k);
                        out.push(AnnBox {
                            x0: cx - MARK_HALF,
                            x1: cx + MARK_HALF,
                            status: st,
                            text: Some(t.short(k).to_string()).filter(|s| !s.is_empty()),
                            row: Some(k),
                            count: 1,
                            tally: Tally::of(st),
                            hit,
                            selected,
                            at: Some(cx),
                            layer: Some(mi),
                        });
                    }
                }
                out.extend(boxes);
            }
        }
    }
    if let Some(r) = tail_of(c, m) {
        tail(c, m, r, vp, char_px, &mark, &mut out);
    }
    out.sort_by(|a, b| a.x0.total_cmp(&b.x0));
    letters(&mut out, vp.width, char_px);
    LaneContent::Ann(out)
}

/// Those of `items` of track `t` that are in view `vp`.
fn inside(t: &crate::ann::Track, items: std::ops::Range<usize>, vp: &Viewport) -> std::ops::Range<usize> {
    let v = t.range(vp.t0.floor() as Tick, vp.t1().ceil() as Tick);
    let a = v.start.max(items.start);
    a..v.end.min(items.end).max(a)
}

/// The text after a UART's last line's end (`tail_of`) on its row: its characters where they have room, one box with
/// the text where not (its item the first character).
fn tail(
    c: &Claim,
    m: Merge,
    r: std::ops::Range<usize>,
    vp: &Viewport,
    char_px: f32,
    mark: &impl Fn(usize, usize) -> (bool, bool),
    out: &mut Vec<AnnBox>,
) {
    let words = &c.layers[m.words].track;
    let x = |t: Tick| vp.x_of(t as f64).clamp(-1.0, vp.width + 1.0);
    let mut put = |a: Tick, b: Tick, i: usize, status: Status, text: &dyn Fn(f32) -> Option<String>| {
        let (x0, x1) = (x(a), x(b).max(x(a) + 1.0));
        if x1 <= 0.0 || x0 >= vp.width {
            return;
        }
        let (hit, selected) = mark(m.words, i);
        out.push(AnnBox {
            x0,
            x1,
            status,
            text: text(x1 - x0),
            row: Some(i),
            count: 1,
            tally: Tally::of(status),
            hit,
            selected,
            at: None,
            layer: Some(m.words),
        });
    };
    if roomy(words, r.clone(), vp, m.room()) {
        for i in inside(words, r, vp) {
            let it = *words.item(i);
            put(it.s, it.e, i, it.status, &|room| {
                fit(words.text(i), words.short(i), room, char_px)
            });
        }
        return;
    }
    let status = words.items()[r.clone()].iter().map(|w| w.status).max();
    put(
        words.item(r.start).s,
        words.item(r.end - 1).e,
        r.start,
        status.unwrap_or(Status::Ok),
        &|room| {
            // (a control character by its name, one without as a space; no more characters than have room)
            let n = (room / char_px.max(1.0)).max(0.0) as usize + 2;
            let one = |i: usize| {
                let s = words.short(i);
                let whole = s.chars().count() == 1 || s.starts_with('\\');
                if whole { s } else { " " }
            };
            clip(&r.clone().take(n).map(one).collect::<String>(), room, char_px)
        },
    );
}

/// The events' letters (S, Sr, P) put beside their marks where there is room between the boxes around: right of
/// the mark (`AnnBox::text_span`), or left of it (a START's first: its first word begins right after it, and
/// nothing is before it); none where neither side has room (its name is under the pointer).
fn letters(out: &mut [AnnBox], width: f32, char_px: f32) {
    for j in 0..out.len() {
        let (Some(cx), Some(t)) = (out[j].at, out[j].text.clone()) else {
            continue;
        };
        let need = t.chars().count() as f32 * char_px * crate::scene::MARK_TEXT_SLACK + 4.0;
        let lo = out[..j].iter().map(|b| b.x1).fold(0.0, f32::max);
        let hi = out[j + 1..].iter().map(|b| b.x0).fold(width, f32::min);
        let right = hi - (cx + MARK_HALF + MARK_GAP) >= need;
        let left = (cx - MARK_HALF - MARK_GAP) - lo >= need;
        let b = &mut out[j];
        if right && !(left && t == "S") {
            b.x1 = cx + MARK_HALF + MARK_GAP + need;
        } else if left {
            b.x0 = cx - MARK_HALF - MARK_GAP - need;
        } else {
            b.text = None;
        }
    }
}

/// The item of layer `layer`'s lane of bus `c` (claim `claim`) at tick `t` in view `vp`, as the lane is drawn: of
/// a row of several layers, the event within reach, else the word under it where the words are drawn, else the
/// transaction; of another lane, its layer's item.
pub fn hit(c: &Claim, claim: usize, layer: usize, t: Tick, vp: &Viewport) -> Option<ItemRef> {
    let of = |layer: usize, row: usize| ItemRef { claim, layer, row };
    let Some(m) = merge_at(c, layer) else {
        return c.layers.get(layer)?.track.hit(t).map(|row| of(layer, row));
    };
    let layer = m.over;
    let px = vp.x_of(1.0) - vp.x_of(0.0);
    let txs = &c.layers[layer].track;
    // an event within reach, where its transaction's words are drawn (a START stands before its first word)
    if let Some(mi) = m.marks {
        let reach = (MARK_HALF / px.max(1e-9)).ceil() as Tick;
        let tr = &c.layers[mi].track;
        let near = tr
            .range(t - reach, t + reach + 1)
            .min_by_key(|&k| (tr.item(k).s - t).abs());
        if let Some(k) = near {
            let at = tr.item(k).s;
            // (the transaction that starts last at or before it, or the one after)
            let before = txs.index_at(at);
            let after = before.map_or(0, |i| i + 1);
            let of_tx = before
                .into_iter()
                .chain((after < txs.len()).then_some(after))
                .find(|&i| {
                    let (lo, hi) = events_span(txs, i);
                    lo <= at && at < hi
                });
            if of_tx.is_some_and(|i| words_shown(c, m, i, vp).is_some()) {
                return Some(of(mi, k));
            }
        }
    }
    let Some(tx) = txs.hit(t) else {
        // (a UART's text after its last line's end)
        let r = tail_of(c, m)?;
        let words = &c.layers[m.words].track;
        let i = words.hit(t).filter(|i| r.contains(i));
        if roomy(words, r.clone(), vp, m.room()) {
            return i.map(|i| of(m.words, i));
        }
        let span = words.item(r.start).s..words.item(r.end - 1).e;
        return span.contains(&t).then(|| of(m.words, r.start));
    };
    if words_shown(c, m, tx, vp).is_none() {
        return Some(of(layer, tx));
    }
    Some(match c.layers[m.words].track.hit(t) {
        Some(w) => of(m.words, w),
        None => of(layer, tx),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// "OK\r\n" and a prompt, "> ", at 1000 baud and 10 kHz: a character 100 ticks.
    fn prompt() -> Claim {
        let text = b"OK\r\n> ";
        let s = [0, 100, 200, 300, 1000, 1100];
        let hex: String = text.iter().map(|b| format!("{b:02x}")).collect();
        let chars: Vec<_> = text
            .iter()
            .zip(s)
            .map(|(b, s)| json!({"s": s, "value": b, "ok": true}))
            .collect();
        let doc = json!({"capture": {"tick_hz": [10000, 1]}, "parts": [{"part": 0, "claims": [{
            "protocol": "uart", "verdict": "confirmed", "score": 1.0, "roles": {"data": "RX"},
            "params": {"baud": 1000.0, "L": 10},
            "layers": {"bytes": {"s": s, "hex": hex}, "lines": ["OK"], "chars": chars,
                       "blocks": [{"s": 0, "e": 1200, "unit_samples": 10.0}]}
        }]}]});
        crate::analysis::from_document(doc.clone(), 0, &["RX".into()])
            .claims
            .remove(0)
    }

    fn view(t0: f64, ticks: f64) -> Viewport {
        Viewport::new(t0, ticks / 1000.0, 1000.0)
    }

    #[test]
    fn a_uart_s_text_not_ended_by_a_line_is_on_its_row_too() {
        let c = prompt();
        let keys: Vec<String> = rows_of(&c).into_iter().map(|r| r.key).collect();
        assert_eq!(
            keys,
            ["lines", "bytes"],
            "its characters in its one row, its stretch in its details"
        );
        let m = merges_of(&c)[0];
        let row = |vp: &Viewport| -> Vec<(Option<usize>, Option<usize>, Option<String>)> {
            match merged_content(&c, m, vp, 7.0, |_, _| (false, false)) {
                LaneContent::Ann(b) => b.into_iter().map(|b| (b.layer, b.row, b.text)).collect(),
                _ => panic!(),
            }
        };
        // room for its characters: each, the prompt's too
        let near = view(-100.0, 1500.0);
        let b = row(&near);
        assert_eq!(b.len(), 6, "{b:?}");
        assert_eq!(b[4], (Some(m.words), Some(4), Some("'>'".into())));
        assert_eq!(
            hit(&c, 0, m.lane, 1150, &near).map(|h| (h.layer, h.row)),
            Some((m.words, 5))
        );
        // none: the line, and the prompt, a box each
        let far = view(-100.0, 20_000.0);
        let b = row(&far);
        assert_eq!(b.len(), 2, "{b:?}");
        assert_eq!((b[0].0, b[0].1), (None, Some(0)));
        assert_eq!((b[1].0, b[1].1), (Some(m.words), Some(4)));
        assert_eq!(
            hit(&c, 0, m.lane, 1150, &far).map(|h| (h.layer, h.row)),
            Some((m.words, 4))
        );
        assert_eq!(hit(&c, 0, m.lane, 700, &far), None, "between them, nothing");
    }

    #[test]
    fn a_uart_s_text_with_no_line_ends_is_text_too() {
        // three commands with nothing after them, each sent in one go
        let doc = |said: &[&str]| {
            let (mut s, mut hex, mut chars) = (vec![], String::new(), vec![]);
            for (k, t) in said.iter().enumerate() {
                for (i, b) in t.bytes().enumerate() {
                    let at = (k * 5000 + i * 100) as i64;
                    s.push(at);
                    hex += &format!("{b:02x}");
                    chars.push(json!({"s": at, "value": b, "ok": true}));
                }
            }
            json!({"capture": {"tick_hz": [10000, 1]}, "parts": [{"part": 0, "claims": [{
                "protocol": "uart", "verdict": "confirmed", "score": 1.0, "roles": {"data": "TX"},
                "params": {"baud": 1000.0, "L": 10},
                "layers": {"bytes": {"s": s, "hex": hex}, "chars": chars,
                           "blocks": [{"s": 0, "e": 9000, "unit_samples": 10.0}]}
            }]}]})
        };
        let of = |said: &[&str]| {
            crate::analysis::from_document(doc(said), 0, &["TX".into()])
                .claims
                .remove(0)
        };
        let c = of(&["AT", "AT+VERSION?", "AT+NAME?"]);
        let l = c.layers.iter().find(|l| l.name == "lines").expect("its text");
        assert_eq!(
            (0..l.len()).map(|i| l.track.text(i)).collect::<Vec<_>>(),
            ["AT", "AT+VERSION?", "AT+NAME?"]
        );
        assert_eq!((l.track.items()[1].s, l.track.items()[1].e), (5000, 6100));
        // (too little to tell, and what is no text)
        for few in [&["AT"][..], &["AT+VERSION?", "\u{1}"]] {
            assert!(of(few).layers.iter().all(|l| l.name != "lines"), "{few:?}");
        }
    }

    #[test]
    fn a_uart_s_line_end_is_written_on_its_row() {
        let c = prompt();
        let m = merges_of(&c)[0];
        // each character by itself
        let near = view(-100.0, 1500.0);
        let LaneContent::Ann(b) = merged_content(&c, m, &near, 7.0, |_, _| (false, false)) else {
            panic!()
        };
        let t: Vec<_> = b.iter().filter_map(|b| b.text.as_deref()).collect();
        assert_eq!(t[..4], ["'O'", "'K'", "\\r", "\\n"]);
        // the line as one box: which end it has
        assert_eq!(line_text(&c, m, 0, 100.0, 7.0), "OK\\r\\n");
        assert_eq!(over_text(&c, m, 0, 60.0, 7.0), Some(Some("OK\\r\\n".into())));
        // its own text stays as it reads (the lists, what is copied)
        assert_eq!(c.layers[m.over].track.text(0), "OK");
    }

    #[test]
    fn an_led_strip_is_one_row_of_its_leds() {
        // 20 MHz, 25 ticks a bit: two LEDs, then two bytes, which are no whole LED; `e` left out: by the bit's time
        for told in [true, false] {
            let frame = |s: i64, bits: i64, data: &str| {
                let mut f = json!({"s": s, "bits": bits, "data": data});
                if told {
                    f["e"] = json!(s + bits * 25);
                }
                f
            };
            let doc = json!({"capture": {"tick_hz": [20_000_000, 1]}, "parts": [{"part": 0, "claims": [{
                "protocol": "rgb_led", "verdict": "confirmed", "score": 1.0, "roles": {"data": "D"},
                "params": {"bit_s": 1.25e-6},
                "layers": {"frames": [frame(100, 48, "ff000000ff00"), frame(5000, 16, "ffee")]}
            }]}]});
            let c = crate::analysis::from_document(doc.clone(), 0, &["D".into()])
                .claims
                .remove(0);
            assert_eq!(c.items, [("frames".to_string(), 2)].into_iter().collect());
            let keys: Vec<String> = rows_of(&c).into_iter().map(|r| r.key).collect();
            assert_eq!(keys, ["frames"]);
            let m = merges_of(&c)[0];
            assert_eq!(merged_label(&c, m), "RGB LED");
            let leds = &c.layers[m.words].track;
            let at = |i: usize| (leds.item(i).s, leds.item(i).e, leds.text(i).to_string());
            assert_eq!(leds.items().len(), 2);
            assert_eq!(
                [at(0), at(1)],
                [(100, 700, "ff 00 00".into()), (700, 1300, "00 ff 00".into())]
            );
            let row = |vp: &Viewport| -> Vec<Option<String>> {
                match merged_content(&c, m, vp, 7.0, |_, _| (false, false)) {
                    LaneContent::Ann(b) => b.into_iter().map(|b| b.text).collect(),
                    _ => panic!(),
                }
            };
            let some = |t: &[&str]| t.iter().map(|t| Some(t.to_string())).collect::<Vec<_>>();
            // (the last sending, no whole LED, is its own box: as wide as it is told to be)
            let mut shown = some(&["ff 00 00", "00 ff 00"]);
            shown.push(told.then(|| "ff ee".to_string()));
            assert_eq!(row(&view(0.0, 6000.0)), shown);
            // from further away how many LEDs (one with no end told lasts to the next: it has the room for more)
            let far = row(&view(0.0, 14_000.0))[0].clone().unwrap();
            assert!(far.starts_with("2 LEDs") && (far == "2 LEDs") == told, "{far}");
        }
    }

    #[test]
    fn an_spi_line_is_called_by_its_role_or_its_name() {
        let doc = |a: &str, b: &str| {
            let word = |pin: &str| json!({"s": 0, "e": 70, "pin": pin, "value": 0x9f});
            json!({"capture": {"tick_hz": [10000, 1]}, "parts": [{"part": 0, "claims": [{
                "protocol": "spi", "verdict": "confirmed", "score": 1.0, "roles": {"clk": "D4", a: "D3", b: "D6"},
                "layers": {"transfers": [{"s": 0, "e": 70, "D3": "9f", "D6": "9f"}],
                           "words": [word("D3"), word("D6")]}
            }]}]})
        };
        let names = |d: serde_json::Value| -> Vec<String> {
            let lines = ["D3", "D4", "D6"].map(String::from);
            let c = crate::analysis::from_document(d.clone(), 0, &lines).claims.remove(0);
            merges_of(&c).into_iter().map(|m| merged_label(&c, m)).collect()
        };
        assert_eq!(names(doc("mosi", "miso")), ["SPI MOSI", "SPI MISO"]);
        assert_eq!(names(doc("data0", "data1")), ["SPI D3", "SPI D6"]);
    }

    #[test]
    fn a_display_s_commands_are_told_apart_on_its_one_row() {
        let word = |s: i64, pin: &str, v: u32| json!({"s": s, "e": s + 70, "pin": pin, "value": v});
        let doc = json!({"capture": {"tick_hz": [10000, 1]}, "parts": [{"part": 0, "claims": [{
            "protocol": "spi", "verdict": "confirmed", "score": 1.0,
            "roles": {"clk": "SCL", "cs": "CS", "dc": "RS", "mosi": "SDA"},
            "layers": {"transfers": [{"s": 0, "e": 270, "SDA": "2a0007", "RS": "00ffff"}],
                       "words": [word(0, "RS", 0), word(0, "SDA", 0x2a), word(100, "RS", 255), word(100, "SDA", 0),
                                 word(200, "RS", 255), word(200, "SDA", 7)]}
        }]}]});
        let lines = ["SCL", "CS", "RS", "SDA"].map(String::from);
        let c = crate::analysis::from_document(doc.clone(), 0, &lines).claims.remove(0);
        let ms = merges_of(&c);
        assert_eq!(
            ms.iter().map(|&m| merged_label(&c, m)).collect::<Vec<_>>(),
            ["SPI MOSI"]
        );
        let row = |t1: f64| -> Vec<Option<String>> {
            match merged_content(&c, ms[0], &view(0.0, t1), 7.0, |_, _| (false, false)) {
                LaneContent::Ann(b) => b.into_iter().map(|b| b.text).collect(),
                _ => panic!(),
            }
        };
        let some = |t: &[&str]| t.iter().map(|t| Some(t.to_string())).collect::<Vec<_>>();
        assert_eq!(row(300.0), some(&["CMD 2A", "0x00", "0x07"]));
        assert_eq!(over_text(&c, ms[0], 0, 200.0, 7.0), Some(Some("2A: 00 07".into())));
    }

    #[test]
    fn a_display_on_three_wires_tells_its_commands_itself() {
        let word = |s: i64, v: u32, dc: u8| json!({"s": s, "e": s + 80, "pin": "SDA", "value": v, "dc": dc});
        let doc = json!({"capture": {"tick_hz": [10000, 1]}, "parts": [{"part": 0, "claims": [{
            "protocol": "spi", "verdict": "confirmed", "score": 1.0, "params": {"word_bits": 9, "dc": "first_bit"},
            "roles": {"clk": "SCL", "cs": "CS", "mosi": "SDA"},
            "layers": {"transfers": [{"s": 0, "e": 280, "SDA": "2a0007", "dc": "00ffff"}],
                       "words": [word(0, 0x2a, 0), word(100, 0, 1), word(200, 7, 1)]}
        }]}]});
        let lines = ["SCL", "CS", "SDA"].map(String::from);
        let c = crate::analysis::from_document(doc.clone(), 0, &lines).claims.remove(0);
        let m = merges_of(&c)[0];
        let row: Vec<Option<String>> = match merged_content(&c, m, &view(0.0, 300.0), 7.0, |_, _| (false, false)) {
            LaneContent::Ann(b) => b.into_iter().map(|b| b.text).collect(),
            _ => panic!(),
        };
        assert_eq!(row, ["CMD 2A", "0x00", "0x07"].map(|t| Some(t.to_string())));
        assert_eq!(over_text(&c, m, 0, 200.0, 7.0), Some(Some("2A: 00 07".into())));
    }

    #[test]
    fn a_tm1637_s_bytes_are_as_it_means_them() {
        let word = |s: i64, v: u32| json!({"s": s, "e": s + 90, "pin": "DIO", "value": v});
        let doc = json!({"capture": {"tick_hz": [10000, 1]}, "parts": [{"part": 0, "claims": [{
            "protocol": "i2c", "verdict": "confirmed", "score": 1.0, "roles": {"scl": "CLK", "sda": "DIO"},
            "layers": {
                "devices": [{"device": "TM1637", "level": "identified", "evidence": {},
                             "messages": [{"s": 0, "command": "DIGITS", "digit": 1, "bytes": "065b", "text": "\"12\""}]}],
                "transactions": [{"s": 0, "e": 290, "addr": 1, "rw": "read", "addr_ack": true, "bytes": "60da"}],
                "words": [word(0, 0x06), word(100, 0xc0), word(200, 0x1b4)]}
        }]}]});
        let c = crate::analysis::from_document(doc.clone(), 0, &["CLK", "DIO"].map(String::from))
            .claims
            .remove(0);
        assert_eq!(
            (c.layers[0].name.as_str(), c.layers[0].track.text(0)),
            ("TM1637", "\"12\"")
        );
        let m = merges_of(&c)[0];
        let row = |t1: f64| -> Vec<Option<String>> {
            match merged_content(&c, m, &view(0.0, t1), 7.0, |_, _| (false, false)) {
                LaneContent::Ann(b) => b.into_iter().map(|b| b.text).collect(),
                _ => panic!(),
            }
        };
        let some = |t: &[&str]| t.iter().map(|t| Some(t.to_string())).collect::<Vec<_>>();
        assert_eq!(row(400.0), some(&["0xc0", "0x06", "0x5b"]));
        assert_eq!(c.layers[m.over].track.text(0), "c0 06 5b");
    }

    #[test]
    fn parts_of_a_kind_have_a_row_each_called_by_where_they_are() {
        let part = |name: &str, at: serde_json::Value| {
            json!({"device": name, "level": "identified", "evidence": at,
                   "messages": [{"s": 0, "e": 9, "command": "measure"}]})
        };
        let doc = json!({"capture": {"tick_hz": [10000, 1]}, "parts": [{"part": 0, "claims": [{
            "protocol": "i2c", "verdict": "confirmed", "score": 1.0, "roles": {"scl": "SCL", "sda": "SDA"},
            "layers": {
                "devices": [
                    part("SHT30", json!({"address": 0x44, "behind": {"channel": 0, "switch": 0x70}})),
                    part("SHT30", json!({"address": 0x44, "behind": {"channel": 5, "switch": 0x70}})),
                    part("BME280", json!({"address": 0x76}))],
                "transactions": [{"s": 0, "e": 290, "addr": 0x44, "rw": "write", "addr_ack": true, "bytes": "2400"}]}
        }]}]});
        let c = crate::analysis::from_document(doc.clone(), 0, &["SCL", "SDA"].map(String::from))
            .claims
            .remove(0);
        let keys: Vec<String> = rows_of(&c).into_iter().map(|r| r.key).collect();
        assert_eq!(
            keys[..3],
            ["SHT30 0x44 ch 0", "SHT30 0x44 ch 5", "BME280"].map(String::from)
        );
    }

    #[test]
    fn a_text_with_no_room_is_cut_with_an_ellipsis() {
        assert_eq!(clip("Hello", 100.0, 7.0).as_deref(), Some("Hello"));
        assert_eq!(clip("Hello, world", 60.0, 7.0).as_deref(), Some("Hello, …"));
        assert_eq!(clip("Hello, world", 20.0, 7.0), None);
        assert_eq!(clip("Hi", 0.0, 7.0), None);
    }
}
