//! What a capture has taken so far, handed to whoever watches it while it runs (bench/notes/2026-11-25-gui-study.ja.md
//! §18.6, §18.8): a window's waveform drawn as the samples come.
//!
//! The spool that puts a stream together already turns its bytes into each line's bits; with a watcher
//! (`Ctl::watching`) it also counts each line's changes in what it put together since the last time
//! (`spool::SpoolWorker::watch`) and, at each of its polls (`stream::collect`'s, about every 200 ms), hands that over
//! as a [`Live`]: per part of the capture and line, the changes themselves while they are few
//! ([`EDGES_MAX`]), else per bin of 2^shift samples the changes in it and the levels at its ends (a view's summary,
//! [`BINS_MAX`] bins at most). The work is a pass over the bits in words of 64 samples, as much as the data.
//!
//! The watcher never holds the capture back (a device's IN side never waits for the host, §42): the spool puts each
//! `Live` on a bounded queue ([`LiveQueue`]) and goes on; a thread of its own takes them off and calls the watcher.
//! When the watcher is slower than the spool the queue drops its oldest and counts it ([`Live::missed`]): the
//! picture gets coarser, the capture never slower. The capture itself is whole either way (the spool keeps it all).

use std::collections::VecDeque;
use std::sync::{Condvar, Mutex};

/// The changes of a line kept one by one in a `Live`, at most (more: bins).
pub const EDGES_MAX: usize = 4096;
/// The bins of a line in a `Live`, at most (more: twice as wide).
pub const BINS_MAX: usize = 4096;
/// The narrowest bin: 2^6 samples (a word of bits).
pub const BIN_SHIFT_MIN: u32 = 6;
/// The `Live`s waiting for a watcher, at most (more: the oldest dropped).
pub const QUEUE: usize = 8;

/// A line's changes in a span.
#[derive(Debug, Clone, PartialEq)]
pub enum Changes {
    /// every change: the sample of its part at which the line takes its new level, in order
    Edges(Vec<u64>),
    /// per bin of 2^shift samples of its part (bin j: samples [j << shift, (j + 1) << shift), cut to the span; the
    /// first is bin `first`): the changes in it (a change at its first sample counted in it), and its ends: bit 0
    /// the level just before its first sample in the span, bit 1 the level at its last (a view's summary level)
    Bins {
        shift: u32,
        first: u64,
        count: Vec<u32>,
        ends: Vec<u8>,
    },
    /// not told (a line kept reduced over intervals)
    Unknown,
}

/// A line in a span: its level just before the span's first sample (the first sample's own for a part's first
/// span) and its changes.
#[derive(Debug, Clone, PartialEq)]
pub struct LiveLine {
    pub name: String,
    pub before: u8,
    pub changes: Changes,
}

/// What came of one part of the capture since the last `Live`: samples [first, first + samples) of part `part`,
/// which starts at `tick0` of its take (a timeline's tick, as the capture's parts give it).
#[derive(Debug, Clone, PartialEq)]
pub struct LiveSpan {
    pub part: usize,
    pub tick0: i64,
    pub first: u64,
    pub samples: u64,
    pub lines: Vec<LiveLine>,
}

/// What a capture has taken since the last `Live`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Live {
    /// which take of the capture (a stream is one; a repeat's segments, each read through a spool of its own, one
    /// each, in order; counted from 0 per `Ctl`)
    pub run: u64,
    /// the parts it reached, in order (more than one when a loss cut one)
    pub spans: Vec<LiveSpan>,
    /// `Live`s dropped since the last one the watcher got (it was too slow)
    pub missed: u64,
    /// the take's last
    pub last: bool,
}

impl Live {
    /// Whether it says nothing new.
    pub fn is_empty(&self) -> bool {
        self.spans.is_empty()
    }
}

struct Q<T> {
    items: VecDeque<T>,
    dropped: u64,
    told: u64,
    closed: bool,
}

/// A queue of at most `cap` items that never makes its writer wait: when full, its oldest item is dropped and
/// counted. Its reader waits for the next one (`pop_wait`) or takes what is there (`try_pop`).
pub struct LiveQueue<T = Live> {
    q: Mutex<Q<T>>,
    cv: Condvar,
    cap: usize,
}

impl<T> LiveQueue<T> {
    pub fn new(cap: usize) -> LiveQueue<T> {
        LiveQueue {
            q: Mutex::new(Q {
                items: VecDeque::new(),
                dropped: 0,
                told: 0,
                closed: false,
            }),
            cv: Condvar::new(),
            cap: cap.max(1),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Q<T>> {
        self.q.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// An item in (the oldest dropped when full). Never waits but for the lock, which no one holds long.
    pub fn push(&self, x: T) {
        let mut q = self.lock();
        if q.items.len() >= self.cap {
            q.items.pop_front();
            q.dropped += 1;
        }
        q.items.push_back(x);
        drop(q);
        self.cv.notify_one();
    }

    /// The next item and how many were dropped since the last one taken, waiting for it; None once closed and
    /// empty.
    pub fn pop_wait(&self) -> Option<(T, u64)> {
        let mut q = self.lock();
        loop {
            if let Some(x) = q.items.pop_front() {
                let missed = q.dropped - q.told;
                q.told = q.dropped;
                return Some((x, missed));
            }
            if q.closed {
                return None;
            }
            q = self.cv.wait(q).unwrap_or_else(|e| e.into_inner());
        }
    }

    /// The next item if there is one (and how many were dropped since the last one taken).
    pub fn try_pop(&self) -> Option<(T, u64)> {
        let mut q = self.lock();
        let x = q.items.pop_front()?;
        let missed = q.dropped - q.told;
        q.told = q.dropped;
        Some((x, missed))
    }

    /// Everything there now, in order, with how many were dropped before it.
    pub fn drain(&self) -> (Vec<T>, u64) {
        let mut q = self.lock();
        let missed = q.dropped - q.told;
        q.told = q.dropped;
        (q.items.drain(..).collect(), missed)
    }

    /// No more items: the reader ends once it took what is there.
    pub fn close(&self) {
        self.lock().closed = true;
        self.cv.notify_all();
    }

    /// The items dropped so far.
    pub fn dropped(&self) -> u64 {
        self.lock().dropped
    }

    pub fn len(&self) -> usize {
        self.lock().items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Bins being made of a line's bits (`Changes::Bins`).
#[derive(Debug, Clone)]
struct BinBuild {
    shift: u32,
    first: u64,
    count: Vec<u32>,
    ends: Vec<u8>,
    /// the level at the last sample put in
    lvl: u8,
}

impl BinBuild {
    fn new(shift: u32, at: u64, before: u8) -> BinBuild {
        BinBuild {
            shift,
            first: at >> shift,
            count: vec![],
            ends: vec![],
            lvl: before,
        }
    }

    /// Samples from p0 on, all in one bin, with `changes` in them and the level `end` at the last (the bins before
    /// it with no change filled in).
    #[inline]
    fn add(&mut self, p0: u64, changes: u32, end: u8) {
        loop {
            let j = p0 >> self.shift;
            let next = self.first + self.count.len() as u64;
            if j < next {
                let i = (j - self.first) as usize;
                self.count[i] = self.count[i].saturating_add(changes);
                self.ends[i] = (self.ends[i] & 1) | (end << 1);
                break;
            }
            let at_j = j == next;
            let (c, e) = if at_j {
                (changes, self.lvl | (end << 1))
            } else {
                (0, self.lvl | (self.lvl << 1))
            };
            self.count.push(c);
            self.ends.push(e);
            if self.count.len() > BINS_MAX {
                self.coarser();
            }
            if at_j {
                break;
            }
        }
        self.lvl = end;
    }

    /// A change at sample p (a bin of one's own when it begins one).
    fn edge(&mut self, p: u64) {
        let end = self.lvl ^ 1;
        self.add(p, 1, end);
    }

    /// Bins twice as wide.
    fn coarser(&mut self) {
        let mut count: Vec<u32> = Vec::with_capacity(self.count.len() / 2 + 1);
        let mut ends: Vec<u8> = Vec::with_capacity(count.capacity());
        let first = self.first >> 1;
        for (k, (&c, &e)) in self.count.iter().zip(&self.ends).enumerate() {
            let j = (self.first + k as u64) >> 1;
            let i = (j - first) as usize;
            if i < count.len() {
                count[i] = count[i].saturating_add(c);
                ends[i] = (ends[i] & 1) | (e & 2);
            } else {
                count.push(c);
                ends.push(e);
            }
        }
        self.shift += 1;
        self.first = first;
        self.count = count;
        self.ends = ends;
    }
}

#[derive(Debug, Clone)]
enum LineAcc {
    Edges { before: u8, from: u64, edges: Vec<u64> },
    Bins { before: u8, b: BinBuild },
    Unknown,
}

#[derive(Debug, Clone)]
struct SpanAcc {
    part: usize,
    tick0: i64,
    first: u64,
    samples: u64,
    lines: Vec<LineAcc>,
}

/// The word of 64 samples at word `k` of a line's bits (zeros past the end).
#[inline]
fn word(bits: &[u8], k: usize) -> u64 {
    let a = k * 8;
    if a + 8 <= bits.len() {
        u64::from_le_bytes(bits[a..a + 8].try_into().expect("8 bytes"))
    } else {
        let mut b = [0u8; 8];
        let rest = bits.len().saturating_sub(a);
        b[..rest].copy_from_slice(&bits[a..a + rest]);
        u64::from_le_bytes(b)
    }
}

/// `n` samples of a line's bits from sample `at` of its part (`prev`: the level just before `at`) into `acc`.
fn feed(acc: &mut LineAcc, prev: &mut u8, bits: &[u8], at: u64, n: usize) {
    let words = n.div_ceil(64);
    for k in 0..words {
        let m = (n - k * 64).min(64) as u32;
        let mask = if m == 64 { u64::MAX } else { (1u64 << m) - 1 };
        let w = word(bits, k) & mask;
        let d = (w ^ ((w << 1) | *prev as u64)) & mask;
        let end = ((w >> (m - 1)) & 1) as u8;
        let p = at + (k as u64) * 64;
        if let LineAcc::Edges { before, from, edges } = acc {
            if edges.len() + (d.count_ones() as usize) <= EDGES_MAX {
                let mut x = d;
                while x != 0 {
                    edges.push(p + x.trailing_zeros() as u64);
                    x &= x - 1;
                }
                *prev = end;
                continue;
            }
            // too many to keep one by one: bins from here on (those kept so far put in them)
            let mut b = BinBuild::new(BIN_SHIFT_MIN, *from, *before);
            for &e in edges.iter() {
                b.edge(e);
            }
            *acc = LineAcc::Bins { before: *before, b };
        }
        if let LineAcc::Bins { b, .. } = acc {
            let edge = ((p >> b.shift) + 1) << b.shift;
            if edge >= p + m as u64 {
                b.add(p, d.count_ones(), end);
            } else {
                // a bin's first sample inside the word: the word in two
                let s = (edge - p) as u32;
                let lo = (1u64 << s) - 1;
                b.add(p, (d & lo).count_ones(), ((w >> (s - 1)) & 1) as u8);
                b.add(edge, (d & !lo).count_ones(), end);
            }
        }
        *prev = end;
    }
}

/// What a spool has put together since its last `Live` (on the spool's thread; `spool::Spool::watch`).
pub struct LiveAcc {
    names: Vec<String>,
    run: u64,
    queue: std::sync::Arc<LiveQueue>,
    spans: Vec<SpanAcc>,
    /// per line, the level at the last sample put together of the part `part`
    prev: Vec<u8>,
    part: Option<usize>,
}

impl LiveAcc {
    pub fn new(names: Vec<String>, run: u64, queue: std::sync::Arc<LiveQueue>) -> LiveAcc {
        LiveAcc {
            prev: vec![0; names.len()],
            names,
            run,
            queue,
            spans: vec![],
            part: None,
        }
    }

    /// `n` samples from sample `first` of part `part` (at `tick0`), each line's bits (None: a line not told, kept
    /// reduced).
    pub fn put(&mut self, part: usize, tick0: i64, first: u64, n: u64, cols: &[Option<&[u8]>]) {
        if n == 0 {
            return;
        }
        let new_part = self.part != Some(part);
        if new_part {
            for (k, c) in cols.iter().enumerate() {
                if let (Some(bits), Some(p)) = (c, self.prev.get_mut(k)) {
                    *p = bits.first().map(|b| b & 1).unwrap_or(0);
                }
            }
            self.part = Some(part);
        }
        let follows = self
            .spans
            .last()
            .is_some_and(|s| s.part == part && s.first + s.samples == first);
        if !follows {
            let lines = cols
                .iter()
                .enumerate()
                .map(|(k, c)| match c {
                    Some(_) => LineAcc::Edges {
                        before: self.prev.get(k).copied().unwrap_or(0),
                        from: first,
                        edges: vec![],
                    },
                    None => LineAcc::Unknown,
                })
                .collect();
            self.spans.push(SpanAcc {
                part,
                tick0,
                first,
                samples: 0,
                lines,
            });
        }
        let span = self.spans.last_mut().expect("a span");
        for (k, c) in cols.iter().enumerate() {
            if let (Some(bits), Some(acc), Some(prev)) = (c, span.lines.get_mut(k), self.prev.get_mut(k)) {
                feed(acc, prev, bits, first, n as usize);
            }
        }
        span.samples += n;
    }

    /// What was put together since the last time, on the queue (`last`: the take's end, said even when nothing
    /// came).
    pub fn flush(&mut self, last: bool) {
        if self.spans.is_empty() && !last {
            return;
        }
        let spans = std::mem::take(&mut self.spans)
            .into_iter()
            .map(|s| LiveSpan {
                part: s.part,
                tick0: s.tick0,
                first: s.first,
                samples: s.samples,
                lines: s
                    .lines
                    .into_iter()
                    .zip(&self.names)
                    .map(|(l, name)| match l {
                        LineAcc::Edges { before, edges, .. } => LiveLine {
                            name: name.clone(),
                            before,
                            changes: Changes::Edges(edges),
                        },
                        LineAcc::Bins { before, b } => LiveLine {
                            name: name.clone(),
                            before,
                            changes: Changes::Bins {
                                shift: b.shift,
                                first: b.first,
                                count: b.count,
                                ends: b.ends,
                            },
                        },
                        LineAcc::Unknown => LiveLine {
                            name: name.clone(),
                            before: 0,
                            changes: Changes::Unknown,
                        },
                    })
                    .collect(),
            })
            .collect();
        self.queue.push(Live {
            run: self.run,
            spans,
            missed: 0,
            last,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn pack(levels: &[u8]) -> Vec<u8> {
        let mut out = vec![0u8; levels.len().div_ceil(8)];
        for (i, &l) in levels.iter().enumerate() {
            out[i / 8] |= (l & 1) << (i % 8);
        }
        out
    }

    fn edges_of(levels: &[u8]) -> Vec<u64> {
        (1..levels.len())
            .filter(|&i| levels[i] != levels[i - 1])
            .map(|i| i as u64)
            .collect()
    }

    #[test]
    fn changes_one_by_one_then_bins_as_a_summary() {
        // a line of 3000 samples: slow at first, then a toggle every sample from 1000 on; put in odd pieces
        let mut lv = vec![0u8; 3000];
        for (i, l) in lv.iter_mut().enumerate() {
            *l = if i < 1000 { ((i / 37) & 1) as u8 } else { (i & 1) as u8 };
        }
        let q = Arc::new(LiveQueue::new(8));
        let mut a = LiveAcc::new(vec!["A".into()], 0, q.clone());
        let mut at = 0usize;
        for n in [13usize, 300, 687, 2000] {
            let bits = pack(&lv[at..at + n]);
            a.put(0, 0, at as u64, n as u64, &[Some(&bits)]);
            at += n;
            if at == 1000 {
                a.flush(false);
            }
        }
        a.flush(true);
        let (first, _) = q.try_pop().unwrap();
        let (second, _) = q.try_pop().unwrap();
        assert!(second.last && !first.last);
        // the first 1000 samples: every change, as the bits have them
        let s = &first.spans[0];
        assert_eq!((s.first, s.samples), (0, 1000));
        let Changes::Edges(e) = &s.lines[0].changes else {
            panic!()
        };
        assert_eq!(*e, edges_of(&lv[..1000]));
        // the rest: 1999 changes, over EDGES_MAX? no: 2000 - fits; bins only past the cap
        let s = &second.spans[0];
        assert_eq!(s.lines[0].before, lv[999]);
        let Changes::Edges(e) = &s.lines[0].changes else {
            panic!()
        };
        assert_eq!(e.len(), 2000);
        assert_eq!(e[0], 1000);

        // past the cap: bins whose counts and ends are the bits'
        let n = 3 * EDGES_MAX + 77;
        let lv: Vec<u8> = (0..n).map(|i| ((i * 7 / 5) & 1) as u8).collect();
        let mut a = LiveAcc::new(vec!["A".into()], 0, q.clone());
        let mut at = 0;
        for n in [100usize, 5000, n - 5100] {
            let bits = pack(&lv[at..at + n]);
            a.put(0, 0, at as u64, n as u64, &[Some(&bits)]);
            at += n;
        }
        a.flush(true);
        let (l, _) = q.try_pop().unwrap();
        let Changes::Bins {
            shift,
            first,
            count,
            ends,
        } = &l.spans[0].lines[0].changes
        else {
            panic!("bins")
        };
        assert!(count.len() <= BINS_MAX);
        assert_eq!(*first, 0);
        let all = edges_of(&lv);
        for (k, (&c, &e)) in count.iter().zip(ends).enumerate() {
            let (a, b) = ((k as u64) << shift, (((k + 1) as u64) << shift).min(n as u64));
            let want = all.iter().filter(|&&p| p >= a && p < b).count() as u32;
            assert_eq!(c, want, "bin {k}");
            let before = if a == 0 { lv[0] } else { lv[a as usize - 1] };
            assert_eq!(e, before | (lv[b as usize - 1] << 1), "bin {k}");
        }
    }

    #[test]
    fn a_queue_drops_its_oldest_and_counts() {
        let q: LiveQueue<u32> = LiveQueue::new(3);
        for k in 0..5 {
            q.push(k);
        }
        assert_eq!(q.dropped(), 2);
        assert_eq!(q.try_pop(), Some((2, 2)));
        assert_eq!(q.try_pop(), Some((3, 0)));
        q.push(9);
        q.close();
        assert_eq!(q.drain(), (vec![4, 9], 0));
        assert_eq!(q.pop_wait(), None);
    }
}
