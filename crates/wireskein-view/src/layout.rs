//! The channels as the screen lays them out: names shown, colours, order, heights, hidden ones, groups (folded or
//! not), buses (lines read together as a value, with a value lane) and the radix values are shown in.
//!
//! Channels are known by their name in the recording, so a layout outlives reopening a recording of the same lines
//! (and can be kept beside it). [`Layout::lanes`] gives the rows of a wave view top to bottom: the channels in
//! order, a group's header before its members, each bus's value lane, each claim's annotation layers under the line
//! it reads (its data line), the analog channels.

use crate::document::Document;
use serde::{Deserialize, Serialize};

/// A colour, straight RGBA.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Rgba(pub [u8; 4]);

impl Rgba {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Rgba([r, g, b, 255])
    }
    /// From "#rrggbb" or "#rrggbbaa".
    pub fn from_hex(s: &str) -> Option<Self> {
        let h = s.strip_prefix('#')?;
        if !(h.len() == 6 || h.len() == 8) || !h.is_ascii() {
            return None;
        }
        let b = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
        Some(Rgba([b(0)?, b(2)?, b(4)?, if h.len() == 8 { b(6)? } else { 255 }]))
    }
    /// "#rrggbb" (with "aa" when not opaque).
    pub fn hex(&self) -> String {
        let [r, g, b, a] = self.0;
        if a == 255 {
            format!("#{r:02x}{g:02x}{b:02x}")
        } else {
            format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
        }
    }
}

/// The channels' default colours, in turn (distinct on a dark and a light ground).
pub const PALETTE: [Rgba; 10] = [
    Rgba::rgb(0x4e, 0xa8, 0xde),
    Rgba::rgb(0x6c, 0xc0, 0x4a),
    Rgba::rgb(0xe8, 0xa2, 0x3a),
    Rgba::rgb(0xd0, 0x5c, 0xc8),
    Rgba::rgb(0x3c, 0xc4, 0xb4),
    Rgba::rgb(0xe0, 0x60, 0x58),
    Rgba::rgb(0x98, 0x8c, 0xf0),
    Rgba::rgb(0xb8, 0xb0, 0x40),
    Rgba::rgb(0x80, 0xa0, 0xb8),
    Rgba::rgb(0xf0, 0x80, 0xa8),
];

/// Heights in logical pixels.
pub const DIGITAL_H: f32 = 28.0;
pub const ANALOG_H: f32 = 80.0;
pub const ANN_H: f32 = 24.0;
pub const UNREAD_H: f32 = 6.0;
pub const GROUP_H: f32 = 22.0;
pub const BUS_H: f32 = 28.0;
/// A hidden channel's lane: a line of text high (its name and the mark that brings it back), whatever the lanes'
/// scale.
pub const THIN_H: f32 = 18.0;
/// The lanes' scale as fitted to a view's height (`Layout::lane_scale` None): never below 1, at most this.
pub const FIT_MAX: f32 = 2.5;
/// The lanes' scale set by hand: from `LANE_MIN` to `LANE_MAX`.
pub const LANE_MIN: f32 = 0.5;
pub const LANE_MAX: f32 = 5.0;
/// The scales a step (− / +) stops at, whatever scale it starts from (a fitted 1.85 goes to 1.75 or 2): round ones,
/// 1 among them.
pub const LANE_STEPS: [f32; 16] = [
    LANE_MIN, 0.6, 0.7, 0.8, 0.9, 1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0, 3.5, 4.0, 4.5, LANE_MAX,
];

/// The next of `LANE_STEPS` above or below `now`.
pub fn lane_step(now: f32, taller: bool) -> f32 {
    if taller {
        LANE_STEPS.into_iter().find(|k| *k > now + 0.005).unwrap_or(LANE_MAX)
    } else {
        LANE_STEPS.into_iter().rfind(|k| *k < now - 0.005).unwrap_or(LANE_MIN)
    }
}

/// How values are written.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Radix {
    #[default]
    Hex,
    Dec,
    Bin,
    Ascii,
}

impl Radix {
    pub const ALL: [Radix; 4] = [Radix::Hex, Radix::Dec, Radix::Bin, Radix::Ascii];
    /// A value of `bits` bits as text.
    pub fn format(self, v: u64, bits: u32) -> String {
        let bits = bits.clamp(1, 64);
        match self {
            Radix::Hex => format!("0x{v:0w$x}", w = bits.div_ceil(4) as usize),
            Radix::Dec => v.to_string(),
            Radix::Bin => format!("0b{v:0w$b}", w = bits as usize),
            Radix::Ascii => {
                if v < 0x80 && (v as u8).is_ascii_graphic() || v == 0x20 {
                    format!("'{}'", v as u8 as char)
                } else if let Some(n) = crate::analysis::control_name(v as u8 as char).filter(|_| v < 0x80) {
                    n.into()
                } else {
                    format!("\\x{v:02x}")
                }
            }
        }
    }
    /// The text key of its name (`text::tr`).
    pub fn text_key(self) -> &'static str {
        match self {
            Radix::Hex => "radix.hex",
            Radix::Dec => "radix.dec",
            Radix::Bin => "radix.bin",
            Radix::Ascii => "radix.ascii",
        }
    }
}

/// How a channel is shown.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChannelStyle {
    /// its name in the recording
    pub key: String,
    /// the name shown instead (None: its own)
    pub label: Option<String>,
    pub color: Rgba,
    pub height: f32,
    pub hidden: bool,
    pub analog: bool,
    /// pulses shorter than this (seconds) left out of the waveform drawn, the data as it is (a display filter, as
    /// Logic 2's glitch filter); None: drawn as it is
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub glitch_s: Option<f64>,
    /// an analog line's vertical scale: the values at the lane's foot and top, in its unit (None: its data's least
    /// and most); values beyond are drawn at the edge
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<[f64; 2]>,
    /// an analog line's probe attenuation: its samples times this (10 for a ×10 probe; above 0; None: 1)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probe: Option<f64>,
    /// an analog line's offset, in its unit, added after the probe's factor (None: 0)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<f64>,
    /// an analog line's unit shown instead of its own (a current probe's "A" with its factor; None: its own)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
}

impl ChannelStyle {
    pub fn shown_name(&self) -> &str {
        self.label.as_deref().unwrap_or(&self.key)
    }
}

/// What the digital line made of the voltage shown as `name` is called where it stands alone ("CS digital").
pub fn digital_of(name: &str, lang: crate::text::Lang) -> String {
    crate::plan::fill(crate::text::tr("lane.digital_of", lang), &[("name", name.to_string())])
}

/// A group's id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct GroupId(pub u32);

/// A bus's id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct BusId(pub u32);

/// Channels shown together under a header, folded or not.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Group {
    pub id: GroupId,
    pub name: String,
    /// its channels (their keys)
    pub members: Vec<String>,
    pub collapsed: bool,
}

/// Lines read together as a value (a parallel bus), shown as a value lane.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bus {
    pub id: BusId,
    pub name: String,
    /// its lines, the most significant bit first (their keys)
    pub lines: Vec<String>,
    pub radix: Radix,
    pub color: Rgba,
}

/// A row of the order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RowKey {
    Channel(String),
    Bus(BusId),
}

/// What a lane of a wave view shows.
#[derive(Clone, Debug, PartialEq)]
pub enum LaneKind {
    /// a digital line: its index in the document
    Digital(usize),
    /// an analog channel: its index in the document
    Analog(usize),
    /// a bus's value
    Bus(BusId),
    /// a group's header
    Group(GroupId),
    /// a claim's layer of annotations (a row of several layers is one of them's lane: `rows::merge_at`)
    Ann { claim: usize, layer: usize },
    /// what a claim's lines did that it did not read
    Unread { claim: usize },
    /// another recording's header (`of`: which, as `Session::other` calls it - 0 the compared one, from 1 those
    /// captured with the open one): its title and how it is aligned
    RefHeader { of: usize },
    /// a digital line of another recording: its index there
    RefDigital { of: usize, line: usize },
    /// an analog channel of another recording: its index there
    RefAnalog { of: usize, line: usize },
    /// a layer of annotations of a claim of another recording's analysis (read only; on the main one's time)
    RefAnn { of: usize, claim: usize, layer: usize },
    /// what a claim of another recording's analysis did not read
    RefUnread { of: usize, claim: usize },
}

impl LaneKind {
    /// The other recording it is of, if it is of one (`Session::other`).
    pub fn of(&self) -> Option<usize> {
        match *self {
            LaneKind::RefHeader { of }
            | LaneKind::RefDigital { of, .. }
            | LaneKind::RefAnalog { of, .. }
            | LaneKind::RefAnn { of, .. }
            | LaneKind::RefUnread { of, .. } => Some(of),
            _ => None,
        }
    }
}

/// A lane of a wave view.
#[derive(Clone, Debug, PartialEq)]
pub struct Lane {
    pub kind: LaneKind,
    pub height: f32,
    pub label: String,
    pub color: Rgba,
    /// written after the label, dimmer: the roles the analysis gave a channel's line ("(I2C SCL)",
    /// `lane_info::tag`); empty for none
    pub tag: String,
    /// a hidden channel's lane (`ChannelStyle::hidden`): `THIN_H` high at any scale, its name and the mark that
    /// brings it back, no waveform
    pub thin: bool,
    /// the first row of its bus (`rows`): the one that carries the bus's verdict; the others are written under it
    pub head: bool,
    /// a bus's row (`rows`): what it is hidden by (`rows::Row::key`); empty: not a bus's row
    pub row: String,
    /// on a bus's first row: how many of its rows the user hid (`Layout::hidden_rows`)
    pub more: usize,
}

/// The layout of a recording's channels.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    pub channels: Vec<ChannelStyle>,
    pub order: Vec<RowKey>,
    pub groups: Vec<Group>,
    pub buses: Vec<Bus>,
    /// the claims whose annotations are not shown: where the buses hidden (`hidden_buses`) are in the reading in place
    pub hidden_claims: Vec<usize>,
    /// the buses the user hid (`Layout::hide_bus`), those the reading in place has not among them
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden_buses: Vec<crate::rows::BusId>,
    /// how many layers of each claim are shown (coarse first)
    pub ann_layers: usize,
    /// the rows of buses the user hid, by the kind of bus (`rows::HiddenRows`: its protocol and its lines); left
    /// out of the rows `ann_layers` counts (hidden wins)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden_rows: Vec<crate::rows::HiddenRows>,
    /// the radix of annotation and list values
    pub radix: Radix,
    /// digital lines made from analog ones by a threshold (`derived`), in the analog lines' units as shown
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub derived: Vec<crate::derived::Derived>,
    /// the analog lines the user let go of the digital line of: none is made for them unasked (`derived::auto`)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub digital_off: Vec<String>,
    /// analog lines made by an expression of others (`math`), on their values as shown; in order (one may name
    /// those before it)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub math: Vec<crate::math::Math>,
    /// every lane's height times this (None: fitted to the view's height, `fit_scale`): taller or lower by hand
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lane_scale: Option<f32>,
    /// the hidden channels' lanes left out altogether (false: each a thin lane with its name, `Lane::thin`); for
    /// recordings of very many channels. How many are out is said in words (`Session::line_notes`)
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub omit_hidden: bool,
    /// the marks where the readings took their bits (`reads`) not drawn (false, the default: drawn where each has
    /// room)
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub read_marks_off: bool,
    /// the frames around what the analysis found worth a look (`findings`) not drawn (false, the default: drawn)
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub findings_off: bool,
    /// the scale that fits the lanes to the view's height as last drawn (`Session::fit_lanes`; 0: none yet, 1)
    #[serde(skip)]
    pub fit_scale: f32,
    next_id: u32,
}

impl Layout {
    /// The default layout of a document: its channels in the file's order, colours in turn.
    pub fn for_document(doc: &Document) -> Self {
        let mut l = Layout {
            ann_layers: 3,
            ..Default::default()
        };
        l.sync(doc);
        l
    }
    /// Channels the document has and the layout does not added at the end (a layout kept from another recording).
    pub fn sync(&mut self, doc: &Document) {
        let defs = std::mem::take(&mut self.derived);
        self.sync_made(doc, &defs);
        self.derived = defs;
    }
    /// The same where the digital lines are made by `defs` (the reference's: `Reference::derived`).
    pub fn sync_made(&mut self, doc: &Document, defs: &[crate::derived::Derived]) {
        let names = doc
            .lines
            .iter()
            .map(|l| (l.name.clone(), false))
            .chain(doc.analog.iter().map(|a| (a.name.clone(), true)));
        for (name, analog) in names {
            if self.style(&name).is_none() {
                // (a line made of an analog one has its colour: the two read as a pair)
                let from = defs.iter().find(|x| x.name == name).map(|x| &x.from);
                let color = match from.and_then(|f| self.style(f)) {
                    Some(c) => c.color,
                    None => PALETTE[self.channels.len() % PALETTE.len()],
                };
                let height = if analog { ANALOG_H } else { DIGITAL_H };
                self.channels.push(ChannelStyle {
                    key: name.clone(),
                    label: None,
                    color,
                    height,
                    hidden: false,
                    analog,
                    glitch_s: None,
                    range: None,
                    probe: None,
                    offset: None,
                    unit: None,
                });
                // (a line made of an analog one: right under it, after those made of it before)
                let from_of = |n: &str| defs.iter().find(|x| x.name == n).map(|x| x.from.as_str());
                let from = from_of(&name);
                let under = from.and_then(|f| {
                    let i = self
                        .order
                        .iter()
                        .position(|r| matches!(r, RowKey::Channel(k) if k == f))?;
                    let more = self.order[i + 1..]
                        .iter()
                        .take_while(|r| matches!(r, RowKey::Channel(k) if from_of(k) == from))
                        .count();
                    Some(i + 1 + more)
                });
                let at = under.unwrap_or(self.order.len());
                self.order.insert(at, RowKey::Channel(name));
            }
        }
    }
    fn fresh(&mut self) -> u32 {
        self.next_id += 1;
        self.next_id
    }
    pub fn style(&self, key: &str) -> Option<&ChannelStyle> {
        self.channels.iter().find(|c| c.key == key)
    }
    pub fn style_mut(&mut self, key: &str) -> Option<&mut ChannelStyle> {
        self.channels.iter_mut().find(|c| c.key == key)
    }
    /// The name a channel is shown by where a bus's lines are told: a digital line made of a voltage and given no name
    /// goes by the voltage's ("CS", not "CS_d": the bus is on that wire). Alone, it is `full_name`.
    pub fn shown_name<'a>(&'a self, key: &'a str) -> &'a str {
        let key = self.made_of(key).unwrap_or(key);
        self.style(key).map(|s| s.shown_name()).unwrap_or(key)
    }
    /// The voltage a digital line was made of, where the line has no name of its own (`Derived::default_name`, which
    /// files and commands know it by).
    pub fn made_of(&self, key: &str) -> Option<&str> {
        self.made_by(key, &self.derived)
    }
    /// The same where the lines are made by `defs` (the reference's: `Reference::derived`).
    pub fn made_by<'a>(&self, key: &str, defs: &'a [crate::derived::Derived]) -> Option<&'a str> {
        let d = defs.iter().find(|d| d.name == key && d.default_named())?;
        let named = self.style(key).is_some_and(|s| s.label.is_some());
        (!named).then_some(d.from.as_str())
    }
    /// A channel's name where it stands alone (its card, a choice of lines): that of a digital line made of a voltage
    /// says what it is ("CS digital").
    pub fn full_name(&self, key: &str, lang: crate::text::Lang) -> String {
        let name = self.shown_name(key);
        match self.made_of(key) {
            Some(_) => digital_of(name, lang),
            None => name.to_string(),
        }
    }
    /// A row moved to place `to` of the order (clamped).
    pub fn move_row(&mut self, row: &RowKey, to: usize) -> bool {
        let Some(i) = self.order.iter().position(|r| r == row) else {
            return false;
        };
        let r = self.order.remove(i);
        let to = to.min(self.order.len());
        self.order.insert(to, r);
        true
    }
    /// The rows of channels `keys` moved one place up (or down) together: each past the row before (after) it that
    /// is not one of them, their order among themselves kept (one at the end stays, and those against it too).
    /// Whether any moved.
    pub fn move_rows(&mut self, keys: &[String], up: bool) -> bool {
        let picked = |r: &RowKey| matches!(r, RowKey::Channel(k) if keys.contains(k));
        let n = self.order.len();
        let mut moved = false;
        // `blocked`: the row past this one is picked and did not move (an end, or one against it)
        let mut blocked = true;
        let idx: Vec<usize> = if up { (0..n).collect() } else { (0..n).rev().collect() };
        for (j, &i) in idx.iter().enumerate() {
            if !picked(&self.order[i]) {
                blocked = false;
                continue;
            }
            if j == 0 || blocked {
                blocked = true;
                continue;
            }
            let other = idx[j - 1];
            self.order.swap(i, other);
            moved = true;
            blocked = false;
        }
        moved
    }

    /// The rows `rows` (those in the order; theirs kept) taken out and put back together just before the row
    /// `before` (or, if that is one of them, the first row after it that is not), at the end with `None`. A
    /// drop in a list. Whether the order changed.
    pub fn move_rows_before(&mut self, rows: &[RowKey], before: Option<&RowKey>) -> bool {
        let old = self.order.clone();
        let taken = |r: &RowKey| rows.contains(r);
        // the row they go before: `before`, or past the moved ones after it
        let anchor = before.and_then(|b| {
            let i = old.iter().position(|r| r == b)?;
            old[i..].iter().find(|r| !taken(r)).cloned()
        });
        let (moved, mut rest): (Vec<RowKey>, Vec<RowKey>) = old.iter().cloned().partition(|r| taken(r));
        if moved.is_empty() {
            return false;
        }
        let at = anchor
            .and_then(|a| rest.iter().position(|r| *r == a))
            .unwrap_or(rest.len());
        rest.splice(at..at, moved);
        self.order = rest;
        self.order != old
    }

    /// A new group of channels; its id.
    pub fn add_group(&mut self, name: &str, members: Vec<String>) -> GroupId {
        let id = GroupId(self.fresh());
        // a channel is in one group at most
        for g in &mut self.groups {
            g.members.retain(|m| !members.contains(m));
        }
        // the members brought together where the first of them is
        if let Some(first) = self
            .order
            .iter()
            .position(|r| matches!(r, RowKey::Channel(k) if members.contains(k)))
        {
            let is_member = |r: &RowKey| matches!(r, RowKey::Channel(k) if members.contains(k));
            let moved: Vec<RowKey> = self.order.iter().filter(|r| is_member(r)).cloned().collect();
            let mut rest: Vec<RowKey> = self.order.iter().filter(|r| !is_member(r)).cloned().collect();
            rest.splice(first..first, moved);
            self.order = rest;
        }
        self.groups.push(Group {
            id,
            name: name.into(),
            members,
            collapsed: false,
        });
        id
    }
    pub fn remove_group(&mut self, id: GroupId) -> bool {
        let n = self.groups.len();
        self.groups.retain(|g| g.id != id);
        n != self.groups.len()
    }
    pub fn group_mut(&mut self, id: GroupId) -> Option<&mut Group> {
        self.groups.iter_mut().find(|g| g.id == id)
    }
    fn group_of(&self, key: &str) -> Option<&Group> {
        self.groups.iter().find(|g| g.members.iter().any(|m| m == key))
    }
    /// A new bus of lines (MSB first), shown after its first line; its id.
    pub fn add_bus(&mut self, name: &str, lines: Vec<String>, radix: Radix) -> BusId {
        let id = BusId(self.fresh());
        let color = PALETTE[(self.buses.len() + 3) % PALETTE.len()];
        let at = self
            .order
            .iter()
            .position(|r| matches!(r, RowKey::Channel(k) if lines.contains(k)))
            .unwrap_or(self.order.len());
        self.order.insert(at, RowKey::Bus(id));
        self.buses.push(Bus {
            id,
            name: name.into(),
            lines,
            radix,
            color,
        });
        id
    }
    pub fn remove_bus(&mut self, id: BusId) -> bool {
        let n = self.buses.len();
        self.buses.retain(|b| b.id != id);
        self.order.retain(|r| *r != RowKey::Bus(id));
        n != self.buses.len()
    }
    pub fn bus(&self, id: BusId) -> Option<&Bus> {
        self.buses.iter().find(|b| b.id == id)
    }
    pub fn bus_mut(&mut self, id: BusId) -> Option<&mut Bus> {
        self.buses.iter_mut().find(|b| b.id == id)
    }

    /// The channels hidden (their keys, in the layout's order of styles).
    pub fn hidden_keys(&self) -> Vec<String> {
        self.channels
            .iter()
            .filter(|c| c.hidden)
            .map(|c| c.key.clone())
            .collect()
    }

    /// The scale every lane's height is drawn at: the one set by hand, else the fitted one.
    pub fn scale(&self) -> f32 {
        self.lane_scale
            .unwrap_or(if self.fit_scale > 0.0 { self.fit_scale } else { 1.0 })
    }

    /// The lanes of a wave view, top to bottom, at the scale they are drawn at (`scale`).
    pub fn lanes(&self, doc: &Document) -> Vec<Lane> {
        let k = self.scale();
        let mut v = self.lanes_at_one(doc);
        if (k - 1.0).abs() > 1e-6 {
            for l in v.iter_mut().filter(|l| !l.thin) {
                l.height = (l.height * k).round();
            }
        }
        v
    }

    /// The lanes at their own heights (scale 1).
    pub fn lanes_at_one(&self, doc: &Document) -> Vec<Lane> {
        let mut out = vec![];
        let claims = doc.analysis.as_ref().map(|a| &a.claims[..]).unwrap_or(&[]);
        let shown = |ci: usize| !self.hidden_claims.contains(&ci);
        let ann_color = Rgba::rgb(0x90, 0x90, 0x90);
        // whether a line has a place on the screen (hidden, what is read of it is folded with it)
        let placed = |key: &str| self.style(key).is_some() && self.group_of(key).is_none_or(|g| !g.collapsed);
        // the rows of a bus that stand under line `under` (None: those whose line has no place on the screen)
        let add_claim = |out: &mut Vec<Lane>, ci: usize, under: Option<&str>| {
            let c = &claims[ci];
            // its rows (`rows`: a layer each, or several in one: an I2C bus's, an SPI bus's, a UART's); their labels are put in words by `label_lanes`
            let (rows, more) = crate::rows::shown_of(c, self);
            let here = |line: Option<&str>| match under {
                Some(key) => line == Some(key),
                None => !line.is_some_and(placed),
            };
            let mut head = true;
            for (n, r) in rows.iter().enumerate() {
                if !here(crate::rows::line_of_row(c, r)) {
                    continue;
                }
                let kind = match r.kind {
                    crate::rows::RowKind::Layer(li) => LaneKind::Ann { claim: ci, layer: li },
                    crate::rows::RowKind::Merged(m) => LaneKind::Ann {
                        claim: ci,
                        layer: m.lane,
                    },
                };
                out.push(Lane {
                    kind,
                    height: ANN_H,
                    label: format!("{} {}", c.protocol, r.key),
                    color: ann_color,
                    tag: String::new(),
                    thin: false,
                    head: std::mem::take(&mut head),
                    row: r.key.clone(),
                    more: if n == 0 { more } else { 0 },
                });
            }
            if here(c.anchor.as_deref()) && c.unread.as_ref().is_some_and(|u| !u.is_empty()) {
                out.push(Lane {
                    kind: LaneKind::Unread { claim: ci },
                    height: UNREAD_H,
                    label: String::new(),
                    color: ann_color,
                    tag: String::new(),
                    thin: false,
                    head: false,
                    row: String::new(),
                    more: 0,
                });
            }
        };
        let mut headed: Vec<GroupId> = vec![];
        for row in &self.order {
            match row {
                RowKey::Channel(key) => {
                    let Some(st) = self.style(key) else { continue };
                    if let Some(g) = self.group_of(key) {
                        if !headed.contains(&g.id) {
                            headed.push(g.id);
                            out.push(Lane {
                                kind: LaneKind::Group(g.id),
                                height: GROUP_H,
                                label: g.name.clone(),
                                color: st.color,
                                tag: String::new(),
                                thin: false,
                                head: false,
                                row: String::new(),
                                more: 0,
                            });
                        }
                        if g.collapsed {
                            continue;
                        }
                    }
                    if st.hidden {
                        // a hidden channel: a thin lane of its name (the layers read on it folded with it), or
                        // none at all (`omit_hidden`)
                        let kind = if st.analog {
                            doc.analog.iter().position(|a| a.name == *key).map(LaneKind::Analog)
                        } else {
                            doc.lines.iter().position(|l| l.name == *key).map(LaneKind::Digital)
                        };
                        if let (false, Some(kind)) = (self.omit_hidden, kind) {
                            out.push(Lane {
                                kind,
                                height: THIN_H,
                                label: st.shown_name().into(),
                                color: st.color,
                                tag: String::new(),
                                thin: true,
                                head: false,
                                row: String::new(),
                                more: 0,
                            });
                        }
                        continue;
                    }
                    if st.analog {
                        if let Some(i) = doc.analog.iter().position(|a| a.name == *key) {
                            out.push(Lane {
                                kind: LaneKind::Analog(i),
                                height: st.height,
                                label: st.shown_name().into(),
                                color: st.color,
                                tag: String::new(),
                                thin: false,
                                head: false,
                                row: String::new(),
                                more: 0,
                            });
                        }
                        continue;
                    }
                    let Some(i) = doc.lines.iter().position(|l| l.name == *key) else {
                        continue;
                    };
                    out.push(Lane {
                        kind: LaneKind::Digital(i),
                        height: st.height,
                        label: st.shown_name().into(),
                        color: st.color,
                        tag: doc
                            .analysis
                            .as_ref()
                            .map(|a| crate::lane_info::tag(&crate::lane_info::roles_of(a, key), st.shown_name()))
                            .unwrap_or_default(),
                        thin: false,
                        head: false,
                        row: String::new(),
                        more: 0,
                    });
                    for ci in (0..claims.len()).filter(|&ci| shown(ci)) {
                        add_claim(&mut out, ci, Some(key));
                    }
                }
                RowKey::Bus(id) => {
                    if let Some(b) = self.bus(*id) {
                        out.push(Lane {
                            kind: LaneKind::Bus(*id),
                            height: BUS_H,
                            label: b.name.clone(),
                            color: b.color,
                            tag: String::new(),
                            thin: false,
                            head: false,
                            row: String::new(),
                            more: 0,
                        });
                    }
                }
            }
        }
        // the rows with no line of their own on the screen, at the end: of no line, of one let go (a digital line made
        // of a voltage: until the next analysis is there), or of one in a folded group. One whose line is hidden is
        // folded with it (not shown: the line's eye brings both back)
        for ci in (0..claims.len()).filter(|&ci| shown(ci)) {
            add_claim(&mut out, ci, None);
        }
        out
    }
}

/// An analog line's vertical scale as typed: "LO..HI" (either order), one value V for 0..V, empty for none
/// (`Some(None)`); `None` when it is not a scale.
pub fn parse_range(text: &str) -> Option<Option<[f64; 2]>> {
    let t = text.trim();
    if t.is_empty() {
        return Some(None);
    }
    let num = |x: &str| x.trim().parse::<f64>().ok().filter(|v| v.is_finite());
    let (a, b) = match t.split_once("..") {
        Some((a, b)) => (num(a)?, num(b)?),
        None => (0.0, num(t)?),
    };
    let (lo, hi) = (a.min(b), a.max(b));
    if hi - lo <= 0.0 {
        return None;
    }
    Some(Some([lo, hi]))
}

/// A probe's attenuation as typed ("10", "x10", "×10", "10x"; empty: none); None when not a number above 0.
pub fn parse_probe(text: &str) -> Option<Option<f64>> {
    let t = text.trim();
    let t = t.strip_prefix(['x', 'X', '×']).unwrap_or(t);
    let t = t.strip_suffix(['x', 'X', '×']).unwrap_or(t).trim();
    if t.is_empty() {
        return Some(None);
    }
    let v: f64 = t.parse().ok().filter(|v: &f64| v.is_finite() && *v > 0.0)?;
    Some((v != 1.0).then_some(v))
}

/// A unit as typed ("A", "mA", "°C"; empty: the line's own); None when too long (16 characters) or holding a
/// control character, a space or a bracket (it is written in a CSV's head as `name (unit)`).
pub fn parse_unit(text: &str) -> Option<Option<String>> {
    let t = text.trim();
    if t.is_empty() {
        return Some(None);
    }
    if t.chars().count() > 16
        || t.chars()
            .any(|c| c.is_control() || c.is_whitespace() || "()[],\"".contains(c))
    {
        return None;
    }
    Some(Some(t.to_string()))
}

/// An offset as typed ("-1.5", "+0.2"; empty: none); None when not a number.
pub fn parse_offset(text: &str) -> Option<Option<f64>> {
    let t = text.trim();
    if t.is_empty() {
        return Some(None);
    }
    let v: f64 = t
        .strip_prefix('+')
        .unwrap_or(t)
        .trim()
        .parse()
        .ok()
        .filter(|v: &f64| v.is_finite())?;
    Some((v != 0.0).then_some(v))
}

/// A scale as typed back ("0..3.3").
pub fn range_text(r: [f64; 2]) -> String {
    format!("{}..{}", r[0], r[1])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn radix_and_colours() {
        assert_eq!(Radix::Hex.format(0x4a, 8), "0x4a");
        assert_eq!(Radix::Bin.format(5, 4), "0b0101");
        assert_eq!(Radix::Dec.format(200, 8), "200");
        assert_eq!(Radix::Ascii.format(b'A' as u64, 8), "'A'");
        assert_eq!(Radix::Ascii.format(0x0a, 8), "\\n");
        assert_eq!(Radix::Ascii.format(0x1b, 8), "\\x1b");
        assert_eq!(Rgba::from_hex("#102030").unwrap().hex(), "#102030");
        assert_eq!(Rgba::from_hex("#10203040").unwrap().0, [0x10, 0x20, 0x30, 0x40]);
        assert!(Rgba::from_hex("102030").is_none());
    }

    #[test]
    fn picked_rows_moved_together() {
        let ch = |k: &str| RowKey::Channel(k.into());
        let names = |l: &Layout| {
            l.order
                .iter()
                .map(|r| match r {
                    RowKey::Channel(k) => k.clone(),
                    RowKey::Bus(_) => "bus".into(),
                })
                .collect::<Vec<_>>()
                .join(" ")
        };
        let mut l = Layout {
            order: vec![ch("a"), ch("P"), RowKey::Bus(BusId(1)), ch("Q"), ch("b")],
            ..Default::default()
        };
        let pq = ["P".to_string(), "Q".to_string()];
        assert!(l.move_rows(&pq, true));
        assert_eq!(names(&l), "P a Q bus b");
        // P against the top stays, Q past a
        assert!(l.move_rows(&pq, true));
        assert_eq!(names(&l), "P Q a bus b");
        assert!(!l.move_rows(&pq, true));
        assert!(l.move_rows(&pq, false));
        assert_eq!(names(&l), "a P Q bus b");
        assert!(l.move_rows(&pq, false));
        assert!(l.move_rows(&pq, false));
        assert_eq!(names(&l), "a bus b P Q");
        assert!(!l.move_rows(&pq, false));
    }

    #[test]
    fn rows_dropped_before_a_row() {
        let ch = |k: &str| RowKey::Channel(k.into());
        let names = |l: &Layout| {
            l.order
                .iter()
                .map(|r| match r {
                    RowKey::Channel(k) => k.clone(),
                    RowKey::Bus(_) => "bus".into(),
                })
                .collect::<Vec<_>>()
                .join(" ")
        };
        let mut l = Layout {
            order: vec![ch("a"), ch("P"), RowKey::Bus(BusId(1)), ch("Q"), ch("b")],
            ..Layout::default()
        };
        // one row down past two
        assert!(l.move_rows_before(&[ch("a")], Some(&ch("Q"))));
        assert_eq!(names(&l), "P bus a Q b");
        // two together to the top, their order kept
        assert!(l.move_rows_before(&[ch("Q"), ch("P")], Some(&ch("P"))));
        assert_eq!(names(&l), "P Q bus a b");
        // before one of them: past it to the next not moved
        assert!(!l.move_rows_before(&[ch("P"), ch("Q")], Some(&ch("Q"))));
        assert!(l.move_rows_before(&[ch("P"), RowKey::Bus(BusId(1))], None));
        assert_eq!(names(&l), "Q a b P bus");
        assert!(!l.move_rows_before(&[ch("x")], None));
    }
}
