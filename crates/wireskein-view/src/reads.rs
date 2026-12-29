//! Where a reading took its bits, marked on the waveform (docs/design.md §6): a clocked bus's sampling edges as
//! small arrows on its clock's lane, up where it read on the rising edge, down on the falling one.
//!
//! The instants are the analysis's own: a clocked reading's layer `bits` (docs/analysis-format.md §3.2: `clock`,
//! `data`, `sample_edge`, `t`, `values`), kept beside the claim's layers as [`Reads`]. Nothing is worked out from
//! a bus's settings: a reading that gives no `bits` (a part read in pieces, a decode's document) has no arrows.
//!
//! What was read there is written on the data line itself, a 0 or a 1 at the instant it was read, the same for
//! every bus ([`bits_in`]): a clocked bus's at its sampling edges, a UART's at its bits' middles after each start
//! bit, a CAN's at its bits' middles from the last edge (a stuffed bit dimmer: it is no data; so are a UART's start and
//! stop, S and P), an RGB LED's in the middle of each bit. No row of a bus is made of bits: a row says what the bus
//! carried.
//!
//! The marks are drawn only where each has room ([`MIN_GAP_PX`] between every two in view, a digit's
//! [`BIT_PX`]): all of a bus's in view, or none. Never some of them, or one for several: a mark stands at an
//! instant read.

use crate::analysis::Claim;
use crate::layout::LaneKind;
use crate::plan::fill;
use crate::scene::LaneScene;
use crate::text::{Lang, tr};
use crate::{Document, Tick, Viewport};
use serde_json::Value;

/// The least room between two marks, in pixels: closer than this anywhere in view, none is drawn.
pub const MIN_GAP_PX: f32 = 7.0;
/// The least room of a bit whose value is written, in pixels: a digit, and air on both sides.
pub const BIT_PX: f32 = 12.0;

/// The instants a clocked reading took its bits at (its layer `bits`).
#[derive(Clone, Debug, PartialEq)]
pub struct Reads {
    /// the clock's line, by name
    pub clock: String,
    /// the data lines read, by name
    pub data: Vec<String>,
    /// read on the clock's rising edge (false: its falling one)
    pub rise: bool,
    /// every sampling edge's tick, in order
    pub t: Vec<Tick>,
    /// for each data line, its level at each `t`
    pub values: Vec<Vec<u8>>,
}

impl Reads {
    /// A reading's `bits` as its document gives it (None: not a clocked reading's, no instants, or an edge that is
    /// neither `rise` nor `fall`).
    pub fn of(bits: &Value) -> Option<Reads> {
        let rise = match bits.get("sample_edge")?.as_str()? {
            "rise" => true,
            "fall" => false,
            _ => return None,
        };
        let t: Vec<Tick> = bits
            .get("t")?
            .as_array()?
            .iter()
            .map(|v| v.as_f64().map(|x| x.round() as Tick))
            .collect::<Option<_>>()?;
        if t.is_empty() || t.windows(2).any(|w| w[1] < w[0]) {
            return None;
        }
        let data: Vec<String> = bits
            .get("data")
            .and_then(|d| d.as_array())
            .map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect())
            .unwrap_or_default();
        let values: Vec<Vec<u8>> = bits
            .get("values")
            .and_then(|d| d.as_array())
            .map(|a| {
                a.iter()
                    .map(|row| {
                        row.as_array()
                            .map(|r| r.iter().map(|v| v.as_u64().unwrap_or(0) as u8).collect())
                            .unwrap_or_default()
                    })
                    .collect()
            })
            .unwrap_or_default();
        Some(Reads {
            clock: bits.get("clock")?.as_str()?.to_string(),
            data,
            rise,
            t,
            values,
        })
    }

    /// What was read at instant `i`: "SDA 1", "MOSI 1 · MISO 0" (empty: the document gives no values).
    pub fn read_at(&self, i: usize) -> String {
        self.said_at(i, |name| name)
    }
    /// The same, each line by the name `shown` gives it.
    fn said_at<'a>(&'a self, i: usize, shown: impl Fn(&'a str) -> &'a str) -> String {
        let parts: Vec<String> = self
            .data
            .iter()
            .zip(&self.values)
            .filter_map(|(name, v)| v.get(i).map(|b| format!("{} {b}", shown(name))))
            .collect();
        parts.join(" · ")
    }

    /// The instants in view (`first..end`, indices of `t`) when each has room (`MIN_GAP_PX`), else None: too close
    /// to tell apart somewhere in view, or none there.
    pub fn in_view(&self, vp: &Viewport) -> Option<(usize, usize)> {
        self.roomy(vp, MIN_GAP_PX)
    }

    /// As `in_view`, each with `room` pixels.
    fn roomy(&self, vp: &Viewport, room: f32) -> Option<(usize, usize)> {
        let (a, b) = (vp.t0.floor() as Tick, vp.t1().ceil() as Tick);
        let first = self.t.partition_point(|t| *t < a);
        let end = self.t.partition_point(|t| *t <= b);
        // (more than the view's width holds: not looked at one by one)
        if first >= end || (end - first) as f32 > vp.width / room + 1.0 {
            return None;
        }
        let gap = room as f64 * vp.tpp;
        self.t[first..end]
            .windows(2)
            .all(|w| (w[1] - w[0]) as f64 >= gap)
            .then_some((first, end))
    }
}

/// A mark in a view's pixels.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct ReadMark {
    pub x: f32,
    /// what was read there, in words: "Read here: SDA 1"
    pub said: String,
}

/// A clock's marks in view, on its lane.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct ReadMarks {
    /// the clock's lane, an index of the scene's lanes
    pub lane: usize,
    /// the claim read, an index of the analysis's
    pub claim: usize,
    /// read on the rising edge: arrows up (false: down)
    pub rise: bool,
    pub marks: Vec<ReadMark>,
}

/// The marks of every claim's sampling edges in view, each on its clock's lane (none on a thin lane, or for a clock
/// whose lane is not among `lanes`; none of a bus not shown on the waveform).
pub fn marks_in(
    doc: &Document,
    claims: &[Claim],
    layout: &crate::layout::Layout,
    lanes: &[LaneScene],
    vp: &Viewport,
    lang: Lang,
) -> Vec<ReadMarks> {
    let hidden = &layout.hidden_claims;
    let mut out = vec![];
    for (ci, c) in claims.iter().enumerate().filter(|(ci, _)| !hidden.contains(ci)) {
        let Some(r) = &c.reads else { continue };
        let Some(line) = doc.line_index(&r.clock) else { continue };
        let Some(lane) = lanes
            .iter()
            .position(|l| l.lane.kind == LaneKind::Digital(line) && !l.lane.thin)
        else {
            continue;
        };
        let Some((first, end)) = r.in_view(vp) else { continue };
        let of_word = of_a_word(c);
        let marks = (first..end)
            .filter(|&i| of_word(r.t[i]))
            .map(|i| {
                let read = r.said_at(i, |name| layout.shown_name(name));
                ReadMark {
                    x: vp.x_of(r.t[i] as f64),
                    said: if read.is_empty() {
                        tr("reads.here_bare", lang).to_string()
                    } else {
                        fill(tr("reads.here", lang), &[("read", read)])
                    },
                }
            })
            .collect();
        out.push(ReadMarks {
            lane,
            claim: ci,
            rise: r.rise,
            marks,
        });
    }
    out
}

/// A bit read, in a view's pixels.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct BitMark {
    pub x: f32,
    /// what was read: 0 or 1, as the protocol has it (an inverted UART's 1 is where its line is low)
    pub bit: u8,
    /// what is written there: its 0 or 1, or the letter of a bit that is always the same (a UART's start and stop:
    /// S and P, as an I2C's are named)
    pub letter: char,
    /// a bit that is no data (a CAN's stuffed one, a UART's start and stop): written dimmer
    pub aside: bool,
    /// in words: "Read here: TX 1 · bit 3"
    pub said: String,
}

/// The bits read of a data line in view, on its lane.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct BitMarks {
    /// the data line's lane, an index of the scene's lanes
    pub lane: usize,
    /// the claim read, an index of the analysis's
    pub claim: usize,
    pub bits: Vec<BitMark>,
    /// where its bits begin by the sender's clock, in pixels: of a line with no clock beside it (UART, CAN), whose own
    /// edges may come late or early of there
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cells: Vec<f32>,
    /// the lane of the voltage the line was made of, where it is shown: its bits begin there too
    #[serde(skip_serializing_if = "Option::is_none")]
    pub over: Option<usize>,
}

/// Where the bits of lane `lane` begin, in pixels: on the line's own lane, and on that of the voltage it was made of.
pub fn cells_on(marks: &[BitMarks], lane: usize) -> impl Iterator<Item = f32> + '_ {
    let on = move |m: &&BitMarks| m.lane == lane || m.over == Some(lane);
    marks.iter().filter(on).flat_map(|m| m.cells.iter().copied())
}

/// How much of the dim colour the dashes where the bits begin are drawn with: there to be seen when looked for, behind
/// the waveform and the bits' own 0 and 1.
pub const CELL_STRENGTH: f32 = 0.35;

/// The strokes of a line at x between y0 and y1 that tells where a bit begins, as (y0, y1): thin dashes, so the
/// waveform's own edges stay apart from it.
pub fn cell_strokes(y0: f32, y1: f32) -> impl Iterator<Item = (f32, f32)> {
    (0..((y1 - y0) / 4.0).ceil().max(0.0) as usize).map(move |k| {
        let y = y0 + 4.0 * k as f32;
        (y, (y + 2.0).min(y1))
    })
}

/// What a bit is of its frame, where that is worth a word.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum What {
    Data,
    /// a UART's data bit, counted from 0, the first sent; an HX711's, by its place in the number
    Nth(usize),
    Parity,
    Start,
    Stop,
    Stuffed,
    Ack,
    /// an HX711's clocks past its 24 bits
    Asks,
}

/// A bit read: when, what, and what it is.
type Bit = (f64, u8, What);

/// A line's bits in view, and where each begins (none where a clock or the line's own edges show it).
type Bits = (Vec<Bit>, Vec<f64>);

/// The bits every reading took of its data lines in view, each on that line's lane, where each has room (`BIT_PX`).
/// A lane has the bits of one bus, the first of `claims` that reads it: two readings of a line are not written over
/// each other. None on a thin lane, nor of a bus not shown (`hidden`).
pub fn bits_in(
    doc: &Document,
    claims: &[Claim],
    layout: &crate::layout::Layout,
    lanes: &[LaneScene],
    vp: &Viewport,
    lang: Lang,
) -> Vec<BitMarks> {
    let hidden = &layout.hidden_claims;
    let mut out: Vec<BitMarks> = vec![];
    for (ci, c) in claims.iter().enumerate().filter(|(ci, _)| !hidden.contains(ci)) {
        for (name, (bits, cells)) in bits_of(doc, c, vp) {
            let Some(lane) = doc
                .line_index(name)
                .and_then(|line| (lanes.iter()).position(|l| l.lane.kind == LaneKind::Digital(line) && !l.lane.thin))
            else {
                continue;
            };
            if bits.is_empty() || out.iter().any(|o| o.lane == lane) {
                continue;
            }
            let bits = bits
                .into_iter()
                .map(|(t, bit, what)| {
                    let read = match what {
                        What::Data => String::new(),
                        What::Nth(n) => format!(" · {}", fill(tr("reads.nth", lang), &[("n", n.to_string())])),
                        What::Parity => format!(" · {}", tr("reads.parity", lang)),
                        What::Start => format!(" · {}", tr("reads.start", lang)),
                        What::Stop => format!(" · {}", tr("reads.stop", lang)),
                        What::Stuffed => format!(" · {}", tr("reads.stuffed", lang)),
                        What::Ack => format!(" · {}", tr("reads.ack", lang)),
                        What::Asks => format!(" · {}", tr("reads.asks", lang)),
                    };
                    BitMark {
                        x: vp.x_of(t),
                        bit,
                        letter: match what {
                            What::Start => 'S',
                            What::Stop => 'P',
                            _ => char::from(b'0' + bit.min(1)),
                        },
                        aside: matches!(what, What::Stuffed | What::Start | What::Stop | What::Asks),
                        said: fill(
                            tr("reads.here", lang),
                            &[("read", format!("{} {bit}{read}", layout.shown_name(name)))],
                        ),
                    }
                })
                .collect();
            let from = layout.derived.iter().find(|d| d.name == name).map(|d| &d.from);
            let over = from.and_then(|v| doc.analog.iter().position(|a| &a.name == v));
            out.push(BitMarks {
                lane,
                claim: ci,
                bits,
                cells: cells.into_iter().map(|t| vp.x_of(t)).collect(),
                over: over
                    .and_then(|k| (lanes.iter()).position(|l| l.lane.kind == LaneKind::Analog(k) && !l.lane.thin)),
            });
        }
    }
    out
}

/// Whether an instant of claim `c`'s clock is a bit's: an I2C's SCL also rises before a STOP or a repeated START,
/// where no bit of a word is.
fn of_a_word(c: &Claim) -> impl Fn(Tick) -> bool + '_ {
    let words = (c.protocol == "i2c")
        .then(|| c.layers.iter().find(|l| l.name == "words"))
        .flatten();
    move |t| words.is_none_or(|w| !w.track.range(t - 1, t + 2).is_empty())
}

/// The bits of claim `c` in view, by its data line (none where they have no room, or its reading does not tell).
fn bits_of<'a>(doc: &Document, c: &'a Claim, vp: &Viewport) -> Vec<(&'a str, Bits)> {
    if let Some(r) = &c.reads {
        let Some((first, end)) = r.roomy(vp, BIT_PX) else {
            return vec![];
        };
        let of_word = of_a_word(c);
        return (r.data.iter().zip(&r.values))
            .map(|(name, v)| {
                let bits = (first..end)
                    .filter(|&i| of_word(r.t[i]))
                    .filter_map(|i| Some((r.t[i] as f64, (*v.get(i)? != 0) as u8, What::Data)))
                    .collect();
                (name.as_str(), (bits, vec![]))
            })
            .collect();
    }
    if c.protocol == "hx711" {
        // (a line each of the chips on one clock)
        return (c.roles.iter().filter(|(r, _)| r.starts_with("data")))
            .filter_map(|(_, l)| Some((l.as_str(), (scale_bits(doc, c, l, vp)?, vec![]))))
            .collect();
    }
    if c.protocol == "jtag" && c.params["cjtag"].is_null() {
        return jtag_bits(doc, c, vp).unwrap_or_default();
    }
    if c.protocol == "sht1x" {
        let line = c.roles.iter().find(|(r, _)| r == "data").map(|(_, l)| l.as_str());
        let bits = line.and_then(|l| Some((l, (sht_bits(doc, c, l, vp)?, vec![]))));
        return bits.into_iter().collect();
    }
    if c.protocol == "caliper" {
        let line = c.roles.iter().find(|(r, _)| r == "data").map(|(_, l)| l.as_str());
        let bits = line.and_then(|l| Some((l, (caliper_bits(doc, c, l, vp)?, vec![]))));
        return bits.into_iter().collect();
    }
    if c.protocol == "microwire" {
        return eeprom_bits(doc, c, vp).unwrap_or_default();
    }
    let Some(name) = c.roles.iter().find(|(r, _)| r == "data").map(|(_, l)| l.as_str()) else {
        return vec![];
    };
    let Some(line) = doc.line_index(name).map(|i| &doc.lines[i]) else {
        return vec![];
    };
    let bits = match c.protocol.as_str() {
        "uart" => uart_bits(doc, c, line, vp),
        "can" => can_bits(doc, c, line, vp),
        "rgb_led" | "dshot" | "ook" => width_bits(doc, c, line, vp).map(|b| (b, vec![])),
        _ => None,
    };
    let (t0, t1) = (vp.t0, vp.t1());
    let seen = |t: f64| t0 <= t && t <= t1;
    bits.map(|(mut b, mut cells)| {
        b.retain(|b| seen(b.0));
        cells.retain(|&t| seen(t));
        (name, (b, cells))
    })
    .into_iter()
    .collect()
}

/// Whether a bit of so many ticks has the room of a digit in view `vp`.
fn room(unit: f64, vp: &Viewport) -> bool {
    unit.is_finite() && unit >= BIT_PX as f64 * vp.tpp
}

/// The ticks in view.
fn span(vp: &Viewport) -> (Tick, Tick) {
    (vp.t0.floor() as Tick, vp.t1().ceil() as Tick + 1)
}

/// A UART's data bits and its parity, its start and stop beside them: at each one's middle, counted from its start bit's edge at the speed of the
/// stretch the character is in.
fn uart_bits(doc: &Document, c: &Claim, line: &crate::document::DLine, vp: &Viewport) -> Option<Bits> {
    let layer = |n: &str| c.layers.iter().find(|l| l.name == n);
    let chars = layer("chars").or_else(|| layer("bytes"))?;
    let told = c.params["baud"].as_f64().filter(|b| *b > 0.0).map(|b| doc.tick_hz / b);
    let blocks = layer("blocks");
    let unit_at = |t: Tick| {
        let own = blocks.and_then(|b| b.value(b.track.hit(t)?).get("unit_samples")?.as_f64());
        own.or(told)
    };
    let parity = c.params["parity"].as_str().is_some_and(|p| p != "none");
    let frame = c.params["L"].as_u64().unwrap_or(10) as usize;
    let n = match c.params["data_bits"].as_u64() {
        Some(n) => n as usize,
        None => frame.checked_sub(2 + parity as usize)?,
    };
    let low_rest = c.params["idle"].as_u64() == Some(0);
    // (a zero that is a short pulse is at its bit's beginning)
    let pulse = c.params["pulse_s"].as_f64().map(|s| s * doc.tick_hz);
    let (a, b) = span(vp);
    let (mut out, mut cells) = (vec![], vec![]);
    for i in chars.track.range(a, b) {
        let s = chars.track.item(i).s;
        let unit = unit_at(s)?;
        if !room(unit, vp) {
            return None;
        }
        let row = chars.value(i);
        let hex = |v: &Value| u64::from_str_radix(v.as_str()?, 16).ok();
        let Some(value) = row["value"].as_u64().or_else(|| hex(&row["hex"])) else {
            continue;
        };
        // (from its start bit's beginning to its stop bit's)
        cells.extend((0..n + 2 + parity as usize).map(|k| s as f64 + unit * k as f64));
        let at = |k: usize| s as f64 + unit * (k as f64 + 1.5);
        let seen = |t: f64| pulse.map_or(t, |p| t + (p - unit) / 2.0);
        let read = |t: f64| ((crate::measure::level_before(line, seen(t).round() as Tick) != 0) != low_rest) as u8;
        // (its start and stop too, dimmer: left empty, they look like bits not read)
        out.push((at(0) - unit, 0, What::Start));
        out.extend((0..n).map(|k| (at(k), (value >> k & 1) as u8, What::Nth(k))));
        if parity {
            out.push((at(n), read(at(n)), What::Parity));
        }
        let stop = at(n + parity as usize);
        out.push((stop, read(stop), What::Stop));
    }
    Some((out, cells))
}

/// A CAN's bits: at each one's middle, counted from the last edge to dominant as its receivers do; what is stuffed
/// (after five alike; in a CAN FD's CRC, before every four bits) told apart. Of a frame sent at two speeds (CAN FD with
/// BRS) its fast bits are left out until they have room too.
fn can_bits(doc: &Document, c: &Claim, line: &crate::document::DLine, vp: &Viewport) -> Option<Bits> {
    let unit = doc.tick_hz / c.params["bitrate"].as_f64().filter(|b| *b > 0.0)?;
    if !room(unit, vp) {
        return None;
    }
    let frames = c.layers.iter().find(|l| l.name == "frames")?;
    let (a, b) = span(vp);
    let (mut out, mut cells) = (vec![], vec![]);
    for i in frames.track.range(a, b) {
        let (row, it) = (frames.value(i), frames.track.item(i));
        let is = |k: &str| row[k].as_bool() == Some(true) || row[k].as_u64() == Some(1);
        let sound = row.get("error").is_none();
        let fast = is("brs").then(|| row["data_ratio"].as_f64().filter(|r| *r > 0.0).map(|r| unit / r));
        let fast = match fast {
            // (which speed its data went at is not told)
            Some(u) if u.is_none() || !sound => continue,
            Some(u) => u,
            None => None,
        };
        let mut edges = vec![];
        line.src.edges_in(it.s + 1, it.e, 4096, &mut edges);
        // how many bits are stuffed among: up to its CRC's end, a CAN FD's up to its data's (not told of a frame broken)
        let bytes = row["data"].as_str().map_or(0, |d| d.len() / 2);
        let shape = CanShape {
            stuffed: match (sound, is("fd"), is("ide")) {
                (false, ..) => None,
                (_, false, ext) => Some(if ext { 54 } else { 34 } + 8 * bytes),
                (_, true, ext) => Some(if ext { 41 } else { 22 } + 8 * bytes),
            },
            fd: is("fd").then(|| FdShape {
                brs: if is("ide") { 35 } else { 16 },
                fast,
                fast_shown: fast.is_none_or(|u| room(u, vp)),
                crc: if bytes <= 16 { 17 } else { 21 },
            }),
        };
        let bits = can_frame(it.s as f64, it.e as f64, unit, &edges, &shape);
        // (half way between two bits' middles; not over the fast ones left out)
        cells.push(it.s as f64);
        let near = |w: &&[Bit]| w[1].0 - w[0].0 < 1.5 * unit;
        cells.extend(bits.windows(2).filter(near).map(|w| (w[0].0 + w[1].0) / 2.0));
        out.extend(bits);
    }
    Some((out, cells))
}

/// How a CAN frame's bits go on the line.
#[derive(Clone, Copy, Default)]
struct CanShape {
    /// its bits, those stuffed not counted, from its start to where the stuffing after five alike ends (None: not told)
    stuffed: Option<usize>,
    fd: Option<FdShape>,
}

/// What a CAN FD's frame has beside a classic one's.
#[derive(Clone, Copy)]
struct FdShape {
    /// the bits (none stuffed counted) before BRS, at whose sample point the speed changes
    brs: usize,
    /// a bit of its data phase, in ticks (None: sent at one speed)
    fast: Option<f64>,
    /// whether the bits of that phase are wanted
    fast_shown: bool,
    /// its CRC's bits; ahead of them the count of the stuffed ones, four, a bit stuffed before every four
    crc: usize,
}

/// The bits of a CAN frame from its start's edge `s` to `e`, a bit `unit` ticks, the line's `edges` after its start.
fn can_frame(s: f64, e: f64, unit: f64, edges: &[Tick], shape: &CanShape) -> Vec<Bit> {
    use wireskein_core::can::{SP, SP_DATA};
    let mut out: Vec<Bit> = vec![];
    // the bits after the data of a CAN FD, up to its CRC's end
    let tail = shape.fd.map_or(0, |f| 5 + f.crc + f.crc.div_ceil(4));
    // (its start is dominant, a 0)
    let (mut at, mut k, mut read, mut after) = (s, 0, 0, 0);
    let (mut run, mut last, mut now) = (0, 2u8, unit);
    loop {
        let t = at + now / 2.0;
        if t > e {
            return out;
        }
        while edges.get(k).is_some_and(|&x| (x as f64) < t) {
            k += 1;
        }
        let bit = (k % 2) as u8;
        // (where a CAN FD's data ends the fixed bit stands in for one after five alike)
        let extra = run == 5
            && shape
                .stuffed
                .is_some_and(|n| read < n || read == n && shape.fd.is_none());
        let past = shape.stuffed.is_some_and(|n| read >= n) && !extra;
        let what = match past {
            _ if extra => What::Stuffed,
            true if after < tail && after % 5 == 0 => What::Stuffed,
            // (the CRC's delimiter, then the acknowledge)
            true if after == tail + 1 => What::Ack,
            _ => What::Data,
        };
        if now == unit || shape.fd.is_none_or(|f| f.fast_shown) {
            out.push((t, bit, what));
        }
        // its length: the one the speed changes in is of the one speed to its sample point, of the other after it
        let long = match shape.fd.and_then(|f| Some((f.brs, f.fast?))) {
            Some((brs, fast)) if read == brs && !extra => {
                now = fast;
                SP * unit + (1.0 - SP_DATA) * fast
            }
            Some((_, fast)) if past && after == tail => {
                now = unit;
                SP_DATA * fast + (1.0 - SP) * unit
            }
            _ => now,
        };
        after += past as usize;
        read += !extra as usize;
        run = if bit == last && !extra { run + 1 } else { 1 };
        last = bit;
        at = match edges.get(k) {
            // (an edge to dominant alone: the other way the bus goes back by its resistors, late)
            Some(&x) if k % 2 == 1 && (x as f64) < at + long + now / 2.0 => x as f64,
            _ => at + long,
        };
    }
}

/// The bits of a line that tells them by its highs' widths (an RGB LED strip's, a DShot frame's, a radio remote's
/// code): in the middle of each, from its rising edge. A frame whose pulses are not as many as its bits (a thin one
/// among them) has none.
fn width_bits(doc: &Document, c: &Claim, line: &crate::document::DLine, vp: &Viewport) -> Option<Vec<Bit>> {
    let dshot = |kbit: f64| 1e-3 / kbit;
    let unit = doc.tick_hz * (c.params["bit_s"].as_f64()).or_else(|| c.params["rate"].as_f64().map(dshot))?;
    if !room(unit, vp) {
        return None;
    }
    // (the bits in hex, an `ook`'s one by one)
    let (told, each) = match c.protocol.as_str() {
        "dshot" => ("value", 4),
        "ook" => ("data", 1),
        _ => ("data", 4),
    };
    let frames = c.layers.iter().find(|l| l.name == "frames")?;
    let (a, b) = span(vp);
    let mut out = vec![];
    for i in frames.track.range(a, b) {
        let (row, it) = (frames.value(i), frames.track.item(i));
        let Some(data) = row[told].as_str() else {
            continue;
        };
        let n = row["bits"].as_u64().unwrap_or((data.len() * each) as u64);
        let mut edges = vec![];
        line.src.edges_in(it.s, it.e, 2 * n as usize + 2, &mut edges);
        // (a remote's pause may begin with a pulse where the last bit ends)
        let starts: Vec<Tick> = edges.into_iter().step_by(2).take(n as usize).collect();
        if starts.len() != n as usize {
            continue;
        }
        let digit = |k: usize| u8::from_str_radix(data.get(k / each..k / each + 1)?, 16).ok();
        out.extend((starts.iter().enumerate()).filter_map(|(k, &t)| {
            let bit = digit(k)? >> (each - 1 - k % each) & 1;
            Some((t as f64 + unit / 2.0, bit, What::Data))
        }));
    }
    Some(out)
}

/// An HX711's bits: at each fall of its clock, those that ask for the next reading too (dimmer, as they are no bits of
/// this one's value).
fn scale_bits(doc: &Document, c: &Claim, line: &str, vp: &Viewport) -> Option<Vec<Bit>> {
    const VALUE: usize = 24;
    let clk = c.roles.iter().find(|(r, _)| r == "clk").map(|(_, l)| l.as_str())?;
    let clk = &doc.lines[doc.line_index(clk)?];
    let of = |l: &&crate::analysis::Layer| l.name == "readings" && l.pin.as_deref().is_none_or(|p| p == line);
    let readings = c.layers.iter().find(of)?;
    let line = &doc.lines[doc.line_index(line)?];
    let (a, b) = span(vp);
    let mut out = vec![];
    for i in readings.track.range(a, b) {
        let (it, n) = (readings.track.item(i), readings.value(i)["clocks"].as_u64()? as usize);
        if !room((it.e - it.s) as f64 / n as f64, vp) {
            return None;
        }
        let mut edges = vec![];
        clk.src.edges_in(it.s, it.e + 1, 2 * n + 2, &mut edges);
        // (a thin pulse among them: which clock is which is not told)
        if edges.len() != 2 * n {
            continue;
        }
        out.extend(edges.iter().skip(1).step_by(2).enumerate().map(|(k, &t)| {
            let bit = (crate::measure::level_before(line, t + 1) != 0) as u8;
            (
                t as f64,
                bit,
                if k < VALUE {
                    What::Nth(VALUE - 1 - k)
                } else {
                    What::Asks
                },
            )
        }));
    }
    out.retain(|b| (vp.t0..=vp.t1()).contains(&b.0));
    Some(out)
}

/// A caliper's bits, each where the clock comes back to where it rests: 24, the reading's lowest first, or a
/// Digimatic's 52, digit by digit.
fn caliper_bits(doc: &Document, c: &Claim, line: &str, vp: &Viewport) -> Option<Vec<Bit>> {
    let clk = c.roles.iter().find(|(r, _)| r == "clk").map(|(_, l)| l.as_str())?;
    let clk = &doc.lines[doc.line_index(clk)?];
    let readings = c.layers.iter().find(|l| l.name == "readings")?;
    let line = &doc.lines[doc.line_index(line)?];
    let n = if c.params["format"] == "digimatic" { 52 } else { 24 };
    let other = c.params["inverted"] == true;
    let (a, b) = span(vp);
    let mut out = vec![];
    for i in readings.track.range(a, b) {
        let it = readings.track.item(i);
        if !room((it.e - it.s) as f64 / n as f64, vp) {
            return None;
        }
        let mut edges = vec![];
        clk.src.edges_in(it.s, it.e + 1, 2 * n + 2, &mut edges);
        if edges.len() != 2 * n {
            continue;
        }
        out.extend(edges.iter().skip(1).step_by(2).enumerate().map(|(k, &t)| {
            let bit = (crate::measure::level_before(line, t + 1) != 0) != other;
            (t as f64, bit as u8, if n == 24 { What::Nth(k) } else { What::Data })
        }));
    }
    out.retain(|b| (vp.t0..=vp.t1()).contains(&b.0));
    Some(out)
}

/// A Sensirion SHT1x's bits, where the clock rises: after the start (whose second clock is no bit) eight and an
/// acknowledge, over and over.
fn sht_bits(doc: &Document, c: &Claim, line: &str, vp: &Viewport) -> Option<Vec<Bit>> {
    const MOST: usize = 36;
    let clk = c.roles.iter().find(|(r, _)| r == "clk").map(|(_, l)| l.as_str())?;
    let clk = &doc.lines[doc.line_index(clk)?];
    let readings = c.layers.iter().find(|l| l.name == "readings")?;
    let line = &doc.lines[doc.line_index(line)?];
    let (a, b) = span(vp);
    let mut out = vec![];
    for i in readings.track.range(a, b) {
        let it = readings.track.item(i);
        let mut edges = vec![];
        clk.src.edges_in(it.s, it.e + 1, 2 * MOST + 4, &mut edges);
        edges.retain(|&t| crate::measure::level_before(clk, t + 1) != 0);
        // (a measurement waits between its bytes: the room is a clock's, not the reading's share)
        let clock = edges.windows(2).map(|w| w[1] - w[0]).min()?;
        if !room(clock as f64, vp) {
            return None;
        }
        out.extend(edges.iter().skip(1).enumerate().map(|(k, &t)| {
            let bit = crate::measure::level_before(line, t + 1) != 0;
            (t as f64, bit as u8, if k % 9 == 8 { What::Ack } else { What::Data })
        }));
    }
    out.retain(|b| (vp.t0..=vp.t1()).contains(&b.0));
    Some(out)
}

/// The clock's rises in a scan that shift a bit, its first being the capture (`edges` from there on, TMS at each).
fn shifted(rises: &[(Tick, bool)]) -> Vec<Tick> {
    #[derive(Clone, Copy, PartialEq)]
    enum At {
        Capture,
        Shift,
        Exit1,
        Pause,
        Exit2,
    }
    let mut at = At::Capture;
    let mut out = vec![];
    for &(t, tms) in rises {
        if at == At::Shift {
            out.push(t);
        }
        at = match (at, tms) {
            (At::Capture | At::Shift | At::Exit2, false) => At::Shift,
            (At::Capture | At::Shift, true) => At::Exit1,
            (At::Exit1 | At::Pause, false) => At::Pause,
            (At::Pause, true) => At::Exit2,
            (At::Exit1 | At::Exit2, true) => break,
        };
    }
    out
}

/// A JTAG's bits on TDI and TDO, at the clock's rises that shift them; what they are is the scan's.
fn jtag_bits<'a>(doc: &Document, c: &'a Claim, vp: &Viewport) -> Option<Vec<(&'a str, Bits)>> {
    const MOST: usize = 4096;
    let role = |r: &str| c.roles.iter().find(|x| x.0 == r).map(|x| x.1.as_str());
    let line = |r: &str| doc.line_index(role(r)?).map(|i| &doc.lines[i]);
    let (clk, tms) = (line("tck")?, line("tms")?);
    let scans = c.layers.iter().find(|l| l.name == "scans")?;
    let (a, b) = span(vp);
    let mut out: Vec<(&str, Bits)> = ["tdi", "tdo"]
        .iter()
        .filter_map(|r| Some((role(r)?, (vec![], vec![]))))
        .collect();
    for i in scans.track.range(a, b) {
        let (it, v) = (scans.track.item(i), scans.value(i));
        let n = v["bits"].as_u64()? as usize;
        if !room((it.e - it.s) as f64 / (n + 2) as f64, vp) {
            return None;
        }
        let mut edges = vec![];
        clk.src.edges_in(it.s, it.e + 1, MOST, &mut edges);
        let level = |l: &crate::document::DLine, t: Tick| crate::measure::level_before(l, t) != 0;
        let rises: Vec<(Tick, bool)> = (edges.into_iter())
            .filter(|&t| level(clk, t + 1))
            .map(|t| (t, level(tms, t)))
            .collect();
        let at = shifted(&rises);
        if at.len() != n {
            continue;
        }
        for (r, (_, (bits, _))) in ["tdi", "tdo"].iter().filter(|r| role(r).is_some()).zip(&mut out) {
            // (the first shifted is the number's lowest)
            let Some(hex) = v[*r].as_str() else { continue };
            let digits: Vec<u32> = hex.chars().rev().filter_map(|c| c.to_digit(16)).collect();
            bits.extend(at.iter().enumerate().map(|(k, &t)| {
                let bit = digits.get(k / 4).is_some_and(|d| d >> (k % 4) & 1 == 1);
                (t as f64, bit as u8, What::Nth(k))
            }));
        }
    }
    for (_, (bits, _)) in &mut out {
        bits.retain(|b| (vp.t0..=vp.t1()).contains(&b.0));
    }
    Some(out)
}

/// An EEPROM's bits: the command's on DI, where the clock takes each, and what is read on DO (on DI where one line is
/// both), at the clock's falls: the chip sets it after a rise, until the next one.
fn eeprom_bits<'a>(doc: &Document, c: &'a Claim, vp: &Viewport) -> Option<Vec<(&'a str, Bits)>> {
    const HEAD: usize = 3;
    let role = |r: &str| c.roles.iter().find(|x| x.0 == r).map(|x| x.1.as_str());
    let line = |l: &str| doc.line_index(l).map(|i| &doc.lines[i]);
    let (di, clk) = (role("di")?, line(role("clk")?)?);
    let said = role("do").unwrap_or(di);
    let (from, to) = (line(di)?, line(said)?);
    let width = |k: &str| c.params[k].as_u64().map(|n| n as usize);
    let (head, word) = (HEAD + width("address_bits")?, width("data_bits")?);
    let layer = c.layers.iter().find(|l| l.name == "transactions")?;
    let (a, b) = span(vp);
    let (mut sent, mut read) = (vec![], vec![]);
    for i in layer.track.range(a, b) {
        let (it, v) = (layer.track.item(i), layer.value(i));
        let Some(op) = v["op"].as_str().filter(|op| *op != "BUSY") else {
            continue;
        };
        let (reads, n) = (op == "READ", v["words"].as_u64().unwrap_or(0) as usize * word);
        if !room((it.e - it.s) as f64 / (head + n) as f64, vp) {
            return None;
        }
        let mut edges = vec![];
        clk.src.edges_in(it.s, it.e + 1, 2 * (head + n) + 4, &mut edges);
        let level = |l: &crate::document::DLine, t: Tick| (crate::measure::level_before(l, t) != 0) as u8;
        for k in 0..(head + n).min(edges.len() / 2) {
            let (rise, fall) = (edges[2 * k], edges[2 * k + 1]);
            if k < head || !reads {
                sent.push((rise as f64, level(from, rise + 1), What::Data));
            } else if v["data"].is_string() {
                let next = edges.get(2 * k + 2).copied().unwrap_or(it.e);
                read.push((fall as f64, level(to, next), What::Data));
            }
        }
    }
    if said == di {
        sent.append(&mut read);
    }
    let seen = |b: &Bit| (vp.t0..=vp.t1()).contains(&b.0);
    sent.retain(seen);
    read.retain(seen);
    Some(vec![(di, (sent, vec![])), (said, (read, vec![]))])
}

/// What was read at `x` on lane `lane`, in words: of a clock's mark there, or of a data line's bit.
pub fn said_at(scene: &crate::scene::Scene, lane: usize, x: f32) -> Option<&str> {
    let mark = mark_at(&scene.reads, lane, x, REACH_PX).map(|m| m.said.as_str());
    mark.or_else(|| bit_at(&scene.bits, lane, x, BIT_PX / 2.0).map(|b| b.said.as_str()))
}

/// The bit under the pointer: the nearest within `reach` pixels of `x` on lane `lane`.
pub fn bit_at(marks: &[BitMarks], lane: usize, x: f32, reach: f32) -> Option<&BitMark> {
    marks
        .iter()
        .filter(|m| m.lane == lane)
        .flat_map(|m| m.bits.iter())
        .filter(|m| (m.x - x).abs() <= reach)
        .min_by(|a, b| (a.x - x).abs().total_cmp(&(b.x - x).abs()))
}

/// How near the pointer a mark is taken as the one under it, in pixels.
pub const REACH_PX: f32 = 3.5;

/// A mark at x on a lane whose middle is y, as rectangles (x0, y0, x1, y1) a frontend fills: a small arrow, 5 px
/// wide and 8 px high, its head up where the bit was read on the rising edge (`rise`), down on the falling one.
/// Small beside a lane, so the waveform under it stays in sight.
pub fn arrow_rects(x: f32, y: f32, rise: bool) -> [(f32, f32, f32, f32); 4] {
    let (x, y) = (x.round(), y.round());
    // (the head's rows from its tip, then the stem; d: down the screen from the tip)
    let d = if rise { 1.0 } else { -1.0 };
    let tip = y - 4.0 * d;
    let row = |k: f32, half: f32, n: f32| {
        let (a, b) = (tip + k * d, tip + (k + n) * d);
        (x - half, a.min(b), x + half + 1.0, a.max(b))
    };
    [
        row(0.0, 0.0, 1.0),
        row(1.0, 1.0, 1.0),
        row(2.0, 2.0, 1.0),
        row(3.0, 0.0, 5.0),
    ]
}

/// The mark under the pointer: the nearest within `reach` pixels of `x` on lane `lane` (an index of the scene's).
pub fn mark_at(marks: &[ReadMarks], lane: usize, x: f32, reach: f32) -> Option<&ReadMark> {
    marks
        .iter()
        .filter(|m| m.lane == lane)
        .flat_map(|m| m.marks.iter())
        .filter(|m| (m.x - x).abs() <= reach)
        .min_by(|a, b| (a.x - x).abs().total_cmp(&(b.x - x).abs()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A classic frame's bits, sent with what is stuffed: read back, the stuffed ones and the acknowledge told apart.
    #[test]
    fn a_can_frame_s_bits_from_its_edges() {
        // SOF, id 0x000, RTR, IDE, r0, DLC 1, 0xff, a CRC of alternating bits (its value is not looked at here)
        let mut plain = vec![0u8; 1 + 11 + 3];
        plain.extend([0, 0, 0, 1]);
        plain.extend([1; 8]);
        plain.extend((0..15).map(|i| (i % 2) as u8));
        let n = plain.len();
        assert_eq!(n, 34 + 8);
        let (mut wire, mut want, mut run, mut last) = (vec![], vec![], 0, 2);
        for b in plain {
            run = if b == last { run + 1 } else { 1 };
            last = b;
            wire.push(b);
            want.push(What::Data);
            if run == 5 {
                last = 1 - b;
                run = 1;
                wire.push(last);
                want.push(What::Stuffed);
            }
        }
        // the CRC's delimiter, the acknowledge, its delimiter, the end's seven
        wire.extend([1, 0, 1, 1, 1, 1, 1, 1, 1, 1]);
        want.extend([What::Data, What::Ack]);
        want.extend([What::Data; 8]);
        // the receiver's clock 1 % off the sender's: the edges keep it on the bits
        let (unit, sent) = (20.0, 20.2);
        let mut edges = vec![];
        for i in 1..wire.len() {
            if wire[i] != wire[i - 1] {
                edges.push((1000.0 + sent * i as f64).round() as Tick);
            }
        }
        let e = 1000.0 + sent * wire.len() as f64;
        let shape = CanShape {
            stuffed: Some(n),
            fd: None,
        };
        let got = can_frame(1000.0, e, unit, &edges, &shape);
        assert_eq!(got.iter().map(|b| b.1).collect::<Vec<_>>(), wire);
        assert_eq!(got.iter().map(|b| b.2).collect::<Vec<_>>(), want);
        assert!(want.contains(&What::Stuffed));
        // each in the middle of its bit
        for (i, b) in got.iter().enumerate() {
            let mid = 1000.0 + sent * (i as f64 + 0.5);
            assert!((b.0 - mid).abs() < unit / 4.0, "bit {i}: {} {mid}", b.0);
        }
        // not told how long it is stuffed: its bits, none told apart
        assert!(
            can_frame(1000.0, e, unit, &edges, &CanShape::default())
                .iter()
                .all(|b| b.2 == What::Data)
        );
    }

    /// A CAN FD frame whose data goes at four times the speed: every bit read back, in its middle, the bits stuffed
    /// before every four of its CRC told apart as those after five alike.
    #[test]
    fn a_can_fd_frame_s_bits_at_its_two_speeds() {
        // SOF, id 0x000, RRS, IDE, FDF, res, BRS, ESI, DLC 2, 0x00 0xfe
        let mut plain = vec![0u8; 1 + 11 + 2];
        plain.extend([1, 0, 1, 0, 0, 0, 1, 0]);
        plain.extend([0; 8]);
        plain.extend([1, 1, 1, 1, 1, 1, 1, 0]);
        assert_eq!(plain.len(), 22 + 16);
        let (mut wire, mut run, mut last, mut brs) = (vec![], 0, 2, 0);
        for (i, b) in plain.into_iter().enumerate() {
            if run == 5 {
                last = 1 - last;
                run = 1;
                wire.push((last, What::Stuffed));
            }
            run = if b == last { run + 1 } else { 1 };
            last = b;
            if i == 16 {
                brs = wire.len();
            }
            wire.push((b, What::Data));
        }
        for j in 0..5 + 17 + 5 {
            last = if j % 5 == 0 { 1 - last } else { (j % 3 == 1) as u8 };
            wire.push((last, if j % 5 == 0 { What::Stuffed } else { What::Data }));
        }
        let end = wire.len();
        wire.extend([(1, What::Data), (0, What::Ack)]);
        wire.extend([(1, What::Data); 8]);
        let (unit, fast) = (80.0, 20.0);
        let (mut t, mut edges, mut mids) = (1000.0, vec![], vec![]);
        for (i, (b, _)) in wire.iter().enumerate() {
            if i > 0 && wire[i - 1].0 != *b {
                edges.push(t as Tick);
            }
            let long = match i {
                _ if i == brs || i == end => {
                    0.75 * if i == brs { unit } else { fast } + 0.25 * if i == brs { fast } else { unit }
                }
                _ if brs < i && i < end => fast,
                _ => unit,
            };
            mids.push(t + long / 2.0);
            t += long;
        }
        let shape = CanShape {
            stuffed: Some(38),
            fd: Some(FdShape {
                brs: 16,
                fast: Some(fast),
                fast_shown: true,
                crc: 17,
            }),
        };
        let got = can_frame(1000.0, t, unit, &edges, &shape);
        assert_eq!(got.iter().map(|b| (b.1, b.2)).collect::<Vec<_>>(), wire);
        for (i, b) in got.iter().enumerate() {
            let off = if i == brs || i == end { unit / 4.0 } else { 2.0 };
            assert!((b.0 - mids[i]).abs() <= off, "bit {i}: {} {}", b.0, mids[i]);
        }
        // the fast ones without room: the others alone, where they were
        let mut slow = shape;
        slow.fd.as_mut().unwrap().fast_shown = false;
        let slow = can_frame(1000.0, t, unit, &edges, &slow);
        assert_eq!(slow, [&got[..=brs], &got[end + 1..]].concat());
    }

    #[test]
    fn a_reading_s_bits_and_the_marks_that_have_room() {
        let bits = json!({"clock": "SCL", "data": ["SDA"], "sample_edge": "rise", "t": [100, 200, 300, 400],
            "values": [[1, 0, 1, 1]], "deglitch": 0});
        let r = Reads::of(&bits).unwrap();
        assert!(r.rise && r.clock == "SCL" && r.t == [100, 200, 300, 400]);
        assert_eq!(r.read_at(1), "SDA 0");
        // 100 ticks apart at 10 ticks a pixel: 10 px each, all in view
        assert_eq!(r.in_view(&Viewport::new(0.0, 10.0, 800.0)), Some((0, 4)));
        // the view on the middle two
        assert_eq!(r.in_view(&Viewport::new(150.0, 1.0, 200.0)), Some((1, 3)));
        // 2 px each: none (never some of them)
        assert_eq!(r.in_view(&Viewport::new(0.0, 50.0, 800.0)), None);
        // none in view
        assert_eq!(r.in_view(&Viewport::new(1000.0, 1.0, 800.0)), None);
        // one pair too close in view: none; out of view: the others
        let r = Reads::of(&json!({"clock": "C", "sample_edge": "fall", "t": [100, 102, 300, 400]})).unwrap();
        assert!(!r.rise && r.read_at(0).is_empty());
        assert_eq!(r.in_view(&Viewport::new(0.0, 1.0, 800.0)), None);
        assert_eq!(r.in_view(&Viewport::new(200.0, 1.0, 800.0)), Some((2, 4)));
        // not a clocked reading's bits
        assert_eq!(Reads::of(&json!({"s": [1, 2], "bit": [0, 1]})), None);
        assert_eq!(Reads::of(&json!({"clock": "C", "sample_edge": "both", "t": [1]})), None);
        assert_eq!(Reads::of(&json!({"clock": "C", "sample_edge": "rise", "t": []})), None);
        // the arrow: its tip above the lane's middle for a rising edge, below for a falling one, 8 px high
        let up = arrow_rects(100.2, 50.0, true);
        assert_eq!(up[0], (100.0, 46.0, 101.0, 47.0));
        assert_eq!(up[2], (98.0, 48.0, 103.0, 49.0));
        assert_eq!(up[3], (100.0, 49.0, 101.0, 54.0));
        let down = arrow_rects(100.2, 50.0, false);
        assert_eq!(down[0], (100.0, 53.0, 101.0, 54.0));
        assert_eq!(down[3], (100.0, 46.0, 101.0, 51.0));
    }

    /// A recording of so many ticks at 1 MHz, each line low at first.
    fn recorded(lines: &[(&str, Vec<Tick>)], ticks: Tick) -> Document {
        let line = |(name, edges): &(&str, Vec<Tick>)| wireskein_io::Line {
            name: name.to_string(),
            initial: 0,
            edges: edges.clone(),
            step: 1,
            phase: 0,
            reduction: None,
            acquisition: Default::default(),
        };
        let part = wireskein_io::Part {
            part: 0,
            parts: None,
            ticks,
            tick0: Some(0),
            meta: Default::default(),
            lines: lines.iter().map(line).collect(),
            events: vec![],
            analog: vec![],
            skipped: vec![],
        };
        let cap = wireskein_io::Capture {
            kind: wireskein_io::Kind::WireSkein,
            tick_hz: (1_000_000, 1),
            id: None,
            complete: true,
            lost: vec![],
            layout: "timeline".into(),
            n_parts: 1,
            meta: Default::default(),
            parts: vec![part],
        };
        let source = crate::document::Source::Memory(std::sync::Arc::new(cap.clone()));
        Document::from_capture(cap, "made", source, 0, &[], &[]).unwrap()
    }

    /// A claim's bits in view, by line.
    fn seen(doc: &Document, c: &Claim, vp: Viewport) -> Vec<(String, Vec<(f64, u8)>)> {
        (bits_of(doc, c, &vp).into_iter())
            .map(|(n, (b, _))| (n.to_string(), b.iter().map(|b| (b.0, b.1)).collect()))
            .collect()
    }

    /// A JTAG's scan of four bits with a pause in its middle: the clocks that shift, and no other.
    #[test]
    fn a_scan_s_bits_are_where_it_shifts() {
        // capture, shift, two bits (the second leaves), pause, exit2, shift, two bits, update
        let tms = [0, 0, 1, 0, 1, 0, 0, 1, 1u8];
        let clk = (0..9).flat_map(|k| [1000 + 400 * k, 1200 + 400 * k]).collect();
        let (mut edges, mut level) = (vec![], 0);
        for (k, &b) in tms.iter().enumerate() {
            if b != level {
                edges.push(800 + 400 * k as Tick);
                level = b;
            }
        }
        let doc = recorded(&[("TCK", clk), ("TMS", edges), ("TDI", vec![]), ("TDO", vec![])], 6000);
        let a = |bits: usize| {
            json!({"capture": {"tick_hz": [1_000_000, 1]}, "parts": [{"part": 0, "claims": [{
                "protocol": "jtag", "verdict": "confirmed", "score": 1.0, "params": {},
                "roles": {"tck": "TCK", "tms": "TMS", "tdi": "TDI", "tdo": "TDO"},
                "layers": {"scans": [
                    {"s": 1000, "e": 4200, "type": "DR", "bits": bits, "tdi": "5", "tdo": "c"}]}}]}]})
        };
        let names = ["TCK", "TMS", "TDI", "TDO"].map(String::from);
        let claim = |bits: usize| crate::analysis::from_document(a(bits), 0, &names).claims.remove(0);
        let at = [1400.0, 1800.0, 3400.0, 3800.0];
        let want = |bits: [u8; 4]| at.into_iter().zip(bits).collect::<Vec<_>>();
        assert_eq!(
            seen(&doc, &claim(4), Viewport::new(0.0, 10.0, 1000.0)),
            [
                ("TDI".to_string(), want([1, 0, 1, 0])),
                ("TDO".to_string(), want([0, 0, 1, 1]))
            ]
        );
        // (one whose clocks do not come out as the scan has them: nothing said)
        let none = seen(&doc, &claim(5), Viewport::new(0.0, 10.0, 1000.0));
        assert!(none.iter().all(|(_, b)| b.is_empty()));
    }

    /// An EEPROM's: the command on DI at the clock's rises, what is read on DO at its falls, as it is until the next rise.
    #[test]
    fn an_eeprom_s_command_and_what_it_answers() {
        // seven clocks: a start, read, the address 01, then 10
        let clk = (0..7).flat_map(|k| [1000 + 400 * k, 1200 + 400 * k]).collect();
        let lines = [
            ("SK", clk),
            ("DI", vec![900, 1700, 2500, 2700]),
            ("DO", vec![3050, 3450]),
        ];
        let doc = recorded(&lines, 5000);
        let a = json!({"capture": {"tick_hz": [1_000_000, 1]}, "parts": [{"part": 0, "claims": [{
            "protocol": "microwire", "verdict": "confirmed", "score": 1.0,
            "params": {"address_bits": 2, "data_bits": 2},
            "roles": {"clk": "SK", "cs": "CS", "di": "DI", "do": "DO"},
            "layers": {"transactions": [
                {"s": 1000, "e": 3900, "op": "READ", "addr": 1, "data": "2", "words": 1, "ok": true}]}}]}]});
        let names = ["SK", "DI", "DO"].map(String::from);
        let c = crate::analysis::from_document(a.clone(), 0, &names).claims.remove(0);
        let at = |tpp: f64| seen(&doc, &c, Viewport::new(0.0, tpp, 1000.0));
        let di = [(1000.0, 1), (1400.0, 1), (1800.0, 0), (2200.0, 0), (2600.0, 1)];
        let want = [("DI", di.to_vec()), ("DO", vec![(3200.0, 1), (3600.0, 0)])];
        assert_eq!(at(10.0), want.map(|(n, b)| (n.to_string(), b)));
        // (no room)
        assert!(at(200.0).is_empty());
    }

    /// The bits told by a pulse's width, at the middle of each one's time: a remote's one by one though its pause begins
    /// with a pulse where the last ends, an ESC's from the hex of its value.
    #[test]
    fn a_pulse_s_width_is_a_bit_in_a_remotes_code_and_a_dshot_frame() {
        // a bit begins every 400 ticks, high for a quarter or three quarters of it
        let line = |name: &str, bits: &str, pause: bool| {
            let sent = bits.chars().chain(pause.then_some('0')).enumerate();
            let edges = sent.flat_map(|(k, b)| {
                let t = 1000 + 400 * k as Tick;
                [t, t + if b == '1' { 300 } else { 100 }]
            });
            wireskein_io::Line {
                name: name.into(),
                initial: 0,
                edges: edges.collect(),
                step: 1,
                phase: 0,
                reduction: None,
                acquisition: Default::default(),
            }
        };
        let (remote, esc) = ("10100101", "1000001011000110");
        let part = wireskein_io::Part {
            part: 0,
            parts: None,
            ticks: 20_000,
            tick0: Some(0),
            meta: Default::default(),
            lines: vec![line("RX", remote, true), line("M1", esc, false)],
            events: vec![],
            analog: vec![],
            skipped: vec![],
        };
        // (400 ticks: 1/150 000 s)
        let cap = wireskein_io::Capture {
            kind: wireskein_io::Kind::WireSkein,
            tick_hz: (60_000_000, 1),
            id: None,
            complete: true,
            lost: vec![],
            layout: "timeline".into(),
            n_parts: 1,
            meta: Default::default(),
            parts: vec![part],
        };
        let source = crate::document::Source::Memory(std::sync::Arc::new(cap.clone()));
        let doc = Document::from_capture(cap, "widths", source, 0, &[], &[]).unwrap();
        let read = |protocol: &str, on: &str, params: serde_json::Value, frame: serde_json::Value| {
            let a = json!({"capture": {"tick_hz": [60_000_000, 1]}, "parts": [{"part": 0, "claims": [{
                "protocol": protocol, "verdict": "confirmed", "score": 1.0, "params": params, "roles": {"data": on},
                "layers": {"frames": [frame]}}]}]});
            let c = crate::analysis::from_document(a.clone(), 0, &["RX", "M1"].map(String::from))
                .claims
                .remove(0);
            let at = |tpp: f64| -> Vec<Bit> {
                let mut b = bits_of(&doc, &c, &Viewport::new(0.0, tpp, 1000.0));
                b.pop().map_or(vec![], |(name, (bits, _))| {
                    assert_eq!(name, on);
                    bits
                })
            };
            // 4 px each: no room
            assert!(at(100.0).is_empty());
            at(10.0)
        };
        let want = |bits: &str| -> Vec<Bit> {
            (bits.bytes().enumerate())
                .map(|(k, b)| (1200.0 + 400.0 * k as f64, b - b'0', What::Data))
                .collect()
        };
        let ook = json!({"s": 1000, "e": 1000 + 400 * 8, "bits": 8, "data": remote, "value": "a5"});
        let got = read("ook", "RX", json!({"bits": 8, "bit_s": 400.0 / 60e6}), ook);
        assert_eq!(got, want(remote));
        let dshot = json!({"s": 1000, "e": 1000 + 400 * 16, "value": "82c6", "ok": true});
        assert_eq!(read("dshot", "M1", json!({"rate": 150}), dshot), want(esc));
    }
}
