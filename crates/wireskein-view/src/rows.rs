//! The rows a bus is drawn in under its lines (docs/design.md §6): which of its reading's layers make a row, which
//! are shown, and what a row made of several layers shows at a zoom.
//!
//! A bus's rows are its layers, one each, in their order (`analysis::layer_rank`), but for an I2C bus, which is
//! read in two rows as a logic analyser's user expects: the first, "I2C", is its transactions, its words and its
//! START / STOP events in one row that follows the zoom (a transaction whose words have room is drawn as its
//! words, "W 0x50", "0x1f", "0x00 NAK", with S / Sr / P at their instants between them; one whose words have not
//! is one box with its summary; closer still, transactions merge into "×N"); the second, "bits", is each bit read
//! (the analysis's layer `bits`: `Claim::reads`), drawn only where each has room. The layers themselves, the
//! results lists and the analysis are as they are: only the rows on the waveform are made here.
//!
//! Which rows are shown: the first `Layout::ann_layers` of a bus's rows, less those the user hid
//! (`Layout::hidden_rows`: by the bus's protocol and lines, so the same kind of bus on the next capture has them
//! hidden too). Hidden wins: a row hidden stays hidden whatever the count is, and the count is of the rows before
//! any is hidden. The bus's first row shown says how many are hidden (`Lane::more`).

use crate::analysis::{Claim, Rows};
use crate::ann::{AnnShape, Fit, MARK_GAP, MARK_HALF, Status, Tally};
use crate::layout::Layout;
use crate::scene::{AnnBox, LaneContent};
use crate::search::ItemRef;
use crate::{Tick, Viewport};
use serde::{Deserialize, Serialize};

/// A transaction's words are drawn when the narrowest of them is at least this wide, in pixels (room for a byte's
/// two digits); narrower, the transaction is one box.
pub const WORD_PX: f32 = 20.0;
/// The bits are drawn when each has this much room, in pixels; closer, none is.
pub const BIT_PX: f32 = 8.0;

/// Several layers drawn as one row: the coarse one (`over`: transactions), the finer one shown where it has room
/// (`words`) and the events at instants drawn between them (`marks`: START, STOP). Indices of the claim's layers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Merge {
    pub over: usize,
    pub words: usize,
    pub marks: Option<usize>,
}

/// What a row of a bus shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    /// a layer of the claim, as it is
    Layer(usize),
    /// several layers in one row that follows the zoom; its lane is the coarse layer's (`Merge::over`)
    Merged(Merge),
    /// each bit read (`Claim::reads`)
    Bits,
}

/// A row of a bus.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// what it is hidden by (`HiddenRows::rows`): its layer's name (with its line's after ":" where another layer
    /// has the name: "words:MOSI"), "bits" for the bits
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

/// A bus's lines by name, sorted: with its protocol, what its hidden rows are kept by.
pub fn lines_of(c: &Claim) -> Vec<String> {
    let mut v: Vec<String> = c.roles.iter().map(|(_, l)| l.clone()).collect();
    v.sort();
    v.dedup();
    v
}

impl Layout {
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

/// The layers an I2C bus's first row is made of (None: not an I2C bus, or one without its transactions and words:
/// its layers are a row each).
pub fn merge_of(c: &Claim) -> Option<Merge> {
    if c.protocol != "i2c" {
        return None;
    }
    let at = |name: &str| c.layers.iter().position(|l| l.name == name);
    Some(Merge {
        over: at("transactions")?,
        words: at("words")?,
        marks: at("conditions").filter(|&i| c.layers[i].track.instant()),
    })
}

/// The data line whose bits the bits' row shows: its index in `Reads::values` (an I2C bus's SDA; None: no bits).
fn bits_line(c: &Claim) -> Option<usize> {
    let r = c.reads.as_ref()?;
    let sda = c.roles.iter().find(|(role, _)| role == "sda").map(|(_, l)| l.as_str());
    let k = r.data.iter().position(|d| Some(d.as_str()) == sda).unwrap_or(0);
    (r.values.get(k)?.len() == r.t.len() && !r.t.is_empty()).then_some(k)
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
    let Some(m) = merge_of(c) else {
        return (0..c.layers.len()).map(layer).collect();
    };
    // an I2C bus: what was read of it above (a device's messages), then its one row and its bits; its words, its
    // START / STOP and its frames (a transaction's bits counted) are in the one row
    let mut out = vec![];
    for li in 0..c.layers.len() {
        let name = c.layers[li].name.as_str();
        if li == m.over {
            out.push(Row {
                key: key_of(c, li),
                kind: RowKind::Merged(m),
            });
            if bits_line(c).is_some() {
                out.push(Row {
                    key: "bits".into(),
                    kind: RowKind::Bits,
                });
            }
        } else if li != m.words && Some(li) != m.marks && name != "frames" && name != "conditions" {
            out.push(layer(li));
        }
    }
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

/// The label of a row of bus `c` beside its fellows (the protocol left out: they are under the bus's name).
pub fn row_label(c: &Claim, r: &Row, lang: crate::text::Lang) -> String {
    match r.kind {
        RowKind::Merged(_) => crate::lane_info::protocol_name(&c.protocol),
        RowKind::Bits => crate::lane_info::layer_name("bits", lang),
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
/// narrowest is `WORD_PX` wide. The words' indices.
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
    let px = vp.x_of(1.0) - vp.x_of(0.0);
    let narrowest = words.items()[a..b]
        .iter()
        .map(|w| (w.e - w.s) as f32 * px)
        .fold(f32::MAX, f32::min);
    (narrowest >= WORD_PX).then_some(a..b)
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
    let Rows::Json(rows) = &c.layers[m.words].rows else {
        return None;
    };
    let v = rows.get(i)?.get("value")?.as_u64().filter(|v| *v < 0x200)?;
    let (b, ack) = (v >> 1, v & 1 == 0);
    let (nak, bang) = if ack { ("", "") } else { (" NAK", "!") };
    Some(if address {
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

/// The one row of an I2C bus in view `vp`: each transaction as its words where they have room (with the START and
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
                    let text = match f {
                        Fit::Full => Some(tx.text(i).to_string()),
                        Fit::Short => Some(tx.short(i).to_string()),
                        Fit::None => None,
                    };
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
                for w in r {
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
    out.sort_by(|a, b| a.x0.total_cmp(&b.x0));
    letters(&mut out, vp.width, char_px);
    LaneContent::Ann(out)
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

/// The bits' row in view `vp`: each bit read of a word as a box around its instant with its level, all of those in
/// view or, where one has less than `BIT_PX`, none.
pub fn bits_content(c: &Claim, vp: &Viewport, char_px: f32) -> LaneContent {
    let none = LaneContent::Ann(vec![]);
    let (Some(r), Some(k)) = (c.reads.as_ref(), bits_line(c)) else {
        return none;
    };
    let (t0, t1) = (vp.t0.floor() as Tick, vp.t1().ceil() as Tick);
    let a = r.t.partition_point(|&t| t < t0);
    let b = r.t.partition_point(|&t| t <= t1);
    if a >= b {
        return none;
    }
    let px = vp.x_of(1.0) - vp.x_of(0.0);
    // a bit's room: its clock's period, and never more than the gap to its neighbour
    let period = c.clock_ticks.filter(|p| *p > 0.0).unwrap_or(f64::MAX) as f32 * px;
    let gap = |i: usize| {
        let before = i.checked_sub(1).map(|j| (r.t[i] - r.t[j]) as f32 * px);
        let after = r.t.get(i + 1).map(|&n| (n - r.t[i]) as f32 * px);
        before.into_iter().chain(after).fold(period, f32::min)
    };
    if (a..b).any(|i| gap(i) < BIT_PX) {
        return none;
    }
    // the bits of its words (a clock edge read outside any, before a STOP or a repeated START, is no bit of one)
    let words = merge_of(c).map(|m| &c.layers[m.words].track);
    let of_word = |t: Tick| words.is_none_or(|w| !w.range(t - 1, t + 2).is_empty());
    LaneContent::Ann(
        (a..b)
            .filter(|&i| of_word(r.t[i]))
            .map(|i| {
                let w = (gap(i).min(4.0 * BIT_PX) - 1.0).max(2.0);
                let cx = vp.x_of(r.t[i] as f64);
                AnnBox {
                    x0: cx - w / 2.0,
                    x1: cx + w / 2.0,
                    status: Status::Ok,
                    text: (char_px <= w - 2.0).then(|| if r.values[k][i] != 0 { "1" } else { "0" }.to_string()),
                    // (the bit's index among those read: one item, not a merge)
                    row: Some(i),
                    count: 1,
                    tally: Tally::of(Status::Ok),
                    hit: false,
                    selected: false,
                    at: None,
                    layer: None,
                }
            })
            .collect(),
    )
}

/// The item of layer `layer`'s lane of bus `c` (claim `claim`) at tick `t` in view `vp`, as the lane is drawn: of
/// the one row of an I2C bus, the event within reach, else the word under it where the words are drawn, else the
/// transaction; of another lane, its layer's item.
pub fn hit(c: &Claim, claim: usize, layer: usize, t: Tick, vp: &Viewport) -> Option<ItemRef> {
    let of = |layer: usize, row: usize| ItemRef { claim, layer, row };
    let own = c.layers.get(layer)?.track.hit(t);
    let Some(m) = merge_of(c).filter(|m| m.over == layer) else {
        return own.map(|row| of(layer, row));
    };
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
    let tx = own?;
    if words_shown(c, m, tx, vp).is_none() {
        return Some(of(layer, tx));
    }
    Some(match c.layers[m.words].track.hit(t) {
        Some(w) => of(m.words, w),
        None => of(layer, tx),
    })
}
