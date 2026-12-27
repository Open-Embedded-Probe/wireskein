//! Annotation items indexed by time (a track: one layer of one claim, e.g. I2C transactions, or its bits).
//!
//! Items sorted by start, with the running maximum of their ends: the items in [t0, t1) are found by two binary
//! searches whether they overlap or not. A view lays them out (`layout`): an item wide enough gets its full text,
//! narrower its short text, then a bare box; items under 2 px are merged into busy blocks with their count and worst
//! status; with far more items than pixels each pixel is looked up on its own (two searches a pixel, whatever the
//! count). A track of events at an instant (I2C's START and STOP: `Track::instant`) is laid out as marks of the same
//! width at every zoom (`AnnShape::Mark`), its text beside each where it fits.

use crate::{Tick, Viewport};

/// How an item reads (the order: worse later).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
#[repr(u8)]
pub enum Status {
    #[default]
    Ok = 0,
    /// read, but something is worth a look (a NACK, a likely claim)
    Note = 1,
    /// doubtful (an ambiguous claim, a frame read with a clock restored)
    Warn = 2,
    /// a check failed
    Error = 3,
    /// activity no item read (uninterpreted)
    Unread = 4,
}

impl Status {
    /// From its number (`as u8`); unknown numbers read as Unread.
    pub fn from_u8(v: u8) -> Status {
        match v {
            0 => Status::Ok,
            1 => Status::Note,
            2 => Status::Warn,
            3 => Status::Error,
            _ => Status::Unread,
        }
    }
}

/// How many of a merge's items read badly, by how: what a frontend shows of it is its share of the merge (a
/// half-percent of errors among half a million items is a thin line, not a band all red).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Tally {
    /// doubtful
    pub warn: u32,
    /// a check failed
    pub error: u32,
    /// activity no item read
    pub unread: u32,
}

impl Tally {
    /// One item's.
    pub fn of(s: Status) -> Tally {
        let mut t = Tally::default();
        t.add(s, 1);
        t
    }
    /// `n` items of status `s` counted.
    pub fn add(&mut self, s: Status, n: u32) {
        match s {
            Status::Warn => self.warn += n,
            Status::Error => self.error += n,
            Status::Unread => self.unread += n,
            Status::Ok | Status::Note => {}
        }
    }
    /// Another's counted in.
    pub fn merge(&mut self, o: Tally) {
        self.warn += o.warn;
        self.error += o.error;
        self.unread += o.unread;
    }
    /// The items that read badly.
    pub fn bad(&self) -> u32 {
        self.warn + self.error + self.unread
    }
    /// The worst status among them (Ok: none).
    pub fn worst(&self) -> Status {
        if self.unread > 0 {
            Status::Unread
        } else if self.error > 0 {
            Status::Error
        } else if self.warn > 0 {
            Status::Warn
        } else {
            Status::Ok
        }
    }
    /// Each bad status with its share of `n` items (0 to 1), worst first; the ones of none left out. What a
    /// frontend draws in each status's colour, as tall (or as wide) as its share.
    pub fn shares(&self, n: u32) -> Vec<(Status, f32)> {
        let n = n.max(self.bad()).max(1) as f32;
        [
            (Status::Unread, self.unread),
            (Status::Error, self.error),
            (Status::Warn, self.warn),
        ]
        .into_iter()
        .filter(|&(_, k)| k > 0)
        .map(|(s, k)| (s, k as f32 / n))
        .collect()
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Item {
    pub s: Tick,
    pub e: Tick,
    pub status: Status,
    /// the caller's id of the item (e.g. its row in the results list)
    pub id: u32,
}

/// One track of items.
#[derive(Default, Debug)]
pub struct Track {
    pub name: String,
    items: Vec<Item>,
    /// every item's full and short text, one after another (offsets: 2 an item and one at the end)
    buf: String,
    off: Vec<u32>,
    max_e: Vec<Tick>,
    /// indices of the items whose status is Warn or worse, in order
    bad: Vec<u32>,
    /// of those, the ones whose status is Error, and Unread (a stretch's tally by four binary searches)
    errs: Vec<u32>,
    unread: Vec<u32>,
    /// its items are events at an instant (I2C's START and STOP): laid out as marks (`AnnShape::Mark`)
    instant: bool,
}

/// Half the width of an event's mark (`AnnShape::Mark`): however far the view is zoomed out, an event at an instant
/// is a mark this wide each side of its instant, and the pointer finds it there.
pub const MARK_HALF: f32 = 4.0;
/// The gap between a mark and its text.
pub const MARK_GAP: f32 = 2.0;

/// An item or a merge of items laid out in a view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AnnShape {
    /// one item: its index in the track, its box and how much of its text fits
    Box {
        x0: f32,
        x1: f32,
        idx: u32,
        fit: Fit,
        status: Status,
    },
    /// an event at an instant (`Track::instant`): its x, its index in the track, how much of its text fits right of
    /// its mark in the room to the next mark (`room`: where that room ends) and its status
    Mark {
        x: f32,
        idx: u32,
        fit: Fit,
        status: Status,
        room: f32,
    },
    /// items too narrow to tell apart: how many, the worst status among them, and how many of them read badly
    Busy {
        x0: f32,
        x1: f32,
        n: u32,
        status: Status,
        tally: Tally,
    },
}

/// A text cut short has this many characters or more besides the short text's.
const CUT_MORE: usize = 4;
/// A short text cut keeps so many characters at least.
const CUT_LEAST: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    Full,
    /// so many bytes of the full text and "…"
    Cut(u16),
    Short,
    /// so many bytes of the short text and "…"
    CutShort(u16),
    None,
}

/// How many bytes of `t`, cut between words, go in `room` characters with "…" (up to two characters wide).
fn cut_at(t: &str, room: usize) -> usize {
    let end = t.char_indices().nth(room.saturating_sub(2)).map_or(t.len(), |c| c.0);
    let whole = t[end..].starts_with(' ');
    // (a word cut rather than most of the room left empty: "A rele…", not "A…")
    let space = t[..end].rfind(' ').filter(|&s| !whole && 2 * s >= end);
    t[..space.unwrap_or(end)].trim_end_matches([' ', ',', ':']).len()
}

impl Track {
    /// A track of items with their full and short texts (sorted here by start).
    pub fn new(name: &str, mut items: Vec<(Item, String, String)>) -> Self {
        items.sort_by_key(|x| (x.0.s, x.0.e));
        let mut t = Track {
            name: name.into(),
            ..Default::default()
        };
        let mut m = Tick::MIN;
        for (i, (it, full, short)) in items.into_iter().enumerate() {
            let it = Item {
                e: it.e.max(it.s + 1),
                ..it
            };
            m = m.max(it.e);
            t.max_e.push(m);
            index_bad(&mut t.bad, &mut t.errs, &mut t.unread, i, it.status);
            t.items.push(it);
            t.off.push(t.buf.len() as u32);
            t.buf.push_str(&full);
            t.off.push(t.buf.len() as u32);
            t.buf.push_str(&short);
        }
        t.off.push(t.buf.len() as u32);
        t.buf.shrink_to_fit();
        t
    }
    /// The track's parts, to move it to another thread or wasm instance (`from_parts` makes it again): the items in
    /// order of start, every item's full and short text one after another, their offsets (2 an item and the end).
    pub fn parts(&self) -> (&[Item], &str, &[u32]) {
        (&self.items, &self.buf, &self.off)
    }
    /// A track from the parts `parts` gave (items already in order of start); the running ends and the bad index
    /// made again (one pass).
    pub fn from_parts(name: &str, items: Vec<Item>, buf: String, off: Vec<u32>) -> Self {
        assert_eq!(
            off.len(),
            2 * items.len() + 1,
            "two text offsets an item and one at the end"
        );
        let mut m = Tick::MIN;
        let mut max_e = Vec::with_capacity(items.len());
        let (mut bad, mut errs, mut unread) = (vec![], vec![], vec![]);
        for (i, it) in items.iter().enumerate() {
            m = m.max(it.e);
            max_e.push(m);
            index_bad(&mut bad, &mut errs, &mut unread, i, it.status);
        }
        Track {
            name: name.into(),
            items,
            buf,
            off,
            max_e,
            bad,
            errs,
            unread,
            instant: false,
        }
    }
    /// Every text put in other words by `f`.
    pub fn reword(&mut self, f: impl Fn(&str) -> String) {
        let (mut buf, mut off) = (String::with_capacity(self.buf.len()), vec![0]);
        for w in self.off.windows(2) {
            buf.push_str(&f(&self.buf[w[0] as usize..w[1] as usize]));
            off.push(buf.len() as u32);
        }
        (self.buf, self.off) = (buf, off);
    }
    /// The track as events at an instant (laid out as marks, `AnnShape::Mark`) or not.
    pub fn with_instant(mut self, instant: bool) -> Self {
        self.instant = instant;
        self
    }
    /// Whether its items are events at an instant.
    pub fn instant(&self) -> bool {
        self.instant
    }
    /// The tally of items [i0, i1) (in order of start): how many of them read badly, by how.
    pub fn tally(&self, i0: usize, i1: usize) -> Tally {
        let count =
            |v: &[u32]| (v.partition_point(|&b| (b as usize) < i1) - v.partition_point(|&b| (b as usize) < i0)) as u32;
        let (bad, error, unread) = (count(&self.bad), count(&self.errs), count(&self.unread));
        Tally {
            warn: bad - error - unread,
            error,
            unread,
        }
    }
    pub fn len(&self) -> usize {
        self.items.len()
    }
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
    pub fn item(&self, i: usize) -> &Item {
        &self.items[i]
    }
    pub fn items(&self) -> &[Item] {
        &self.items
    }
    pub fn text(&self, i: usize) -> &str {
        &self.buf[self.off[2 * i] as usize..self.off[2 * i + 1] as usize]
    }
    pub fn short(&self, i: usize) -> &str {
        &self.buf[self.off[2 * i + 1] as usize..self.off[2 * i + 2] as usize]
    }
    /// What of item `i`'s text `room` characters hold: the full text, what of it goes in where that says `CUT_MORE`
    /// more than the short one (cut between words), the short one, what of that goes in
    /// (`CUT_LEAST` characters or more).
    fn fit(&self, i: usize, room: usize) -> Fit {
        let (text, short) = (self.text(i), self.short(i));
        if text.chars().count() <= room {
            return Fit::Full;
        }
        let said = short.chars().count();
        let cut = cut_at(text, room);
        if let (Ok(n), true) = (u16::try_from(cut), text[..cut].chars().count() >= said + CUT_MORE) {
            return Fit::Cut(n);
        }
        if said <= room {
            return Fit::Short;
        }
        let cut = cut_at(short, room);
        match u16::try_from(cut) {
            Ok(n) if short[..cut].chars().count() >= CUT_LEAST => Fit::CutShort(n),
            _ => Fit::None,
        }
    }
    /// Item `i`'s text as it fits (`fit`).
    pub fn said(&self, i: usize, fit: Fit) -> Option<String> {
        match fit {
            Fit::Full => Some(self.text(i).into()),
            Fit::Cut(n) => Some(format!("{}…", &self.text(i)[..n as usize])),
            Fit::Short => Some(self.short(i).into()),
            Fit::CutShort(n) => Some(format!("{}…", &self.short(i)[..n as usize])),
            Fit::None => None,
        }
    }
    /// The items that overlap [t0, t1) are among this range (all of them, and with non-overlapping items only them).
    pub fn range(&self, t0: Tick, t1: Tick) -> std::ops::Range<usize> {
        let a = self.max_e.partition_point(|&e| e <= t0);
        let b = self.items.partition_point(|it| it.s < t1);
        a..b.max(a)
    }
    /// The item under tick t (the last to start among those covering it).
    pub fn hit(&self, t: Tick) -> Option<usize> {
        let r = self.range(t, t + 1);
        r.rev().find(|&i| self.items[i].s <= t && t < self.items[i].e)
    }
    /// The last item starting at or before t (the list's row for a time).
    pub fn index_at(&self, t: Tick) -> Option<usize> {
        self.items.partition_point(|it| it.s <= t).checked_sub(1)
    }
    /// The next item after `i` (or after tick t when `i` is None) whose status is at least Warn.
    pub fn next_bad(&self, after: Option<usize>, t: Tick) -> Option<usize> {
        let k = match after {
            Some(i) => self.bad.partition_point(|&b| (b as usize) <= i),
            None => self.bad.partition_point(|&b| self.items[b as usize].s <= t),
        };
        self.bad.get(k).map(|&b| b as usize)
    }
    pub fn prev_bad(&self, before: Option<usize>, t: Tick) -> Option<usize> {
        let k = match before {
            Some(i) => self.bad.partition_point(|&b| (b as usize) < i),
            None => self.bad.partition_point(|&b| self.items[b as usize].s < t),
        };
        k.checked_sub(1).map(|k| self.bad[k] as usize)
    }

    /// The track laid out for a view; `char_px` the width of a character, to tell which text fits. An item under
    /// 2 px with no other near it (an event at an instant: a START, a STOP) stays itself, a bare box of 1 px, so
    /// its tip and its row are there.
    pub fn layout(&self, vp: &Viewport, char_px: f32, out: &mut Vec<AnnShape>) {
        out.clear();
        let t0 = vp.t0.floor() as Tick;
        let t1 = vp.t1().ceil() as Tick;
        let r = self.range(t0, t1);
        let width = vp.width.max(1.0);
        if r.len() as f32 > 2.0 * width {
            self.layout_dense(vp, out);
            if self.instant {
                widen_marks(out);
            }
            return;
        }
        if self.instant {
            self.layout_marks(vp, char_px, r, out);
            return;
        }
        // (x0, x1, count, worst status, tally, the first item's index)
        type Run = (f32, f32, u32, Status, Tally, u32);
        let mut busy: Option<Run> = None;
        let flush = |busy: &mut Option<Run>, out: &mut Vec<AnnShape>| {
            if let Some((a, b, n, st, tally, first)) = busy.take() {
                if n == 1 {
                    out.push(AnnShape::Box {
                        x0: a,
                        x1: b,
                        idx: first,
                        fit: Fit::None,
                        status: st,
                    });
                    return;
                }
                out.push(AnnShape::Busy {
                    x0: a,
                    x1: b,
                    n,
                    status: st,
                    tally,
                });
            }
        };
        for i in r {
            let it = &self.items[i];
            if it.e as f64 <= vp.t0 {
                continue;
            }
            let x0 = vp.x_of(it.s as f64).max(-1.0);
            let x1 = vp.x_of(it.e as f64).min(width + 1.0);
            if x1 - x0 < 2.0 {
                match &mut busy {
                    Some((_, bx1, n, st, tally, _)) if x0 <= *bx1 + 1.0 => {
                        *bx1 = bx1.max(x1.max(x0 + 1.0));
                        *n += 1;
                        *st = (*st).max(it.status);
                        tally.add(it.status, 1);
                    }
                    _ => {
                        flush(&mut busy, out);
                        busy = Some((x0, x1.max(x0 + 1.0), 1, it.status, Tally::of(it.status), i as u32));
                    }
                }
                continue;
            }
            flush(&mut busy, out);
            let w = x1 - x0 - 6.0;
            let fit = self.fit(i, (w / char_px) as usize);
            out.push(AnnShape::Box {
                x0,
                x1,
                idx: i as u32,
                fit,
                status: it.status,
            });
        }
        flush(&mut busy, out);
    }

    /// Events at an instant laid out as marks: each a mark `MARK_HALF` each side of its instant, whatever the zoom;
    /// marks that would touch merged into one busy block as wide as their marks; a mark's text (full, else short)
    /// right of it where it fits before the next mark.
    fn layout_marks(&self, vp: &Viewport, char_px: f32, r: std::ops::Range<usize>, out: &mut Vec<AnnShape>) {
        let width = vp.width.max(1.0);
        // the groups of marks that touch: (first x, last x, first index, count, worst status, tally)
        let mut groups: Vec<(f32, f32, u32, u32, Status, Tally)> = vec![];
        for i in r {
            let it = &self.items[i];
            let x = vp.x_of(it.s as f64);
            if x < -MARK_HALF || x > width + MARK_HALF {
                continue;
            }
            match groups.last_mut() {
                Some(g) if x - g.1 < 2.0 * MARK_HALF + 1.0 => {
                    g.1 = x;
                    g.3 += 1;
                    g.4 = g.4.max(it.status);
                    g.5.add(it.status, 1);
                }
                _ => groups.push((x, x, i as u32, 1, it.status, Tally::of(it.status))),
            }
        }
        for (k, &(xa, xb, idx, n, status, tally)) in groups.iter().enumerate() {
            if n > 1 {
                out.push(AnnShape::Busy {
                    x0: xa - MARK_HALF,
                    x1: xb + MARK_HALF,
                    n,
                    status,
                    tally,
                });
                continue;
            }
            // the room for its text: to the next mark's left edge (or the view's end)
            let next = groups.get(k + 1).map_or(width, |g| g.0 - MARK_HALF - 2.0);
            let room = next - (xa + MARK_HALF + MARK_GAP) - 2.0;
            let i = idx as usize;
            let fit = self.fit(i, (room.max(0.0) / char_px) as usize);
            out.push(AnnShape::Mark {
                x: xa,
                idx,
                fit,
                status,
                room: next,
            });
        }
    }

    /// Far more items than pixels: each pixel's items counted by two searches, its tally (and so its worst status)
    /// by the bad indices. Pixels with nothing bad are merged; a pixel with something bad stays its own, so its
    /// share is its own.
    fn layout_dense(&self, vp: &Viewport, out: &mut Vec<AnnShape>) {
        let w = vp.width.ceil() as usize;
        let mut cur: Option<(f32, f32, u32, Tally)> = None;
        let flush = |cur: &mut Option<(f32, f32, u32, Tally)>, out: &mut Vec<AnnShape>| {
            if let Some((a, b, k, tally)) = cur.take() {
                out.push(AnnShape::Busy {
                    x0: a,
                    x1: b,
                    n: k,
                    status: tally.worst(),
                    tally,
                });
            }
        };
        let mut i0 = self.items.partition_point(|it| (it.s as f64) < vp.t0);
        for x in 0..w {
            let tb = vp.t_of(x as f32 + 1.0);
            let i1 = self.items.partition_point(|it| (it.s as f64) < tb);
            let n = (i1 - i0) as u32;
            if n == 0 {
                flush(&mut cur, out);
                i0 = i1;
                continue;
            }
            let tally = self.tally(i0, i1);
            match &mut cur {
                Some((_, b, k, t)) if t.bad() == 0 && tally.bad() == 0 => {
                    *b = x as f32 + 1.0;
                    *k += n;
                }
                _ => {
                    flush(&mut cur, out);
                    cur = Some((x as f32, x as f32 + 1.0, n, tally));
                }
            }
            i0 = i1;
        }
        flush(&mut cur, out);
    }

    pub fn mem_bytes(&self) -> usize {
        self.items.capacity() * std::mem::size_of::<Item>()
            + self.max_e.capacity() * 8
            + (self.bad.capacity() + self.errs.capacity() + self.unread.capacity()) * 4
            + self.buf.capacity()
            + self.off.capacity() * 4
    }
}

/// A dense layout of events at an instant (`layout_dense`'s busy blocks) widened to their marks: each block
/// `MARK_HALF` more each side, the blocks that then touch merged (their counts and tallies summed).
fn widen_marks(out: &mut Vec<AnnShape>) {
    let mut merged: Vec<AnnShape> = Vec::with_capacity(out.len());
    for s in out.drain(..) {
        let AnnShape::Busy {
            x0,
            x1,
            n,
            status,
            tally,
        } = s
        else {
            merged.push(s);
            continue;
        };
        let (x0, x1) = (x0 - MARK_HALF, x1 + MARK_HALF);
        if let Some(AnnShape::Busy {
            x1: px1,
            n: pn,
            status: ps,
            tally: pt,
            ..
        }) = merged.last_mut()
            && x0 <= *px1
        {
            *px1 = px1.max(x1);
            *pn += n;
            *ps = (*ps).max(status);
            pt.merge(tally);
            continue;
        }
        merged.push(AnnShape::Busy {
            x0,
            x1,
            n,
            status,
            tally,
        });
    }
    *out = merged;
}

/// Item `i` of status `s` put in the bad indices (Warn or worse; Error; Unread).
fn index_bad(bad: &mut Vec<u32>, errs: &mut Vec<u32>, unread: &mut Vec<u32>, i: usize, s: Status) {
    if s >= Status::Warn {
        bad.push(i as u32);
    }
    match s {
        Status::Error => errs.push(i as u32),
        Status::Unread => unread.push(i as u32),
        _ => {}
    }
}
