//! SPI (R2 of bench/notes/2026-11-24-rust-plan.ja.md), after the idea of Python's declared SPI (`decl/spi.toml`) and
//! the bench's light reader: a clock, a select or none (the clock's bursts then), one or more data lines keeping to the
//! clock; each window's bits sampled on the edge away from where the data changes, MSB first. The evidence is windows
//! of whole bytes, the clock's edges inside the windows, the data changing inside them once a bit, data that is no
//! one value, and how many windows.

use crate::Candidate;
use crate::kernels::{deglitch, median};
use crate::sampled::Sampled;
use crate::sync::{edges_to, keeping};
use crate::view::{Channel, View};
use serde_json::{Map, Value, json};
use std::cell::{OnceCell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

pub const CLEAN: f64 = 0.3; // a run under this share of the clock's half period is noise
pub const DATA_KEEPS: f64 = 0.5; // a data line keeps to the clock this well at least
pub const DATA_KEEPS_FEW: f64 = 0.2; // ... and this well where the clock is of whole bytes, a few of them: few changes
pub const DATA_BETWEEN: f64 = 0.75; // a line changing between the bytes keeps to it by Python's measure, this well ...
pub const BETWEEN_MIN: usize = 16; // ... of this many changes or more
pub const SCALE: f64 = 5.0; // the words of whole-byte windows counted as 1 - exp(-n / SCALE)
pub const IDLE_WORD: i64 = 0xFF; // what fills a line that says nothing
pub const SAID_SCALE: f64 = 16.0; // the words that are no filling counted as 1 - exp(-n / SAID_SCALE)
pub const FRAMED_PART: f64 = 0.2; // a line left out this surely of the bus: the select's framing counts no words
pub const CS_FEWER: usize = 8; // a select changes this many times less than the clock at least
pub const SELECT_USED: f64 = 0.5; // a select's windows holding the clock, this share for a whole score
const WAKE_CLOCKS: usize = 74; // an SD card's before its first command
pub const SINGLE_WINDOW: f64 = 0.5; // a select of a single window, standing alone, weighs this much
/// A lone burst of the clock without a select (its framing the gap alone, one frame): Python's single_frame_penalty
/// (0.5) times the chance one frame fits "8n" by itself (1 - 1/8, its count_frames) - read, weakly, not refused; a
/// reading only (`reading_only`): with no framing of its own it is any clocked bus's burst (an I2S's, a cropped
/// capture's), so it is read where pins are named for it (a test's, a spec's) and never claimed
pub const SINGLE_BURST: f64 = 0.5 * (1.0 - 1.0 / 8.0);
pub const SNUG_FREE: f64 = 0.25; // a select's margin before its first transfer this share of the transfer, whole snug
pub const SELECTED: f64 = 0.95; // a line changing inside a select's windows this share or more of the changes chance
// would leave outside them (its outside share at most 1 - SELECTED of the windows' share of time left) is its data too ...
pub const SELECTED_MIN: usize = 8; // ... with this many changes at least, ...
pub const SELECTED_FAST: f64 = 3.0; // ... beside a clock of this half period at most (too few phases to keep to)
pub const SELECT_MIN_BITS: usize = 2; // sampling edges a select's window holds at least for a transfer
pub const DATA_MAX: usize = 8; // data lines read together at most (QSPI's 4, an octal SPI's 8)

pub(crate) struct Clock {
    pub(crate) edges: Vec<i64>,
    pub(crate) rises: Vec<i64>,
    pub(crate) falls: Vec<i64>,
    pub(crate) half: f64,
    pub(crate) initial: u8,
}

/// What the readings on a clock, as one view takes it, share: each is read with many selects and sets of data lines,
/// and this is the same in all of them, worked out once.
struct Paced {
    /// the capture's lines, by their place, with the noise at the clock's period out, and how well each keeps to the
    /// clock (`unexplained`)
    beside: Vec<(OnceCell<Vec<i64>>, OnceCell<f64>)>,
    /// the median between its falls and between its rises
    unit: [OnceCell<f64>; 2],
    /// its bursts (`transfers_of`)
    bursts: OnceCell<Vec<(i64, i64)>>,
}

impl Paced {
    fn new(view: &View) -> Paced {
        Paced {
            beside: view.channels.iter().map(|_| Default::default()).collect(),
            unit: Default::default(),
            bursts: OnceCell::new(),
        }
    }
}

/// A data line as a reading takes it on a clock, the same whatever it is read with.
struct Line {
    /// its changes, the noise out (`CLEAN`)
    changes: Rc<Vec<i64>>,
    /// the middle distance of its changes from the clock's falls and from its rises (None: no changes, or no clock)
    from: [Option<f64>; 2],
    /// `kernels::divided`, a bit the median between the clock's falls and between its rises
    divided: [OnceCell<f64>; 2],
}

/// The data lines read on a clock so far, by their names: of one settling of the lines (a name with other changes is
/// another's).
#[derive(Default)]
struct Lines(RefCell<BTreeMap<String, Rc<Line>>>);

impl Lines {
    fn line(&self, d: &Channel, ck: &Clock) -> Rc<Line> {
        if let Some(l) = self.0.borrow().get(d.name) {
            return l.clone();
        }
        let changes = deglitch(d.edges, (CLEAN * ck.half) as i64);
        let from = [&ck.falls, &ck.rises].map(|t| {
            if changes.is_empty() || t.len() < 2 {
                return None;
            }
            let ds: Vec<f64> = changes
                .iter()
                .map(|&x| {
                    let j = t.partition_point(|&y| y < x).clamp(1, t.len() - 1);
                    (x - t[j]).abs().min((x - t[j - 1]).abs()) as f64
                })
                .collect();
            Some(median(&ds))
        });
        let l = Rc::new(Line {
            changes: Rc::new(changes),
            from,
            divided: Default::default(),
        });
        self.0.borrow_mut().insert(d.name.to_string(), l.clone());
        l
    }
}

/// How a line is made to settle: pulses taken out (spikes, crosstalk) or bounces merged at their first change.
pub(crate) type Clean = fn(&[i64], i64) -> Vec<i64>;

pub const BOUNCE_MERGE_WIDE: i64 = 8;

/// How wide a cleaning is at a clock of this half period: CLEAN of it; bounces merged over 8 samples at least where
/// the half period is long enough to keep its edges (a bounced clock's own median interval is a bounce's)
pub(crate) fn width(how: usize, half: f64) -> i64 {
    match how {
        1 => ((CLEAN * half) as i64).max(2).max(BOUNCE_MERGE_WIDE),
        2 => ((SHORTEST * half).round() as i64).max(2),
        3 | 4 | GRIDDED => REBUILD_DATA,
        AS_IS => 0,
        _ => ((CLEAN * half) as i64).max(2),
    }
}

/// The runs shorter than k taken out, the shortest first, each with its own two changes (`views.pulses_out`): a
/// fast clock's bounces, too wide for a pulse filter of a third of its half and too near its edges to merge.
pub(crate) fn shortest(e: &[i64], k: i64) -> Vec<i64> {
    crate::kernels::shortest_first(e, k)
}

pub const SHORTEST: f64 = 0.6;
/// The view of the lines as they are (Python's first view of a clocked group): a clock of a few samples a period has
/// runs of a sample of its own, which every cleaning takes out with the clock (`views.own_short_runs`)
pub const AS_IS: usize = 5;
/// The view of the clock rebuilt on a grid of a fractional half period (Python's third rebuilt view)
pub const GRIDDED: usize = 6;
pub const CLEAN_NAMES: [&str; 7] = [
    "pulses",
    "bounces",
    "shortest",
    "rebuilt_refused",
    "rebuilt_followed",
    "as_is",
    "rebuilt_gridded",
];
pub const REBUILD_DATA: i64 = 4; // ticks: the data and select lines' bounces merged beside a rebuilt clock
pub const REBUILD_SHORT: f64 = 0.02; // a clock's runs half its median or less, this share or more ...
pub const REBUILD_FEW: usize = 4; // ... and this many at least: views with the clock rebuilt from its period

/// Whether a clock's short runs are a bounce's: enough of them, side by side (a spike's stand alone).
pub(crate) fn bounced(e: &[i64]) -> bool {
    let r: Vec<f64> = e.windows(2).map(|w| (w[1] - w[0]) as f64).collect();
    if r.len() < 16 {
        return false;
    }
    let m = median(&r);
    let short: Vec<bool> = r.iter().map(|&x| x <= 0.5 * m).collect();
    let n = short.iter().filter(|&&x| x).count();
    if n < REBUILD_FEW || (n as f64) < REBUILD_SHORT * r.len() as f64 {
        return false;
    }
    let s2: Vec<bool> = r.iter().map(|&x| x < 0.5 * m + 1.0).collect();
    let pairs = s2.windows(2).filter(|w| w[0] && w[1]).count() as f64;
    pairs * 2.0 >= 0.5 * s2.iter().filter(|&&x| x).count() as f64
}

pub(crate) fn clock_of(ch: &Channel, clean: Clean, how: usize) -> Option<Clock> {
    if ch.edges.len() < 8 {
        return None;
    }
    let d: Vec<f64> = ch.edges.windows(2).map(|w| (w[1] - w[0]) as f64).collect();
    let half = median(&d);
    let c = match how {
        3 => crate::rebuild::refused(ch.edges, ch.initial),
        4 => crate::rebuild::followed(ch.edges, ch.initial),
        GRIDDED => crate::rebuild::gridded(ch.edges, ch.initial),
        AS_IS => ch.edges.to_vec(),
        _ => clean(ch.edges, width(how, half)),
    };
    if c.len() < 8 {
        return None;
    }
    let d: Vec<f64> = c.windows(2).map(|w| (w[1] - w[0]) as f64).collect();
    let half = crate::sync::half_period(&c, median(&d));
    let cc = Channel::new(ch.name, ch.initial, &c);
    let (rises, falls) = (edges_to(&cc, 1), edges_to(&cc, 0));
    Some(Clock {
        edges: c,
        rises,
        falls,
        half,
        initial: ch.initial,
    })
}

/// The windows of the transfers: a select's level holding most of the clock's changes, or the clock's bursts.
/// The windows (start, end), and the select's active level where there is one.
pub(crate) type Windows = (Vec<(i64, i64)>, Option<u8>);

pub const BYTE_APART: f64 = 2.5; // a clock's rests between bytes, over this many half periods where none is longer ...
pub const FEW_BYTES: usize = 16; // windows of whole bytes that are a few
pub const BYTES_APART: usize = 3; // ... so many bytes at least, each of whole eights
pub const BYTE_REST: f64 = 1.8; // ... a rest of less than a clock, where every byte has it ...
pub const BYTES_REST: usize = 8; // ... so many at least, each of eight clocks

/// `active`: the select's active level the hints give (`cs_active`), taken as it is.
pub(crate) fn windows(ck: &Clock, cs: Option<&Channel>, n: i64, active: Option<u8>) -> Option<Windows> {
    let ce = &ck.edges;
    if let Some(cs) = cs {
        let ke = deglitch(cs.edges, (2.0 * ck.half) as i64);
        if ke.len() < 2 {
            return None;
        }
        let mut bounds = vec![0];
        bounds.extend(&ke);
        bounds.push(n);
        // the active level: the one whose windows hold the clock's bursts one by one, snugly (the margins before and
        // after its edges no longer than their span and a few half periods); where both do as well, the one holding
        // more of the clock (a select of a target among several: the others' transfers fall in its idle level)
        let mut cnt = [0usize; 2];
        let mut snug = [0usize; 2];
        for i in 0..bounds.len() - 1 {
            let lv = (cs.initial as usize + i) & 1;
            let (a, b) = (bounds[i], bounds[i + 1]);
            let lo = ce.partition_point(|&x| x < a);
            let hi = ce.partition_point(|&x| x < b);
            cnt[lv] += hi - lo;
            if hi > lo && i > 0 && i + 2 < bounds.len() {
                let (f, l) = (ce[lo], ce[hi - 1]);
                if (f - a) + (b - l) <= (l - f).max(1) + (4.0 * ck.half) as i64 {
                    snug[lv] += 1;
                }
            }
        }
        let act = match active {
            Some(a) => (a & 1) as usize,
            None => usize::from((snug[1], cnt[1]) > (snug[0], cnt[0])),
        };
        let w = (0..bounds.len() - 1)
            .filter(|&i| (cs.initial as usize + i) & 1 == act)
            .map(|i| (bounds[i], bounds[i + 1]))
            .collect();
        return Some((w, Some(act as u8)));
    }
    let gaps: Vec<f64> = ce.windows(2).map(|w| (w[1] - w[0]) as f64).collect();
    let m = median(&gaps);
    let apart = |over: f64| {
        let mut w = vec![];
        let mut a = ce[0];
        for i in 0..gaps.len() {
            if gaps[i] > over * m {
                w.push((a, ce[i] + 1));
                a = ce[i + 1];
            }
        }
        w.push((a, ce[ce.len() - 1] + 1));
        w
    };
    let w = apart(4.0);
    if w.len() == 1 {
        // (a clock that never stops for so long, but rests a little after every eight: a few bytes sent by a program,
        // 3.6 half periods apart - an AVR's programmer, of sigrok-dumps)
        let bytes = apart(BYTE_APART);
        let whole = |&(a, b): &(i64, i64)| {
            let k = ce.partition_point(|&x| x < b) - ce.partition_point(|&x| x < a);
            k > 0 && k.is_multiple_of(16)
        };
        if bytes.len() >= BYTES_APART && bytes.iter().all(whole) {
            return Some((bytes, None));
        }
        // (and less than a clock after each of many: a controller that sends word by word)
        let bytes = apart(BYTE_REST);
        let one = |&&(a, b): &&(i64, i64)| ce.partition_point(|&x| x < b) - ce.partition_point(|&x| x < a) == 16;
        if bytes.len() >= BYTES_REST
            && bytes.iter().all(whole)
            && bytes.iter().filter(one).count() * 10 >= bytes.len() * 9
        {
            return Some((bytes, None));
        }
    }
    Some((w, None))
}

pub const TRANSFER_EDGES: usize = 4; // a burst of the clock with this many changes at least is a transfer (two bits)

/// The clock's bursts that can be transfers: a lone pulse (a spike on a clock read as it is) holds no bit.
fn transfers_of(ce: &[i64]) -> Vec<(i64, i64)> {
    crate::sync::bursts(ce)
        .into_iter()
        .filter(|&(a, b)| ce.partition_point(|&x| x <= b) - ce.partition_point(|&x| x < a) >= TRANSFER_EDGES)
        .collect()
}

fn level_at(e: &[i64], initial: u8, t: i64) -> u8 {
    initial ^ (e.partition_point(|&x| x <= t) as u8 & 1)
}

/// How much of the bus a reading leaves unexplained: a line it does not read whose changes gather in its transfers'
/// windows past chance (the windows' share of the capture) is a line of the same bus - a data line it could not
/// read, under a neighbour's crosstalk - and the reading is of a part of the bus only. Each such line's changes
/// counted with its runs shorter than a clock period out (a data bit lasts a period; crosstalk's pulses of a tick or
/// two do not), its excess over chance weighed by how many changes fall inside (a few gather by chance) and by how it
/// keeps to the clock as data does (another bus's line, busy while this one is, gathers in the windows too, but at no
/// phase of this clock); the most such line's, 0..1, and its name.
fn unexplained<'a>(
    view: &View<'a>,
    clk: &Channel,
    ck: &Clock,
    cs: Option<&Channel>,
    datas: &[&Channel],
    ww: &[(i64, i64)],
    paced: &Paced,
) -> (f64, Option<&'a str>) {
    let n = view.n_samples;
    let span: i64 = ww.iter().map(|&(a, b)| (b.min(n) - a.max(0)).max(0)).sum();
    let chance = span as f64 / n.max(1) as f64;
    if chance >= 1.0 {
        return (0.0, None);
    }
    let period = ((2.0 * ck.half).round() as i64).max(2);
    let cc = Channel::new(clk.name, ck.initial, &ck.edges);
    let mut worst = (0.0, None);
    for (ch, (e, keeps)) in view.channels.iter().zip(&paced.beside) {
        if ch.name == clk.name || cs.is_some_and(|c| c.name == ch.name) || datas.iter().any(|d| d.name == ch.name) {
            continue;
        }
        let e = e.get_or_init(|| deglitch(ch.edges, period));
        if e.is_empty() {
            continue;
        }
        let k = e
            .iter()
            .filter(|&&x| {
                let i = ww.partition_point(|&(a, _)| a <= x);
                i > 0 && x < ww[i - 1].1
            })
            .count();
        let lift = ((k as f64 / e.len() as f64 - chance) / (1.0 - chance)).max(0.0);
        if lift == 0.0 {
            continue;
        }
        let keeps = *keeps.get_or_init(|| keeping(e, &cc));
        let u = lift * (1.0 - (-(k as f64) / SCALE).exp()) * (keeps / DATA_KEEPS).min(1.0);
        if u > worst.0 {
            worst = (u, Some(ch.name));
        }
    }
    worst
}

pub const ROLE_DATA: f64 = 0.75; // a data line's runs shorter than this share of the clock's period are no bit of it
pub const ROLE_INSIDE: f64 = 0.5; // a line's changes in the frames past chance (their share of the time): this share
pub const ROLE_PHASE: f64 = 0.75; // ... of those, this share a quarter period or more from every sampling edge
pub const ROLE_Z: f64 = 3.0; // ... and that many past chance (a half) by this many standard deviations
pub const ROLE_MIN: usize = 8; // ... this many of them at least
pub const ROLE_BITS: usize = 7; // the clock's periods in the frames at least: a byte's
pub const ROLE_FEW: usize = 3; // ... or this many, every one at one place of the clock's period: this rarely by chance, ...
pub const ROLE_CHANCE: f64 = 0.003;
pub const ROLE_EVEN: f64 = 1e-6; // a reading with lines it found this much surer at least than one of the same lines
pub const ROLE_NEAR: f64 = 0.01; // ... a line of no part in the bus moving in its frames only this often at least
pub const ROLE_FREE: usize = 16; // a line as captured running on outside the frames, this many runs of it or more, ...
pub const ROLE_STEADY: f64 = 0.9; // ... this share of them of each level's middle length: a free clock, no data line
pub const ROLE_DUTY: f64 = 0.25; // ... its shorter level this share of its period at least (a coupled pulse is no clock's)
pub const ROLE_BYTE: usize = 16; // a clock's changes a byte: a line whose windows each hold another's whole bytes selects it
pub const ROLE_FRAMED: f64 = 0.95; // a select's windows at one level holding this share of the frames, each in one
pub const ROLE_SNUG: f64 = 0.5; // ... and this share of those windows snug at their start

/// A line's view in a role: (name, its changes there, how surely it is in that role).
/// A line the role step found: its name, its changes in its role's view, how surely it is in that role, and a
/// select's active level (the level of its windows holding the frames).
type RoleView<'a> = (&'a str, Vec<i64>, f64, Option<u8>);

/// The lines a reading leaves out that its frames say are its bus's (Python's `staged.spi_roles`): each line read in
/// the view of the role it is tried for, at the clock's scale - a data line holds a bit a period, a select a window
/// around transfers - its shorter runs taken out (shortest first): a line beside a fast neighbour takes its
/// crosstalk in pulses of a few samples where the bus is sampled a few times a period, which no cleaning at a share
/// of the clock's half period takes out, and the line is read as faster than the clock, never as its data or select
/// (rust plan notes §71). `t`: the reading's sampling edges, `frames`: [a, b) of them, `taken`: its lines. A line is
/// data where its changes (in that view) fall in the frames past chance and a quarter period or more from the
/// sampling edges, a select (where the reading has none) where its windows at one level hold the frames, each inside
/// one, in two windows at least, snug at their start. (data lines, selects) in the lines' order, a select's with how
/// surely it is one (the share of the frames its windows hold, times the share of them snug); and, where the selects
/// found share the frames, of `own` (the reading's data lines) those no data in that view, each with whether that view
/// is flat (fewer than ROLE_MIN changes left).
#[allow(clippy::type_complexity)]
fn roles<'a>(
    view: &View<'a>,
    t: &[i64],
    frames: &[(usize, usize)],
    taken: &[&str],
    has_select: bool,
    own: &[&str],
) -> (Vec<RoleView<'a>>, Vec<RoleView<'a>>, Vec<(&'a str, bool)>) {
    let b: Vec<(usize, usize)> = frames.iter().copied().filter(|&(a, b)| b >= a + 2).collect();
    let diffs: Vec<f64> = b
        .iter()
        .flat_map(|&(x, y)| t[x..y].windows(2).map(|w| (w[1] - w[0]) as f64))
        .collect();
    if diffs.len() < ROLE_BITS {
        return (vec![], vec![], vec![]);
    }
    let period = median(&diffs);
    let half_up = |x: f64| (x + 0.5).floor() as i64;
    let (k_data, k_sel) = (half_up(ROLE_DATA * period).max(2), half_up(period).max(2));
    // (a data line changes between a frame's first and last sampling edges, a select at its ends only)
    let first: Vec<i64> = b.iter().map(|&(x, _)| t[x]).collect();
    let last: Vec<i64> = b.iter().map(|&(_, y)| t[y - 1]).collect();
    let (lo, hi) = (&first, &last);
    let bits: usize = b.iter().map(|&(x, y)| y - x).sum();
    // (the frames' share of the capture: the share of a line's changes falling in them by chance)
    let n = view.n_samples;
    let span: i64 = lo
        .iter()
        .zip(hi.iter())
        .map(|(&a, &z)| (z.min(n) - a.max(0)).max(0))
        .sum();
    let chance = (span as f64 / n.max(1) as f64).min(1.0);
    // (a line's changes in the frames, and whether they are there past chance and one a bit at most)
    let framed = |e: &[i64]| {
        let ins: Vec<i64> = e
            .iter()
            .copied()
            .filter(|&v| {
                let j = lo.partition_point(|&a| a <= v);
                j > 0 && v <= hi[j - 1]
            })
            .collect();
        let k = ins.len() as f64;
        // (a change within a period of a frame's ends is neither in it nor out: the first bit set before its sampling
        // edge, the line let go after the last)
        let ends = e
            .iter()
            .filter(|&&v| {
                let (i, j) = (lo.partition_point(|&a| a <= v), hi.partition_point(|&z| z < v));
                i == j
                    && ((i < lo.len() && (lo[i] - v) as f64 <= period) || (i > 0 && (v - hi[i - 1]) as f64 <= period))
            })
            .count();
        let all = (e.len() - ends) as f64;
        let fits = k - chance * all >= ROLE_INSIDE * (1.0 - chance) * all && ins.len() <= bits;
        (ins, fits)
    };
    // (whether a line as captured runs on outside the frames as a clock of its own)
    let free = |raw: &[i64]| -> bool {
        // (the gap between two frames a change is in, None: in a frame)
        let at = |v: i64| {
            let i = lo.partition_point(|&a| a <= v);
            (i == hi.partition_point(|&z| z < v)).then_some(i)
        };
        let mut sides = [vec![], vec![]];
        for (i, w) in raw.windows(2).enumerate() {
            let a = at(w[0]);
            if a.is_some() && a == at(w[1]) {
                sides[i % 2].push((w[1] - w[0]) as f64);
            }
        }
        let n = sides[0].len() + sides[1].len();
        if n < ROLE_FREE || sides.iter().any(|x| x.is_empty()) {
            return false;
        }
        let mid = [median(&sides[0]), median(&sides[1])];
        let steady: usize = sides
            .iter()
            .zip(mid)
            .map(|(x, m)| x.iter().filter(|&&w| (w - m).abs() <= (m / 4.0).max(1.0)).count())
            .sum();
        mid[0].min(mid[1]) >= ROLE_DUTY * (mid[0] + mid[1]) && steady as f64 >= ROLE_STEADY * n as f64
    };
    // (whether a line as captured selects a bus of others: between its changes, by turns, another line stands still
    // and sends whole bytes of a clock's, 16 changes each, two windows of them at least)
    let selects = |raw: &[i64]| -> bool {
        raw.len() >= 4
            && view.channels.iter().any(|x| {
                if taken.contains(&x.name) || x.edges.len() < 2 * ROLE_BYTE {
                    return false;
                }
                let n: Vec<usize> = raw
                    .windows(2)
                    .map(|w| x.edges.partition_point(|&y| y < w[1]) - x.edges.partition_point(|&y| y <= w[0]))
                    .collect();
                [0, 1].into_iter().any(|side| {
                    let on = || n.iter().skip(side).step_by(2);
                    let mut off = n.iter().skip(1 - side).step_by(2);
                    on().count() >= 2 && off.all(|&k| k == 0) && on().all(|&k| k > 0 && k % ROLE_BYTE == 0)
                })
            })
    };
    // (`e`: the line's changes in a data line's view, `raw`: as captured)
    let moves_as_data = |e: &[i64], raw: &[i64]| {
        let (ins, fits) = framed(e);
        let k = ins.len() as f64;
        if ins.len() < ROLE_FEW || !fits {
            return false;
        }
        // (and alone between their two sampling edges: a data line changes once a bit at most - a line of another
        // bus at about the pace of a slower part of the frames changes twice in many, mixed-freqhop-16)
        let bit: Vec<usize> = ins.iter().map(|&v| t.partition_point(|&y| y < v)).collect();
        let alone = |i: usize| (i == 0 || bit[i - 1] != bit[i]) && (i + 1 == bit.len() || bit[i + 1] != bit[i]);
        let away = ins
            .iter()
            .enumerate()
            .filter(|&(i, &v)| {
                let j = bit[i].clamp(1, t.len() - 1);
                alone(i) && (v - t[j]).abs().min((v - t[j - 1]).abs()) as f64 >= period / 4.0
            })
            .count() as f64;
        // (half of them by chance: above it by ROLE_Z standard deviations - a few changes of another bus's line left
        // in its view fall there by chance)
        if ins.len() >= ROLE_MIN && away >= ROLE_PHASE * k && away - 0.5 * k >= ROLE_Z * 0.5 * k.sqrt() {
            // (a free clock at the bus's pace, sampled a few times a period: its halves taken out of the view but
            // where the bus's crosstalk stretched one, in the frames - spixtalk/multi-187, rust plan notes §95)
            return !free(raw);
        }
        // (a line moving all along, faster than a data line, has few changes only in its view: a free clock's halves
        // are taken out but where crosstalk stretched one, in the frames - spimulti-174 and -736 + xtalk:0.3, rust
        // plan notes §95)
        if away < k || !framed(raw).1 {
            return false;
        }
        // (few changes, every one away from the sampling edges: how likely a line of no part in the bus has them all
        // in the frames, at one place between two sampling edges. The arc they gather in, from the edge before or to
        // the edge after, of the period: k points in an arc of width w by chance, k w^(k-1); each in the frames by
        // chance, their share of the time - all of them ROLE_NEAR at least, a line beside a bus moving as it is used:
        // an enable, an interrupt)
        let arc = |d: &dyn Fn(usize, i64) -> i64| -> f64 {
            let x: Vec<i64> = ins
                .iter()
                .zip(&bit)
                .map(|(&v, &j)| d(j.clamp(1, t.len() - 1), v))
                .collect();
            (x.iter().max().unwrap() - x.iter().min().unwrap() + 1) as f64 / period
        };
        let w = arc(&|j, v| v - t[j - 1]).min(arc(&|j, v| t[j] - v)).min(1.0);
        2.0 * k * w.powf(k - 1.0) * chance.powf(k).max(ROLE_NEAR) <= ROLE_CHANCE
    };
    // (the select of another bus moves with that one's transfers, by chance in this one's frames: size/mixed-174 +
    // crop:0:0.25)
    let is_data = |e: &[i64], raw: &[i64]| moves_as_data(e, raw) && !selects(raw);
    let (mut data, mut sel) = (vec![], vec![]);
    // (line, level): the frames its windows hold at the scale holding most (`role_select_set`)
    let mut held_by: Vec<(&'a str, u8, Holds, Vec<i64>)> = vec![];
    // (a select's windows hold a frame from half a period inside its first and last sampling edges: the select's own
    // change moved past the frame's first edge by crosstalk's pulses its view takes out - spicsx/lowrate-31, 11 frames
    // of 12 held, its select's change a sample after the 6th frame's first sampling edge, rust plan notes §76)
    let near = (period / 2.0).floor() as i64;
    let hold_first: Vec<i64> = first.iter().map(|&f| f + near).collect();
    let hold_last: Vec<i64> = first
        .iter()
        .zip(&last)
        .map(|(&f, &l)| (l - near).max(f + near))
        .collect();
    for x in &view.channels {
        if taken.contains(&x.name) || x.edges.len() < 2 {
            continue;
        }
        let e = shortest(x.edges, k_data);
        if is_data(&e, x.edges) {
            data.push((x.name, e, 1.0, None));
            continue;
        }
        if has_select {
            continue;
        }
        // (a select's view at the clock's period, and at twice and four times that up to a frame's length: a select
        // beside a fast line takes its crosstalk in pulses so many that some run on past a period, splitting its
        // windows (spivar-1035 + xtalk:0.3, spicsx); its windows hold whole frames at every scale)
        let mut surest: Option<RoleView<'a>> = None;
        // (the frames each level leaves between two sampling edges in the finest view, the clock idle meanwhile: a
        // deselection, which no coarser view's window holds across)
        let fine = shortest(x.edges, k_sel);
        let cut = [0u8, 1].map(|a| idle_away(&fine, x.initial, a, t, &b));
        for k in select_scales(k_sel, &first, &last) {
            let e = shortest(x.edges, k);
            if e.len() < 2 {
                continue;
            }
            // (the share of the time the view keeps the line's level: a select's crosstalk pulses take little of it,
            // a free clock or a burst clock rubbed out at a coarse scale much - framing the frames as a slow line does)
            let kept = same_time(x, &Channel::new(x.name, x.initial, &e), n);
            for a in 0..2u8 {
                let Some(mut got) = select_holds(&e, x.initial, a, &hold_first, &hold_last, period, &cut[a as usize])
                else {
                    continue;
                };
                // (a select moves for its transfers: SELECT_USED of its windows at the level, at least, hold frames -
                // a selection with no clock in it is a select's too, a line toggling on its own frames few of its
                // windows. Once the select's changes against the frames' bits, a line changing more than an eighth
                // as often: a select of few transfers and some empty selections was none, spicsx-59, rust plan notes
                // §74)
                if (got.windows as f64) < SELECT_USED * level_windows(e.len(), x.initial, a) as f64 {
                    continue;
                }
                got.kept = kept;
                let count = got.held.iter().filter(|&&h| h).count();
                let at = held_by.iter().position(|h| h.0 == x.name && h.1 == a);
                if at.is_none_or(|i| count > held_by[i].2.held.iter().filter(|&&h| h).count()) {
                    let entry = (x.name, a, got.clone(), e.clone());
                    match at {
                        Some(i) => held_by[i] = entry,
                        None => held_by.push(entry),
                    }
                }
                if (count as f64) < ROLE_FRAMED * first.len() as f64 || got.windows < 2 {
                    continue;
                }
                // (as sure as its windows frame, are snug and keep the line; of the scales, the surest, then the
                // finest)
                let sure = count as f64 / first.len() as f64 * got.snug * kept;
                if surest.as_ref().is_none_or(|s| sure > s.2) {
                    surest = Some((x.name, e.clone(), sure, Some(a)));
                }
            }
        }
        sel.extend(surest);
    }
    // (each with whether its data view is flat: fewer than ROLE_MIN changes left)
    // (of the lines whose windows hold the frames, the surest only: the bus has one select, and a slow line idle
    // through bursts of transfers holds them as a session's select does - the other I2C's SDA, high between its
    // transactions, as sure as the bus's own select but for the time its view keeps (nack-50 + spike:0.1, a rival
    // read with each, rust plan notes §76); the first of the surest)
    if sel.len() > 1 {
        let top = sel
            .iter()
            .enumerate()
            .fold(0, |b, (i, x)| if x.2 > sel[b].2 { i } else { b });
        sel = vec![sel.swap_remove(top)];
    }
    let mut unfit: Vec<(&'a str, bool)> = vec![];
    if !has_select && sel.is_empty() {
        sel = role_select_set(&held_by);
        // (where selects share the frames, the reading's own data lines that are none in a data line's view -
        // ROLE_MIN changes there or more, not in the frames past chance or not between the sampling edges: a free
        // clock's crosstalk left, a slow PWM - are left out of its readings with them: read without a select, the
        // frames of every target, such a line kept to the clock by chance, and with the selects found it would be
        // read as the bus's data (spixtalk-35, spimulti-46 + xtalk:0.3:01))
        // (a line changing ROLE_MIN times or more as captured that its data view leaves with fewer, flat through the
        // frames - a free clock's burst away from them, rubbed out at the bus's pace - is no data either: read
        // without a select, it kept a level the frames read as bits, and with the selects found it would be every
        // target's (spimulti-1053 + xtalk:0.3:01, 107 + xtalk:0.3))
        if !sel.is_empty() {
            unfit = view
                .channels
                .iter()
                .filter(|x| own.contains(&x.name) && x.edges.len() >= ROLE_MIN)
                .filter_map(|x| {
                    let e = shortest(x.edges, k_data);
                    (!is_data(&e, x.edges)).then_some((x.name, e.len() < ROLE_MIN))
                })
                .collect();
        }
    }
    (data, sel, unfit)
}

/// The data lines of a reading that its frames read as no line (Python's `staged.spi_flat_data`): busy through the
/// frames as captured (ROLE_MIN changes or more between a frame's first and last sampling edges) and flat there in a
/// data line's view at the reading's pace (its runs under ROLE_DATA of the period out, shortest first: fewer than
/// ROLE_MIN changes left) - a free clock rubbed out, its crosstalk taken out with it, read as a line holding one
/// level through every word (spixtalk/multi-94, 147: a 2 MHz clock beside a bus at 100 kHz). `t`: the reading's
/// sampling edges, `frames`: [a, b) of them.
fn flat_data(t: &[i64], frames: &[(usize, usize)], lines: &[&Channel]) -> bool {
    let b: Vec<(usize, usize)> = frames.iter().copied().filter(|&(a, b)| b >= a + 2).collect();
    let diffs: Vec<f64> = b
        .iter()
        .flat_map(|&(x, y)| t[x..y].windows(2).map(|w| (w[1] - w[0]) as f64))
        .collect();
    if diffs.len() < ROLE_MIN {
        return false;
    }
    let period = median(&diffs);
    let k = ((ROLE_DATA * period + 0.5).floor() as i64).max(2);
    let lo: Vec<i64> = b.iter().map(|&(x, _)| t[x]).collect();
    let hi: Vec<i64> = b.iter().map(|&(_, y)| t[y - 1]).collect();
    let inside = |e: &[i64]| {
        e.iter()
            .filter(|&&v| {
                let j = lo.partition_point(|&a| a <= v);
                j > 0 && v <= hi[j - 1]
            })
            .count()
    };
    lines
        .iter()
        .any(|x| inside(x.edges) >= ROLE_MIN && inside(&shortest(x.edges, k)) < ROLE_MIN)
}

/// A line in a data line's view at a reading's pace: its runs under ROLE_DATA of the period out, shortest first
/// (Python's `staged.role_view`). `t`: the reading's sampling edges, `frames`: [a, b) of them.
fn role_view(t: &[i64], frames: &[(usize, usize)], edges: &[i64]) -> Vec<i64> {
    let diffs: Vec<f64> = frames
        .iter()
        .filter(|&&(a, b)| b >= a + 2)
        .flat_map(|&(x, y)| t[x..y].windows(2).map(|w| (w[1] - w[0]) as f64))
        .collect();
    if diffs.is_empty() {
        return edges.to_vec();
    }
    shortest(edges, ((ROLE_DATA * median(&diffs) + 0.5).floor() as i64).max(2))
}

/// How far a line's changes `e` keep to a reading's frames past chance (Python's `staged.role_past`): the share of
/// them between a frame's first and last sampling edges over the frames' share of the capture's time (chance), in a
/// change's standard deviations at chance ((share - chance) / sqrt(chance (1 - chance)), 0 at chance or under):
/// frames over most of the capture hold a line's changes by chance, few frames over a little of it do not. `t`: the
/// reading's sampling edges, `frames`: [a, b) of them.
fn role_past(n: i64, t: &[i64], frames: &[(usize, usize)], e: &[i64]) -> f64 {
    let b: Vec<(usize, usize)> = frames.iter().copied().filter(|&(a, b)| b >= a + 2).collect();
    if b.is_empty() {
        return 0.0;
    }
    let lo: Vec<i64> = b.iter().map(|&(x, _)| t[x]).collect();
    let hi: Vec<i64> = b.iter().map(|&(_, y)| t[y - 1]).collect();
    let span: i64 = lo.iter().zip(&hi).map(|(&a, &z)| (z.min(n) - a.max(0)).max(0)).sum();
    let chance = (span as f64 / n.max(1) as f64).min(1.0);
    if e.is_empty() || chance <= 0.0 || chance >= 1.0 {
        return 0.0;
    }
    let inside = e
        .iter()
        .filter(|&&v| {
            let j = lo.partition_point(|&a| a <= v);
            j > 0 && v <= hi[j - 1]
        })
        .count();
    ((inside as f64 / e.len() as f64 - chance) / (chance * (1.0 - chance)).sqrt()).max(0.0)
}

pub const ROLE_SCALES: usize = 3; // a select's views: at the clock's period, and twice and four times it (up to a frame)
pub const ROLE_SET_MAX: usize = 8; // select-like lines tried in sets at most (a target on each: `role_select_set`)

/// The run lengths a select's views take out below: the clock's period, then doubled up to the frames' middle length
/// (a select's window holds a whole frame), ROLE_SCALES at most (Python's `staged._select_scales`).
fn select_scales(k: i64, first: &[i64], last: &[i64]) -> Vec<i64> {
    let spans: Vec<f64> = first.iter().zip(last).map(|(&f, &l)| (l - f) as f64).collect();
    let top = if spans.is_empty() { k } else { median(&spans) as i64 };
    let mut out = vec![k];
    while out.len() < ROLE_SCALES && 2 * out[out.len() - 1] <= top {
        out.push(2 * out[out.len() - 1]);
    }
    out
}

/// The frames a line's windows at one level hold, each whole inside one, how many windows hold them, and the share
/// of those windows snug at their start.
#[derive(Clone)]
struct Holds {
    held: Vec<bool>,
    windows: usize,
    snug: f64,
    /// the share of the time the view keeps the line's level (set by `roles`)
    kept: f64,
}

/// A line's windows at level `a` (its runs, the capture's first and last included) where it changes `changes` times
/// from `initial` (Python's `staged._level_windows`).
fn level_windows(changes: usize, initial: u8, a: u8) -> usize {
    let n = changes + 1;
    if initial == a { n.div_ceil(2) } else { n / 2 }
}

/// The frames (`b`: [a, b) of the sampling edges `t`) a line's view `e` leaves level `a` in between two of their
/// sampling edges, a run at the other level with no sampling edge in it: the clock idle while the select let go, a
/// deselection (Python's `staged._idle_away`). A coarser view rubs such a run out with crosstalk's pulses and holds the
/// selections on either side as one window, a frame of the transfers in them (tests/test_spi_select_toggling: 16
/// selections of a bit each read as a 16-bit transfer); a select's run let go under crosstalk while the clock runs on
/// holds a sampling edge (its view's runs are a period long at least, rust plan notes §75).
fn idle_away(e: &[i64], initial: u8, a: u8, t: &[i64], b: &[(usize, usize)]) -> Vec<bool> {
    b.iter()
        .map(|&(x, y)| {
            (x..y.saturating_sub(1)).any(|j| {
                let lo = e.partition_point(|&v| v <= t[j]);
                let hi = e.partition_point(|&v| v < t[j + 1]);
                // (a run between changes lo..hi, all strictly between the two edges, at the other level)
                (lo..hi.saturating_sub(1)).any(|m| (initial ^ ((m + 1) & 1) as u8) != a)
            })
        })
        .collect()
}

/// A line's windows at level `a` (Python's `staged._select_holds`): the frames they hold whole, and the share of the
/// windows snug at their start (made active just before the first frame it holds - a margin no longer than that frame
/// and two periods; another target's select holds the frames in its idle level, as a slow line does in its levels,
/// its windows starting anywhere before them). None where they hold none or are not snug.
fn select_holds(
    e: &[i64],
    initial: u8,
    a: u8,
    first: &[i64],
    last: &[i64],
    period: f64,
    cut: &[bool],
) -> Option<Holds> {
    // (the window each frame starts in, and whether it ends there too)
    let w: Vec<usize> = first.iter().map(|&f| e.partition_point(|&y| y <= f)).collect();
    let held: Vec<bool> = last
        .iter()
        .zip(&w)
        .zip(cut)
        .map(|((&l, &wi), &c)| !c && e.partition_point(|&y| y < l) == wi && (initial ^ (wi & 1) as u8) == a)
        .collect();
    if !held.iter().any(|&h| h) {
        return None;
    }
    let windows: std::collections::BTreeSet<usize> = (0..w.len()).filter(|&i| held[i]).map(|i| w[i]).collect();
    let mut seen_w = std::collections::BTreeSet::new();
    let (mut started, mut snug, mut leads) = (0usize, 0usize, vec![]);
    for i in 0..w.len() {
        if !held[i] || w[i] == 0 || !seen_w.insert(w[i]) {
            continue;
        }
        started += 1;
        leads.push(first[i] - e[w[i] - 1]);
        if ((first[i] - e[w[i] - 1]) as f64) <= (last[i] - first[i]) as f64 + 2.0 * period {
            snug += 1;
        }
    }
    // (or all of them the same time before it: kernels::steady)
    let snug = if started > 0 && !crate::kernels::steady(&leads) {
        snug as f64 / started as f64
    } else {
        1.0
    };
    (snug >= ROLE_SNUG).then_some(Holds {
        held,
        windows: windows.len(),
        snug,
        kept: 1.0,
    })
}

/// A target on each select (one clock and its data lines, a CS a target, rust plan notes §72; Python's
/// `staged._role_select_set`): where no line's windows hold the frames, the lines whose windows hold them between them:
/// each frame in one line's only, the lines two at least, together ROLE_FRAMED of the frames; of such sets the one
/// holding the most, then of the fewest lines, then the surest (spimulti + xtalk, spivar-1037: a select under
/// crosstalk read by no reading, the frames of its target read without one). `held_by`: (line, level, what its
/// windows hold, its view) in the lines' order; each line chosen in its view, as sure as the share the set holds times
/// its windows' snug share and the share of the time its view keeps the line's level, in the lines' order.
fn role_select_set<'a>(held_by: &[(&'a str, u8, Holds, Vec<i64>)]) -> Vec<RoleView<'a>> {
    let order: Vec<&str> = held_by.iter().fold(vec![], |mut o, h| {
        if !o.contains(&h.0) {
            o.push(h.0);
        }
        o
    });
    let count = |h: &Holds| h.held.iter().filter(|&&x| x).count();
    let mut cands: Vec<usize> = (0..held_by.len()).collect();
    cands.sort_by_key(|&i| {
        let h = &held_by[i];
        (
            std::cmp::Reverse(count(&h.2)),
            order.iter().position(|&o| o == h.0),
            h.1,
        )
    });
    cands.truncate(ROLE_SET_MAX);
    if cands.len() < 2 {
        return vec![];
    }
    let n = held_by[cands[0]].2.held.len();
    // (frames held, -lines, the snug shares' sum) and the set
    let mut best: ((usize, i64, f64), Vec<usize>) = ((0, 0, 0.0), vec![]);
    fn dfs(
        i: usize,
        used: &mut Vec<bool>,
        chosen: &mut Vec<usize>,
        cands: &[usize],
        held_by: &[(&str, u8, Holds, Vec<i64>)],
        best: &mut ((usize, i64, f64), Vec<usize>),
    ) {
        if i == cands.len() {
            if chosen.len() >= 2 {
                let key = (
                    used.iter().filter(|&&u| u).count(),
                    -(chosen.len() as i64),
                    chosen.iter().map(|&j| held_by[cands[j]].2.snug).sum::<f64>(),
                );
                if key.0 > best.0.0
                    || (key.0 == best.0.0 && (key.1 > best.0.1 || (key.1 == best.0.1 && key.2 > best.0.2)))
                {
                    *best = (key, chosen.clone());
                }
            }
            return;
        }
        dfs(i + 1, used, chosen, cands, held_by, best);
        let h = &held_by[cands[i]];
        let free = h.2.held.iter().zip(used.iter()).all(|(&a, &b)| !(a && b));
        if free && chosen.iter().all(|&j| held_by[cands[j]].0 != h.0) {
            let before = used.clone();
            for (u, &x) in used.iter_mut().zip(&h.2.held) {
                *u |= x;
            }
            chosen.push(i);
            dfs(i + 1, used, chosen, cands, held_by, best);
            chosen.pop();
            *used = before;
        }
    }
    dfs(0, &mut vec![false; n], &mut vec![], &cands, held_by, &mut best);
    if (best.0.0 as f64) < ROLE_FRAMED * n as f64 {
        return vec![];
    }
    let share = best.0.0 as f64 / n as f64;
    let mut got: Vec<RoleView<'a>> = best
        .1
        .iter()
        .map(|&j| {
            let h = &held_by[cands[j]];
            (h.0, h.3.clone(), share * h.2.snug * h.2.kept, Some(h.1))
        })
        .collect();
    got.sort_by_key(|x| order.iter().position(|&o| o == x.0));
    got
}

/// A line as a reading takes it: in its role's view where `roles` found it, else as the reading's view has it.
fn role_line<'b>(
    lines: &[Channel<'b>],
    few: &[Channel<'b>],
    found: &'b [RoleView<'b>],
    name: &str,
) -> Option<Channel<'b>> {
    let line = lines.iter().chain(few).find(|l| l.name == name)?;
    Some(match found.iter().find(|x| x.0 == name) {
        Some((_, e, _, _)) => Channel::new(line.name, line.initial, e),
        None => *line,
    })
}

/// A reading's frames of whole words, of those the capture holds whole (its read fit; 1.0 where it tells none, None
/// where it holds no frame whole).
fn fit_of(ev: &Map<String, Value>) -> Option<f64> {
    let Some(f) = ev.get("frames_fit").and_then(|x| x.as_f64()) else {
        return Some(1.0);
    };
    let whole = ev
        .get("frames_whole")
        .or(ev.get("frames"))
        .and_then(|x| x.as_f64())
        .unwrap_or(0.0);
    (whole > 0.0).then(|| f / whole)
}

/// What a reading keeps beside it until it is kept: its frames and sampling edge, the data lines as it read them
/// (its bits and modes are read from them, `bits_of` and `modes`), the clock's idle level and the select's active
/// level.
struct Pending {
    /// the transfers' frames: [a, b) of the sampling edges
    frames: Vec<(usize, usize)>,
    /// bits of the first before its first whole word (`begun_before`)
    skip: usize,
    /// the transfers' windows (a select's, or a burst of the clock): a target's selections on a shared bus (`shared`)
    windows: Vec<(i64, i64)>,
    /// each window's sampling edges and whether the capture cuts it (its frame counts again where `shared` leaves
    /// some of its transfers to other targets)
    shape: Vec<(usize, bool)>,
    rise: bool,
    des: Vec<Rc<Vec<i64>>>,
    cpol: u8,
    active: Option<u8>,
    /// bits a word (8; the hints' `word_bits`)
    word: usize,
    /// what its quantity was counted of: the words, the data lines, and how much the select's framing counted
    counted: (usize, usize, f64),
}

/// How much was read, 0 to 1: `words` whole words on each of `lines` data lines, and as many more, `framed` of them, for
/// the select whose windows cut the clock into them.
fn quantity((words, lines, framed): (usize, usize, f64)) -> f64 {
    1.0 - (-(words as f64) * (lines as f64 + framed) / SCALE).exp()
}

/// The modes a receiver could read the lines in (Python's `timing.spi_modes` and `modes_ok`, its `modes` and
/// `modes_ok` layers): the two modes of the clock's idle level (the reading's), each readable where no data line
/// changes on its sampling edges inside the select's windows (setup and hold of a sample or more) and the bytes it
/// reads - each line just before each sampling edge, per window, its leftover bits dropped. JSON members.
fn modes(ck: &Clock, cs: &Channel, datas: &[&Channel], p: &Pending, n: i64) -> String {
    let act = p.active.unwrap_or(0);
    let cs_bounds: Vec<i64> = std::iter::once(0).chain(cs.edges.iter().copied()).chain([n]).collect();
    let win = |x: i64| cs_bounds.partition_point(|&b| b <= x);
    let mut rows = vec![];
    let mut ok_modes = vec![];
    for h in 0..2u8 {
        let mode = p.cpol * 2 + h;
        let edges = if p.cpol == h { &ck.rises } else { &ck.falls };
        let t: Vec<i64> = edges
            .iter()
            .copied()
            .filter(|&x| level_at(cs.edges, cs.initial, x) == act)
            .collect();
        // (a change at or after each edge: its hold, a sample at least; the one before, its setup, is by its place)
        let readable = p.des.iter().all(|de| {
            t.iter().all(|&x| {
                let j = de.partition_point(|&y| y < x);
                j >= de.len() || de[j] > x
            })
        });
        // (by the lines' names, as the transfers give them: a dict keyed by the lines is written in one order whatever
        // order a reading takes them in, the documents' key orders being learned by their keys)
        let mut bytes = Map::new();
        for (d, de) in datas.iter().zip(&p.des) {
            let mut out = String::new();
            let mut i = 0;
            while i < t.len() {
                let w = win(t[i]);
                let j = i + t[i..].partition_point(|&x| win(x) == w);
                let bits: Vec<u8> = t[i..j]
                    .iter()
                    .map(|&x| level_at(de, d.initial, (x - 1).max(0)))
                    .collect();
                for c in bits.as_chunks::<8>().0 {
                    out.push_str(&format!("{:02x}", c.iter().fold(0u8, |a, &b| (a << 1) | b)));
                }
                i = j;
            }
            bytes.insert(d.name.to_string(), json!(out));
        }
        rows.push(format!(
            "{{\"mode\":{mode},\"readable\":{readable},\"bytes\":{}}}",
            Value::Object(bytes)
        ));
        if readable {
            ok_modes.push(mode);
        }
    }
    format!("\"modes\":[{}],\"modes_ok\":{}", rows.join(","), json!(ok_modes))
}

/// The bits a reading sampled: every sampling edge of the clock as its view takes it, each data line there (as
/// the transfers read it), the transfers' frames over them.
fn bits_of(clk: &Channel, ck: &Clock, datas: &[&Channel], p: Pending, deglitch: i64) -> Sampled {
    let take = if p.rise { &ck.rises } else { &ck.falls };
    Sampled {
        clock: clk.name.to_string(),
        data: datas.iter().map(|d| d.name.to_string()).collect(),
        sample_edge: if p.rise { "rise" } else { "fall" },
        deglitch,
        t: take.clone(),
        values: datas
            .iter()
            .zip(&p.des)
            .map(|(d, de)| {
                let mut j = 0usize;
                take.iter()
                    .map(|&x| {
                        while j < de.len() && de[j] <= x {
                            j += 1;
                        }
                        d.initial ^ (j as u8 & 1)
                    })
                    .collect()
            })
            .collect(),
        frames: p.frames,
        skip: p.skip,
        conditions: vec![],
        word: p.word,
    }
}

/// What the hints give an SPI bus (by its clock): its sampling edge (rise: true; its mode), its select's active
/// level, the bits of its words.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Given {
    pub rise: Option<bool>,
    pub cs_active: Option<u8>,
    pub word_bits: Option<usize>,
    /// The views of the clock to read it in, a bit each (`view_named`), and no other line a clock: what a search of a
    /// stretch of the part found (`scout`). 0: every view, every clock.
    pub views: u8,
}

/// The view of a clock a reading's `clean` names, as `Given::views` has it (0: none of them).
pub(crate) fn view_named(clean: &str) -> u8 {
    CLEAN_NAMES.iter().position(|n| *n == clean).map_or(0, |i| 1 << i)
}

/// How many bits of the first transfer go before its first whole word, where the capture starts inside it and holds its
/// end: a transfer is whole words, and where its first bits went before the capture its end alone tells where they part.
/// 0: it is whole words as it is, or most of the transfers the capture holds whole are none (Python's
/// `typed.spi_frames`). w: the transfers' windows, with the sampling edges in each.
fn begun_before(w: &[((i64, i64), usize)], near: f64, n: i64, word: usize) -> usize {
    let ends = |b: i64| b as f64 >= n as f64 - near;
    let Some((&((a, b), first), rest)) = w.split_first() else {
        return 0;
    };
    if a as f64 > near || ends(b) || first <= word || first.is_multiple_of(word) {
        return 0;
    }
    let held = || rest.iter().filter(|x| !ends(x.0.1));
    let whole = held().filter(|x| x.1.is_multiple_of(word)).count();
    if 2 * whole < held().count() { 0 } else { first % word }
}

/// The SPI reading of (clk, cs, data lines), or None; under what the hints give the bus (`given`: on the sampling
/// edge of its mode, its select active at the level given, its words of the bits given), else as the lines say.
/// One reading: a clock as a view takes it, a select or none, its data lines. `paced` and `known`: what the readings
/// on this clock share, and on these settled lines (`Paced`, `Lines`).
#[allow(clippy::too_many_arguments)]
fn read(
    view: &View,
    clk: &Channel,
    ck: &Clock,
    cs: Option<&Channel>,
    datas: &[&Channel],
    given: Given,
    paced: &Paced,
    known: &Lines,
) -> Option<(Candidate, Pending)> {
    let n = view.n_samples;
    let word = given.word_bits.unwrap_or(8);
    let (w, active) = windows(ck, cs, n, given.cs_active)?;
    if w.is_empty() {
        return None;
    }
    let own: Vec<Rc<Line>> = datas.iter().map(|d| known.line(d, ck)).collect();
    let des: Vec<Rc<Vec<i64>>> = own.iter().map(|l| l.changes.clone()).collect();
    // the sampling edge: the one farther from where the data changes
    let dist = |rise: usize| -> f64 {
        let v: Vec<f64> = own.iter().filter_map(|l| l.from[rise]).collect();
        if v.is_empty() {
            f64::NAN
        } else {
            v.iter().sum::<f64>() / v.len() as f64
        }
    };
    let (dr, df) = (dist(1), dist(0));
    // (no change of the data to tell the edge by: read on the edge the hints give, else none)
    if dr.is_nan() && given.rise.is_none() {
        return None;
    }
    let rise = given.rise.unwrap_or(dr >= df);
    let take = if rise { &ck.rises } else { &ck.falls };
    // the clock's idle level: where it rests before most windows (a capture starting inside a transfer has the
    // clock anywhere before its first)
    let before: Vec<u8> = w
        .iter()
        .filter(|&&(a, _)| a > 0)
        .map(|&(a, _)| level_at(&ck.edges, ck.initial, a - 1))
        .collect();
    let highs = before.iter().filter(|&&l| l == 1).count();
    let cpol = if before.is_empty() || 2 * highs == before.len() {
        if w[0].0 > 0 {
            level_at(&ck.edges, ck.initial, w[0].0 - 1)
        } else {
            ck.initial
        }
    } else {
        (2 * highs > before.len()) as u8
    };
    let leading_rise = cpol == 0;
    let mode = cpol as i64 * 2 + if rise == leading_rise { 0 } else { 1 };
    // a select's windows as the clock is counted in them: half a clock period wider each side, where they hold a
    // transfer as they are (a bounced clock's last edge rings on a little after the select lets go; a select
    // toggling with the clock keeps its windows of a sampling edge as they are)
    let pad = if cs.is_some() { ck.half.round() as i64 } else { 0 };
    let ww: Vec<(i64, i64)> = w
        .iter()
        .map(|&(a, b)| {
            let t = &take[take.partition_point(|&x| x < a)..take.partition_point(|&x| x < b)];
            if t.len() >= SELECT_MIN_BITS {
                // (its own clock's, where that is a faster one: another bus on the same lines may be slower)
                let mut apart: Vec<i64> = t.windows(2).map(|x| x[1] - x[0]).collect();
                let k = apart.len() / 2;
                let own = *apart.select_nth_unstable(k).1 / 2;
                let pad = pad.min(own.max(1));
                (a - pad, b + pad)
            } else {
                (a, b)
            }
        })
        .collect();
    let mut transfers = vec![];
    let mut counts = vec![];
    let mut cut = vec![];
    let mut single = 0usize; // sampling edges in a select's windows of one
    let mut cut_windows = 0usize; // of those windows, the ones the capture starts or ends in
    let mut values = vec![];
    let mut frames = vec![];
    let mut spans = vec![];
    // (a transfer the capture cuts: a select's window from the capture's start or to its end, a burst of the clock
    // nearer either than its gaps)
    let edge = if cs.is_some() { 0.0 } else { 4.0 * ck.half };
    let held: Vec<((i64, i64), usize)> = w
        .iter()
        .zip(&ww)
        .map(|(&x, &(a, b))| (x, take.partition_point(|&x| x < b) - take.partition_point(|&x| x < a)))
        .filter(|x| x.1 >= if cs.is_some() { SELECT_MIN_BITS } else { 1 })
        .collect();
    let skip = begun_before(&held, edge, n, word);
    for (&(a, b), &(pa, pb)) in w.iter().zip(&ww) {
        let lo = take.partition_point(|&x| x < pa);
        let hi = take.partition_point(|&x| x < pb);
        // (a select's window around a single sampling edge is no transfer: a select toggling with the clock, as
        // lines float while a board powers down; Python's SELECT_MIN_BITS)
        if lo == hi {
            continue;
        }
        if cs.is_some() && hi - lo < SELECT_MIN_BITS {
            single += hi - lo;
            // (but a window the capture ends or starts in, its clock running on to that end - nearer it than the
            // clock's gaps between bursts - is a transfer the capture cut: one more selection, Python's
            // pair_relation cut, the burst in the window past the line's last change framed too)
            let (first, last) = (take[lo], take[hi - 1]);
            let near = 4.0 * ck.half;
            if (a <= 0 && first as f64 <= near) || (b >= n && (n - last) as f64 <= near) {
                cut_windows += 1;
            }
            continue;
        }
        let t = &take[lo..hi];
        frames.push((lo, hi));
        spans.push((a, b));
        counts.push(t.len());
        // (a window the capture starts or ends in: its transfer cut, its bits no count of a transfer's)
        cut.push(a as f64 <= edge || b as f64 >= n as f64 - edge);
        // (its words from its end where it began before the capture)
        let t = if transfers.is_empty() { &t[skip..] } else { t };
        // (its times its first and last sampling edge, as Python's: the window it was read in is the select's, or
        // the clock's burst, and wider)
        let mut tr = Map::new();
        tr.insert("s".into(), json!(t[0]));
        tr.insert("e".into(), json!(t[t.len() - 1]));
        for (d, de) in datas.iter().zip(&des) {
            let bits: Vec<u8> = t.iter().map(|&x| level_at(de, d.initial, x)).collect();
            let bytes: Vec<u8> = bits
                .as_chunks::<8>()
                .0
                .iter()
                .map(|c| c.iter().fold(0u8, |acc, &b| (acc << 1) | b))
                .collect();
            // (the words for their values' spread: bytes, or the words of the bits the hints give)
            if word == 8 {
                values.extend(bytes.iter().map(|&b| b as i64));
            } else {
                values.extend(
                    bits.chunks_exact(word)
                        .map(|c| c.iter().fold(0i64, |acc, &b| (acc << 1) | b as i64)),
                );
            }
            tr.insert(
                d.name.to_string(),
                json!(bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()),
            );
        }
        transfers.push(Value::Object(tr));
    }
    // (a select's single window is a target's one transfer: a member of a shared bus, its own reading weighed by
    // the select's framing; without a select, a lone burst is read too, weighed by SINGLE_BURST below - a bus read
    // by a test's named pins, a capture of one transfer)
    if counts.is_empty() {
        return None;
    }
    // (whole bytes counted in the windows the capture holds whole, where there are any)
    let kept: Vec<usize> = if cut.iter().all(|&c| c) {
        counts.clone()
    } else {
        counts.iter().zip(&cut).filter(|(_, c)| !**c).map(|(&k, _)| k).collect()
    };
    let whole = kept.iter().filter(|&&c| c.is_multiple_of(word)).count() as f64 / kept.len() as f64;
    // (an SD card is woken with 74 clocks or more before it is selected for the first time, the data at rest, high:
    // they are the bus's, though outside every window)
    let woken = (cs.is_some().then(|| ww[0].0))
        .map(|a| take.partition_point(|&x| x < a))
        .filter(|&k| {
            k >= WAKE_CLOCKS
                && des.iter().zip(datas).all(|(e, d)| {
                    level_at(e, d.initial, take[0]) == 1
                        && e.partition_point(|&x| x <= take[0]) == e.partition_point(|&x| x <= take[k - 1])
                })
        })
        .unwrap_or(0);
    let covered = counts.iter().sum::<usize>() as f64 / (take.len() - single - woken).max(1) as f64;
    // the data's changes inside the windows, and at most one a clock period there (none asked of the pauses between the
    // bytes: a controller puts its line back to rest there, two changes, an ST7735 filled with one colour)
    let unit = *paced.unit[rise as usize]
        .get_or_init(|| median(&take.windows(2).map(|w| (w[1] - w[0]) as f64).collect::<Vec<_>>()));
    let mut inside: Vec<(&str, f64)> = vec![];
    let mut once = vec![];
    for (de, d) in des.iter().zip(datas) {
        if de.len() < 2 {
            continue;
        }
        let mut k = 0usize;
        // (the changes come in time's order: those of a period one after the other)
        let (mut periods, mut of_one, mut last, mut run) = (0usize, 0usize, None, 0usize);
        for &x in de.iter() {
            let i = ww.partition_point(|&(a, _)| a <= x);
            if i > 0 && x < ww[i - 1].1 {
                k += 1;
                let p = take.partition_point(|&y| y <= x);
                if p > 0 && p < take.len() && (take[p] - take[p - 1]) as f64 > 2.0 * unit {
                    continue;
                }
                if last == Some(p) {
                    run += 1;
                } else {
                    periods += 1;
                    of_one += (run == 1) as usize;
                    (last, run) = (Some(p), 1);
                }
            }
        }
        of_one += (run == 1) as usize;
        inside.push((d.name, k as f64 / de.len() as f64));
        if periods > 0 {
            once.push(of_one as f64 / periods as f64);
        }
    }
    if inside.is_empty() && given.rise.is_none() {
        return None;
    }
    let mean = |v: &[(&str, f64)]| v.iter().map(|x| x.1).sum::<f64>() / v.len().max(1) as f64;
    let once = if once.is_empty() {
        1.0
    } else {
        once.iter().sum::<f64>() / once.len() as f64
    };
    let degenerate = {
        let most = |v: &[i64]| {
            let mut c = std::collections::HashMap::new();
            for &x in v {
                *c.entry(x).or_insert(0usize) += 1;
            }
            c.into_values().max().unwrap_or(0)
        };
        let varied = |v: &[i64]| {
            let top = most(v) as f64 / v.len().max(1) as f64;
            if v.len() < 4 || top <= 0.5 {
                1.0
            } else {
                (1.0 - (top - 0.5) / 0.5).max(0.05)
            }
        };
        // (0xFF is what a line says that has nothing to say - an SD card's bus, a flash's while it is asked: what is
        // said between counts, the more of it the more)
        let idle = values.iter().filter(|&&v| v == IDLE_WORD).count();
        let said: Vec<i64> = if 2 * idle > values.len() {
            values.iter().copied().filter(|&v| v != IDLE_WORD).collect()
        } else {
            vec![]
        };
        varied(&values).max(varied(&said) * (1.0 - (-(said.len() as f64) / SAID_SCALE).exp()))
    };
    // a data line whose runs are of one length for each level is the clock divided (a counter's bit, a pulse train
    // in step with the clock: 0x33 in every byte), no data: the reading as sure as its least data line
    // (kernels::divided, a bit the median between sampling edges; Python's declarative term `divided`, rust plan
    // notes §79)
    let divided = own
        .iter()
        .zip(datas)
        .map(|(l, d)| {
            *l.divided[rise as usize].get_or_init(|| crate::kernels::divided(&l.changes, unit, Some(d.edges)))
        })
        .fold(1.0, f64::min);
    // (a display's commands told apart by a line of their own say what the bus is, whatever goes with them: a screen
    // filled with one colour is one byte over and over, or two that make a clock divided; and that line moves between
    // the transfers as well as in them)
    let doubt = degenerate.min(divided).min(mean(&inside)) < 1.0;
    let commands = (cs.is_some() && datas.len() > 1 && doubt)
        .then(|| {
            let names: Vec<&str> = datas.iter().map(|d| d.name).collect();
            command_select(
                &transfers.iter().filter_map(|t| t.as_object()).collect::<Vec<_>>(),
                &names,
            )
        })
        .flatten();
    let (degenerate, divided) = commands.map_or((degenerate, divided), |_| (1.0, 1.0));
    inside.retain(|x| Some(x.0) != commands);
    let inside = mean(&inside);
    // a select frames every burst of the clock (one outside its windows is another target's, or it is no select),
    // its windows hold the clock (a window with none is another target's selection) snugly (the margins before and
    // after the clock's span no longer than the span)
    let (framed, used, snug) = if cs.is_some() {
        let bs = paced.bursts.get_or_init(|| transfers_of(&ck.edges));
        let first = if woken > 0 {
            bs.partition_point(|x| x.1 < ww[0].0)
        } else {
            0
        };
        let inside_w = bs
            .iter()
            .filter(|&&(a, b)| {
                // every edge of the burst inside a window (one, or several of a select toggling with it)
                let lo = ck.edges.partition_point(|&x| x < a);
                let hi = ck.edges.partition_point(|&x| x <= b);
                // (a window's half period of margin taken whole: a bounced clock's last edge rings on to it)
                ck.edges[lo..hi].iter().all(|&x| {
                    let i = ww.partition_point(|&(s, _)| s <= x);
                    i > 0 && x <= ww[i - 1].1
                })
            })
            .count();
        let (mut held, mut started, mut tight, mut leads) = (0usize, 0usize, 0.0f64, vec![]);
        for &(a, b) in &w {
            let lo = ck.edges.partition_point(|&x| x < a);
            let hi = ck.edges.partition_point(|&x| x < b);
            if hi > lo {
                held += 1;
                // (snug at its start: a select is made active just before its clock runs - its first transfer, the
                // margin a quarter of that at most, none past its length, however many follow; it may be held on
                // after the transfers a while - a session's - so its end is not asked; a window the capture starts
                // in has no start to tell, nor one whose first transfer it cuts - the clock running on to its end -
                // a length to tell the margin by)
                if a <= 0 {
                    continue;
                }
                let (f, l) = (ck.edges[lo], ck.edges[hi - 1]);
                let k = bs.partition_point(|&(_, e)| e < f);
                let l = bs.get(k).filter(|&&(s, _)| s <= f).map_or(l, |&(_, e)| e.min(l));
                if b >= n && (n - l) as f64 <= 4.0 * ck.half {
                    continue;
                }
                started += 1;
                leads.push(f - a);
                let r = (f - a) as f64 / ((l - f).max(1) as f64 + 4.0 * ck.half);
                tight += ((1.0 - r) / (1.0 - SNUG_FREE)).clamp(0.0, 1.0);
            }
        }
        (
            inside_w as f64 / (bs.len() - first).max(1) as f64,
            held as f64 / w.len().max(1) as f64,
            // (or each the same time before its clock, a program's from its select to its transfer: kernels::steady)
            if started == 0 || crate::kernels::steady(&leads) {
                1.0
            } else {
                tight / started as f64
            },
        )
    } else {
        (1.0, 1.0, 1.0)
    };
    // a select of one window alone tells little (any line changing once before the traffic and once after frames
    // it all): a target of a shared bus, where its window is one of the bus's (shared undoes it)
    // (unless it is snug round the clock at both its ends: a select made active just before its transfer and let go
    // just after - a lone transfer selected, as a capture holding one; a line changing by chance before and after the
    // traffic leaves margins of their own; an end the capture cuts tells nothing)
    // (a window the capture cut, holding a bit or so of its transfer, a selection of the select's as well: its
    // windows two, no lone window)
    // (nor do windows the capture cuts, every one: a line busy for a while in the middle of the capture and idle
    // before and after frames all the traffic in its two windows, one from the capture's start and one to its end,
    // with no selection of its own seen whole - another I2C's SCL, mixed-189 + xtalk:0.3:01, rust plan notes §77)
    let single = if cs.is_some() && (counts.len() + cut_windows < 2 || cut.iter().all(|&c| c)) {
        let held: Vec<&(i64, i64)> = w
            .iter()
            .filter(|&&(a, b)| ck.edges.partition_point(|&x| x < b) > ck.edges.partition_point(|&x| x < a))
            .collect();
        let both = match held.as_slice() {
            &[&(a, b)] if a > 0 && b < n => {
                let lo = ck.edges.partition_point(|&x| x < a);
                let hi = ck.edges.partition_point(|&x| x < b);
                let (f, l) = (ck.edges[lo], ck.edges[hi - 1]);
                let span = (l - f).max(1) as f64 + 4.0 * ck.half;
                let end = |m: i64| ((1.0 - m as f64 / span) / (1.0 - SNUG_FREE)).clamp(0.0, 1.0);
                end(f - a) * end(b - l)
            }
            _ => 0.0,
        };
        SINGLE_WINDOW + (1.0 - SINGLE_WINDOW) * both
    } else if cs.is_none() && counts.len() < 2 {
        SINGLE_BURST
    } else {
        1.0
    };
    let (unexplained, left_out) = unexplained(view, clk, ck, cs, datas, &ww, paced);
    // as many words as the windows of whole bytes hold, on each data line (Python's q(words, 5), its words counted per
    // data pin: two lines read together are twice the evidence), and once more for the select whose windows cut the
    // clock into them: a register read is two or three bytes, the select round them says as much as a line does. Less
    // so the more surely a line of the bus is left out, not at all from FRAMED_PART
    let words: usize = counts
        .iter()
        .filter(|&&c| c.is_multiple_of(word))
        .map(|&c| c / word)
        .sum();
    let framed_too = if cs.is_some() {
        (1.0 - unexplained / FRAMED_PART).max(0.0)
    } else {
        0.0
    };
    let counted = (words, datas.len(), framed_too);
    // (a transfer of whole words by chance 1 in a word's bits: under a select each is evidence of its own - one alone
    // is no proof -, Python's count_frames; a burst alone, without one, weighs SINGLE_BURST)
    let framing = if cs.is_some() {
        let fitting = kept.iter().filter(|&&c| c.is_multiple_of(word)).count();
        1.0 - (1.0 / word as f64).powi(fitting.min(64) as i32)
    } else {
        1.0
    };
    let score = whole
        * framing
        * (covered / 0.9).min(1.0)
        * framed
        * framed
        // (a select's windows: whole where half of them or more hold the clock, as Python's SELECT_USED: a
        // selection with no clock in it is a select's as well; snug round it at their start)
        * (used / SELECT_USED).min(1.0)
        * (0.5 + 0.5 * snug)
        * inside
        * (0.75 + 0.25 * once)
        * (0.5 + 0.5 * degenerate)
        * divided
        * quantity(counted)
        * single;
    let mut roles: std::collections::BTreeMap<String, String> = Default::default();
    roles.insert("clk".into(), clk.name.into());
    if let Some(cs) = cs {
        roles.insert("cs".into(), cs.name.into());
    }
    for (i, d) in datas.iter().enumerate() {
        roles.insert(format!("data{i}"), d.name.into());
    }
    let mut params = Map::new();
    params.insert("bit_order".into(), json!("msb"));
    params.insert("sample_edge".into(), json!(if rise { "rise" } else { "fall" }));
    if let Some(a) = active {
        params.insert("cs_active".into(), json!(a));
    }
    if let Some(w) = given.word_bits {
        params.insert("word_bits".into(), json!(w));
        if w == 9 && datas.len() == 1 {
            params.insert("dc".into(), json!("first_bit")); // (a display on three wires: claim::first_bit_dc)
        }
    }
    let mut evidence = Map::new();
    evidence.insert("mode".into(), json!(mode));
    for (k, x) in [
        ("whole_bytes", whole),
        ("covered", covered),
        ("inside", inside),
        ("data_once_a_bit", once),
        ("degenerate", degenerate),
        ("divided", divided),
        ("select_frames", framed),
        ("select_used", used),
        ("select_snug", snug),
        ("single_window", single),
    ] {
        evidence.insert(k.into(), json!(x));
    }
    if cs.is_none() && counts.len() < 2 {
        evidence.insert("reading_only".into(), json!(true));
    }
    evidence.insert("windows".into(), json!(counts.len()));
    // (its frames, those the capture holds whole and of them those of whole bytes: the reading's framing as
    // `wireskein_analysis::read_fit` tells it, Python's `frames`, `frames_whole` and `frames_fit` - a window the capture
    // cuts holds a part of its transfer, its length no sign of how it was read)
    let whole_n: Vec<usize> = counts.iter().zip(&cut).filter(|(_, c)| !**c).map(|(&k, _)| k).collect();
    evidence.insert("frames".into(), json!(counts.len()));
    evidence.insert("frames_whole".into(), json!(whole_n.len()));
    evidence.insert(
        "frames_fit".into(),
        json!(whole_n.iter().filter(|&&c| c.is_multiple_of(word)).count()),
    );
    evidence.insert("unexplained".into(), json!(unexplained));
    if let Some(l) = left_out {
        evidence.insert("unexplained_line".into(), json!(l));
    }
    let layers = crate::claim::raw(serde_json::to_string(&json!({ "transfers": transfers })).unwrap());
    // the bits sampled: every sampling edge of the clock as this view takes it, each data line there (as the
    // transfers read it), the transfers' frames over them
    Some((
        Candidate {
            protocol: "spi".into(),
            roles,
            score,
            alt: None,
            params,
            evidence,
            layers,
        },
        Pending {
            frames,
            skip,
            windows: spans,
            shape: counts.iter().copied().zip(cut.iter().copied()).collect(),
            rise,
            des,
            cpol,
            active,
            word,
            counted,
        },
    ))
}

const NINE_WINDOWS: usize = 3; // a select's windows of nines of clocks, this many at least

/// Whether a select's windows hold the clock in nines: a display on three wires, each byte after a bit that tells a
/// command from data (Python's `staged.nine_bits`).
fn nine_bits(ck: &Clock, cs: &Channel, n: i64, active: Option<u8>) -> bool {
    let Some((w, _)) = windows(ck, Some(cs), n, active) else {
        return false;
    };
    let at = |t: i64| ck.rises.partition_point(|&x| x < t);
    let whole = w.iter().filter(|x| x.0 > 0 && x.1 < n);
    let clocks: Vec<usize> = whole.map(|&(a, b)| at(b) - at(a)).filter(|&k| k > 0).collect();
    let nines = clocks.iter().filter(|k| k.is_multiple_of(9)).count();
    clocks.len() >= NINE_WINDOWS && nines * 10 >= clocks.len() * 9 && clocks.iter().any(|k| !k.is_multiple_of(8))
}

/// The SPI readings of a part: each clock with no select or each line changing far less, and the one or two lines
/// keeping to it best as data (each read alone and the two together), and all the lines keeping to it (QSPI).
pub fn candidates(view: &View) -> Vec<Candidate> {
    candidates_given(view, &Default::default())
}

/// As `candidates`, each clock in `given` read under what the hints give its bus (`Given`).
pub fn candidates_given(view: &View, given: &std::collections::BTreeMap<String, Given>) -> Vec<Candidate> {
    // (each reading kept with its bits and its modes' members, written as JSON for the readings kept only)
    // (and its transfers' windows, a target's selections where the bus is shared)
    type Kept = (Candidate, Sampled, String, Win);
    let mut best: std::collections::BTreeMap<Vec<(String, String)>, Kept> = Default::default();
    // (clock, line, none of its data): a reading's own data line its frames say is none, where selects share them
    // (`roles`' unfit)
    let mut unfit_on: Vec<(String, String, bool)> = vec![];
    // (each reading kept past a claim's cost: its sampling edges, its frames and the lines its frames found (`roles`))
    #[allow(clippy::type_complexity)]
    let mut role_frames: std::collections::BTreeMap<
        Vec<(String, String)>,
        (Vec<i64>, Vec<(usize, usize)>, Vec<String>),
    > = Default::default();
    let (act, mut clocks) = crate::clocked::active(view);
    let views = given.values().fold(0, |v, g| v | g.views);
    if views != 0 {
        clocks.retain(|c| given.get(c.name).is_some_and(|g| g.views != 0));
    }
    let once: Vec<Channel> = view
        .channels
        .iter()
        .filter(|c| (2..4).contains(&c.edges.len()))
        .copied()
        .collect();
    let debounce: Clean = crate::kernels::debounce;
    let cleans: [(Clean, usize); 7] = [
        (deglitch, 0),
        (debounce, 1),
        (shortest, 2),
        (debounce, 3),
        (debounce, 4),
        (deglitch, AS_IS),
        (debounce, GRIDDED),
    ];
    // every view of each clock: the clock as it takes it, and the other lines as they settle at the clock's pace (what
    // is counted, kept to and read); each line's keeping to the clock there
    struct Seen<'a> {
        how: usize,
        clk: &'a Channel<'a>,
        ck: Clock,
        settled: Vec<Vec<i64>>,
        keeps: Vec<f64>,
    }
    let mut seen: Vec<Seen> = vec![];
    for (clean, how) in cleans {
        for clk in &clocks {
            if views != 0 && given[clk.name].views & (1 << how) == 0 {
                continue;
            }
            if (how == 3 || how == 4 || how == GRIDDED) && !bounced(clk.edges) {
                continue; // the clock rebuilt from its period only where its short runs are a bounce's
            }
            let Some(ck) = clock_of(clk, clean, how) else {
                continue;
            };
            let k = width(how, ck.half);
            if how == 1 && k as f64 > 0.6 * ck.half {
                continue; // a clock too fast to merge its bounces without its own edges
            }
            let cc = Channel::new(clk.name, clk.initial, &ck.edges);
            let settled: Vec<Vec<i64>> = act.iter().map(|c| clean(c.edges, k)).collect();
            // (a view the same as one before - the clock and the lines alike, and its other settling as well - reads
            // the same: read once, as the first)
            if seen.iter().any(|s| {
                s.clk.name == clk.name && (s.how == 0) == (how == 0) && s.ck.edges == ck.edges && s.settled == settled
            }) {
                continue;
            }
            let keeps = act
                .iter()
                .zip(&settled)
                .map(|(c, e)| {
                    if c.name == clk.name {
                        return 0.0;
                    }
                    let k = keeping(e, &cc);
                    // (a clock resting between its bytes, the line set there for the next one - an SD card asked, 0xFF
                    // before and after: `keeping` counts the changes inside the clock's periods only)
                    let between = k > 0.0
                        && k < DATA_KEEPS
                        && e.len() >= BETWEEN_MIN
                        && crate::sync::pair_data(e, &cc) >= DATA_BETWEEN;
                    if between { DATA_KEEPS } else { k }
                })
                .collect();
            seen.push(Seen {
                how,
                clk,
                ck,
                settled,
                keeps,
            });
        }
    }
    // a line keeps to a clock line where it does in some view of it: a rebuilt clock's edges, placed by its period,
    // gather a fast bus's data changes less well than the clock as it is, though its reading is the right one
    let mut kmax: std::collections::BTreeMap<(&str, usize), f64> = Default::default();
    for s in &seen {
        for (i, &x) in s.keeps.iter().enumerate() {
            let e = kmax.entry((s.clk.name, i)).or_insert(0.0);
            *e = e.max(x);
        }
    }
    for s in &seen {
        let (how, clk, ck) = (s.how, s.clk, &s.ck);
        let g = given.get(clk.name).copied().unwrap_or_default();
        // the data lines as this view settles them, and with only their pulses of a tick out: a line beside the
        // clock takes crosstalk's pulses at the clock's very edges, which a wide merging of bounces (a rebuilt
        // clock's) takes out with the data's own changes near them; both read, the better reading kept
        let mut variants: Vec<Vec<Vec<i64>>> = vec![s.settled.clone()];
        if how != 0 {
            let alt: Vec<Vec<i64>> = act
                .iter()
                .zip(&s.settled)
                .map(|(c, own)| {
                    if c.name == clk.name {
                        own.clone()
                    } else {
                        deglitch(c.edges, 2)
                    }
                })
                .collect();
            if alt != s.settled {
                variants.push(alt);
            }
        }
        let cc = Channel::new(clk.name, clk.initial, &ck.edges);
        let paced = Paced::new(view);
        for (v, settled) in variants.iter().enumerate() {
            let known = Lines::default();
            let lines: Vec<Channel> = act
                .iter()
                .zip(settled)
                .map(|(c, e)| Channel::new(c.name, c.initial, e))
                .collect();
            // (a clock of a few whole bytes and nothing else is a bus's by that: its lines' few changes gather as well as
            // they can, a command of four bytes, 58 00 00 00. Only where no line keeps to it well: a bus's is found then,
            // and another's beside it would be a third)
            let well = (0..lines.len()).any(|i| lines[i].name != clk.name && kmax[&(clk.name, i)] >= DATA_KEEPS);
            let few = !well
                && windows(ck, None, view.n_samples, None).is_some_and(|(w, _)| {
                    (BYTES_APART..=FEW_BYTES).contains(&w.len())
                        && w.iter().all(|&(a, b)| {
                            let k = ck.edges.partition_point(|&x| x < b) - ck.edges.partition_point(|&x| x < a);
                            k > 0 && k.is_multiple_of(16)
                        })
                });
            let least = if few { DATA_KEEPS_FEW } else { DATA_KEEPS };
            // (in the order they keep to the clock in this view: the best two read)
            let mut keep: Vec<(f64, &Channel)> = lines
                .iter()
                .enumerate()
                .filter(|(i, d)| {
                    d.name != clk.name
                        && d.edges.len() as f64 <= 1.5 * ck.edges.len() as f64
                        && kmax[&(clk.name, *i)] >= least
                })
                .map(|(i, d)| (if v == 0 { s.keeps[i] } else { keeping(d.edges, &cc) }, d))
                .collect();
            let none = keep.is_empty();
            keep.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap());
            let selects: Vec<Option<&Channel>> = std::iter::once(None)
                .chain(
                    lines
                        .iter()
                        .filter(|c| {
                            c.name != clk.name && c.edges.len() >= 2 && c.edges.len() * CS_FEWER <= ck.edges.len()
                        })
                        .map(Some),
                )
                // (and a select of a single window: a target selected once, its two changes)
                .chain(once.iter().filter(|c| c.name != clk.name).map(Some))
                .collect();
            for cs in selects {
                // (the select's active level the hints give it, or its bus)
                let mut g = Given {
                    cs_active: cs
                        .and_then(|c| given.get(c.name).and_then(|x| x.cs_active))
                        .or(g.cs_active),
                    ..g
                };
                if g.word_bits.is_none() && cs.is_some_and(|c| nine_bits(ck, c, view.n_samples, g.cs_active)) {
                    g.word_bits = Some(9);
                }
                // (and, under a select, the lines changing inside its windows only, where the clock is a few samples a
                // period: its data's changes gather at no phase a bounce does not blur, but its select holds them)
                let mut keep = keep.clone();
                // (where no line keeps to it - its data mostly set between its bytes, the pixels of one colour -, only one
                // whose changes would all fall in the windows by chance less than once in a thousand)
                if let Some(c) = cs
                    && ck.half <= SELECTED_FAST
                    && let Some((w, _)) = windows(ck, Some(c), view.n_samples, g.cs_active)
                {
                    // (the time the windows leave: a line of its own pace changes outside them as often as that,
                    // a select low nearly throughout holding any line's changes - a slow PWM's beside an SD card's
                    // bus at 5 samples a period, read as a third data line, rust plan notes §70)
                    let left = 1.0 - w.iter().map(|&(a, b)| (b - a) as f64).sum::<f64>() / view.n_samples.max(1) as f64;
                    for (i, d) in lines.iter().enumerate() {
                        let chance = (1.0 - left).powi(d.edges.len().min(100_000) as i32);
                        if none && chance > 1e-3
                            || d.name == clk.name
                            || d.name == c.name
                            || d.edges.len() < SELECTED_MIN
                            || d.edges.len() as f64 > 1.5 * ck.edges.len() as f64
                            || keep.iter().any(|(_, k)| k.name == d.name)
                        {
                            continue;
                        }
                        let inside = d
                            .edges
                            .iter()
                            .filter(|&&x| {
                                let j = w.partition_point(|&(a, _)| a <= x);
                                j > 0 && x < w[j - 1].1
                            })
                            .count();
                        let outside = (d.edges.len() - inside) as f64;
                        if outside <= (1.0 - SELECTED) * left * d.edges.len() as f64 {
                            let k = if v == 0 { s.keeps[i] } else { keeping(d.edges, &cc) };
                            keep.push((k, d));
                        }
                    }
                    keep.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap());
                }
                // (and where none keeps to the clock for want of changes - a transfer or two of a byte or two - the
                // lines the select's windows say are its data's, by the place of their few changes: `roles`)
                if let Some(c) = cs
                    && keep.iter().all(|(_, d)| d.name == c.name)
                    && let Some((w, _)) = windows(ck, Some(c), view.n_samples, g.cs_active)
                {
                    let mut on = [false; 2];
                    for (i, take) in [&ck.falls, &ck.rises].into_iter().enumerate() {
                        let frames: Vec<(usize, usize)> = w
                            .iter()
                            .map(|&(a, b)| (take.partition_point(|&x| x < a), take.partition_point(|&x| x < b)))
                            .filter(|&(a, b)| b >= a + SELECT_MIN_BITS)
                            .collect();
                        for (name, ..) in roles(view, take, &frames, &[clk.name, c.name], true, &[]).0 {
                            if let Some(d) = lines.iter().chain(&once).find(|l| l.name == name) {
                                on[i] = true;
                                if !keep.iter().any(|(_, k)| k.name == name) {
                                    keep.push((keeping(d.edges, &cc), d));
                                }
                            }
                        }
                    }
                    // (found by their place against one edge of the clock: sampled on that one - at a few samples a
                    // period under crosstalk the changes' middle distances tell the other, spivar-265 + xtalk:0.3)
                    if on[0] != on[1] {
                        g.rise = g.rise.or(Some(on[1]));
                    }
                    keep.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap());
                }
                let all: Vec<&Channel> = keep
                    .iter()
                    .map(|&(_, d)| d)
                    .filter(|d| cs.is_none_or(|c| c.name != d.name))
                    .take(DATA_MAX)
                    .collect();
                let ds = &all[..all.len().min(2)];
                let mut sets: Vec<Vec<&Channel>> = ds.iter().map(|d| vec![*d]).collect();
                if ds.len() == 2 {
                    sets.push(ds.to_vec());
                }
                // (and every line keeping to it together: a bus of more data lines, QSPI's four - Python's group of
                // all the clock's data partners)
                // (its roles in the lines' names' order, as Python's sorted group: QSPI's IO0..IO3 as data0..data3)
                if all.len() > 2 {
                    let mut set = all.clone();
                    set.sort_by_key(|d| d.name);
                    sets.push(set);
                }
                for set in sets {
                    if let Some((mut c, mut p)) = read(view, clk, ck, cs, &set, g, &paced, &known) {
                        // (no reading with a data line its frames read as none: `flat_data`)
                        let raw: Vec<&Channel> = set
                            .iter()
                            .filter_map(|d| act.iter().find(|a| a.name == d.name).copied())
                            .collect();
                        if flat_data(if p.rise { &ck.rises } else { &ck.falls }, &p.frames, &raw) {
                            continue;
                        }
                        c.params.insert("clean".into(), json!(CLEAN_NAMES[how]));
                        // each data line as the view settled it against the line as captured: settling at the
                        // clock's pace takes out what is noise to it, pulses of little time; a line made of runs that
                        // short (another clock, faster than this one's half) is no line cleaned but one rubbed out,
                        // a flat line the clock's crosstalk leaves a few changes on, read as data (rust plan notes
                        // §64, §68). The reading is as sure as its least kept line: the share of the time it is
                        // the line as captured
                        let kept = set
                            .iter()
                            .filter_map(|d| {
                                act.iter()
                                    .find(|a| a.name == d.name)
                                    .map(|a| same_time(a, d, view.n_samples))
                            })
                            .fold(1.0f64, f64::min);
                        if kept < 1.0 {
                            c.score *= kept;
                            c.evidence.insert("data_kept".into(), json!(kept));
                        }
                        // and its select the same: a free clock rubbed out at the clock's pace holds every transfer
                        // in one window as a select of a session does (spixtalk/multi-277: a 2 MHz clock's burst
                        // over most of the capture beside a bus at 100 kHz)
                        if let Some(s) = cs
                            && let Some(a) = act.iter().find(|a| a.name == s.name)
                        {
                            let k = same_time(a, s, view.n_samples);
                            if k < 1.0 {
                                c.score *= k;
                                c.evidence.insert("select_kept".into(), json!(k));
                            }
                        }
                        // the lines its frames say are its bus's, read in their roles' views (`roles`): as sure as
                        // this reading, times the share of the time each data line added is as captured and the
                        // frames' fit against this reading's (Python's staged._spi_role_groups / _spi_role_scores)
                        // (its select's framing counted whole: what holds it back may be the line looked for)
                        let as_whole = |framed: f64| {
                            let (words, lines, own) = p.counted;
                            if cs.is_none() || words == 0 || framed <= own {
                                return c.score;
                            }
                            c.score * quantity((words, lines, framed)) / quantity(p.counted)
                        };
                        if as_whole(1.0) > crate::CLAIM_COST {
                            let take = if p.rise { &ck.rises } else { &ck.falls };
                            let taken: Vec<&str> = std::iter::once(clk.name)
                                .chain(cs.map(|c| c.name))
                                .chain(set.iter().map(|d| d.name))
                                .collect();
                            let mut base: Vec<&str> = set.iter().map(|d| d.name).collect();
                            base.sort();
                            let (rd, rs, unfit) = roles(view, take, &p.frames, &taken, cs.is_some(), &base);
                            // (the reading's data lines, those no data in their role's view out: read with what
                            // was found, they would be the bus's too)
                            let own: Vec<&str> = base
                                .iter()
                                .copied()
                                .filter(|d| !unfit.iter().any(|u| u.0 == *d))
                                .collect();
                            // (each line of a reading where selects share its frames: flat in its data view there or
                            // not - none of the bus's data where every such reading of the clock says so; a real data
                            // line under crosstalk at a few samples a period is unfit in some, never flat)
                            if cs.is_none() && !rs.is_empty() {
                                for &d in &base {
                                    let i = unfit_on.iter().position(|x| x.0 == clk.name && x.1 == d);
                                    let i = i.unwrap_or_else(|| {
                                        unfit_on.push((clk.name.to_string(), d.to_string(), true));
                                        unfit_on.len() - 1
                                    });
                                    unfit_on[i].2 &= unfit.iter().any(|u| u.0 == d && u.1);
                                }
                            }
                            let all: Vec<&str> = {
                                let mut a: Vec<&str> = own.iter().copied().chain(rd.iter().map(|x| x.0)).collect();
                                a.sort();
                                a
                            };
                            let mut props: Vec<(Vec<&str>, Option<&str>)> = std::iter::once(cs.map(|c| c.name))
                                .chain(rs.iter().map(|x| Some(x.0)))
                                .map(|s| (all.clone(), s))
                                .collect();
                            if rd.len() > 1 {
                                for x in &rd {
                                    let mut d = own.clone();
                                    d.push(x.0);
                                    d.sort();
                                    props.push((d, cs.map(|c| c.name)));
                                }
                            }
                            if !rd.is_empty() {
                                props.extend(rs.iter().map(|x| (own.clone(), Some(x.0))));
                            }
                            if rd.is_empty() && rs.is_empty() {
                                props.clear();
                            }
                            let mut done: Vec<(Vec<&str>, Option<&str>)> = vec![];
                            // (the lines found are in their role's view, not as they settled)
                            let in_role = Lines::default();
                            for (dn, sn) in props {
                                if dn.is_empty()
                                    || (dn == base && sn == cs.map(|c| c.name))
                                    || done.contains(&(dn.clone(), sn))
                                {
                                    continue;
                                }
                                done.push((dn.clone(), sn));
                                let dchs: Vec<Channel> =
                                    dn.iter().filter_map(|&d| role_line(&lines, &once, &rd, d)).collect();
                                let sch: Option<Channel> = sn.and_then(|s| role_line(&lines, &once, &rs, s));
                                if dchs.len() != dn.len() || sch.is_none() != sn.is_none() {
                                    continue;
                                }
                                let refs: Vec<&Channel> = dchs.iter().collect();
                                // (a select found read at the level of its windows holding the frames, Python's
                                // role_cs_active: spixtalk/multi-280 in Python, rust plan notes §78)
                                let g2 = Given {
                                    cs_active: g.cs_active.or_else(|| {
                                        sn.filter(|&s| cs.is_none_or(|c| c.name != s))
                                            .and_then(|s| rs.iter().find(|x| x.0 == s))
                                            .and_then(|x| x.3)
                                    }),
                                    ..g
                                };
                                let Some((mut c2, mut p2)) =
                                    read(view, clk, ck, sch.as_ref(), &refs, g2, &paced, &in_role)
                                else {
                                    continue;
                                };
                                let added: Vec<&str> = dn.iter().copied().filter(|d| !base.contains(d)).collect();
                                let kept2 = refs
                                    .iter()
                                    .filter(|d| added.contains(&d.name))
                                    .filter_map(|d| {
                                        view.channels
                                            .iter()
                                            .find(|a| a.name == d.name)
                                            .map(|a| same_time(a, d, view.n_samples))
                                    })
                                    .fold(1.0f64, f64::min);
                                let fit = match (fit_of(&c2.evidence), fit_of(&c.evidence)) {
                                    (None, _) => 0.0,
                                    (Some(o), Some(b)) if b > 0.0 => (o / b).min(1.0),
                                    (Some(o), _) => o,
                                };
                                let sure = sn.and_then(|s| rs.iter().find(|x| x.0 == s)).map_or(1.0, |x| x.2);
                                // (the framing as this reading counts it, the lines found no longer left out)
                                let base_score = if sn == cs.map(|c| c.name) {
                                    as_whole(p2.counted.2)
                                } else {
                                    c.score
                                };
                                c2.score = base_score * sure * kept2 * fit;
                                c2.params.insert("clean".into(), json!(CLEAN_NAMES[how]));
                                c2.evidence.insert("data_kept".into(), json!(kept2));
                                let mut found: Vec<&str> = added.clone();
                                if sn != cs.map(|c| c.name)
                                    && let Some(s) = sn
                                {
                                    found.push(s);
                                }
                                found.sort();
                                c2.evidence.insert("roles_found".into(), json!(found));
                                let key2: Vec<(String, String)> = c2.roles.clone().into_iter().collect();
                                if best.get(&key2).is_none_or(|b| c2.score > b.0.score + ROLE_EVEN) {
                                    let t2 = if p2.rise { &ck.rises } else { &ck.falls };
                                    role_frames.insert(
                                        key2.clone(),
                                        (
                                            t2.to_vec(),
                                            p2.frames.clone(),
                                            added.iter().map(|d| d.to_string()).collect(),
                                        ),
                                    );
                                    let m = sch
                                        .as_ref()
                                        .map(|s| modes(ck, s, &refs, &p2, view.n_samples))
                                        .unwrap_or_default();
                                    let ws = (std::mem::take(&mut p2.windows), std::mem::take(&mut p2.shape));
                                    let bits = bits_of(clk, ck, &refs, p2, width(how, ck.half));
                                    best.insert(key2, (c2, bits, m, ws));
                                }
                            }
                        }
                        let key: Vec<(String, String)> = c.roles.clone().into_iter().collect();
                        // (as sure as a reading that found some of the lines: this one, which read them all)
                        let even = |b: &Candidate| b.evidence.contains_key("roles_found") as u8 as f64 * ROLE_EVEN;
                        if best.get(&key).is_none_or(|b| c.score > b.0.score - even(&b.0)) {
                            if c.score > crate::CLAIM_COST {
                                let t = if p.rise { &ck.rises } else { &ck.falls };
                                role_frames.insert(key.clone(), (t.to_vec(), p.frames.clone(), vec![]));
                            } else {
                                role_frames.remove(&key);
                            }
                            // (the modes where a select frames the transfers, as Python's)
                            let m = cs.map(|cs| modes(ck, cs, &set, &p, view.n_samples)).unwrap_or_default();
                            let ws = (std::mem::take(&mut p.windows), std::mem::take(&mut p.shape));
                            let bits = bits_of(clk, ck, &set, p, width(how, ck.half));
                            best.insert(key, (c, bits, m, ws));
                        }
                    }
                }
            }
        }
    }
    // (no reading past a claim's cost with a data line its frames found that another clock's reading past a claim's
    // cost has as its data, is data of by the same test (`roles`) and keeps to its frames further past chance
    // (`role_past`, the line's changes in the view the role step read it in, for both): two buses at one pace whose
    // transfers overlap in part, the role step found each one's data lines changing between the other's sampling
    // edges, as data changes, and read them as its too, mixed-baudhop-10; a line under a fast free clock's crosstalk
    // is that clock's "data" in one frame over most of the capture, spimulti-132 + xtalk:0.3:01; rust plan notes
    // §76; Python's staged._role_owned)
    let data_of = |c: &Candidate| -> Vec<String> {
        c.roles
            .iter()
            .filter(|(k, _)| is_data_role(k))
            .map(|(_, v)| v.clone())
            .collect()
    };
    // (the readings past a claim's cost: clock, data lines, sampling edges, frames)
    #[allow(clippy::type_complexity)]
    let spi: Vec<(&str, Vec<String>, &[i64], &[(usize, usize)])> = best
        .iter()
        .filter(|(_, b)| b.0.score > crate::CLAIM_COST)
        .filter_map(|(k, b)| {
            role_frames.get(k).map(|l| {
                (
                    b.0.roles.get("clk").map_or("", String::as_str),
                    data_of(&b.0),
                    &l.0[..],
                    &l.1[..],
                )
            })
        })
        .collect();
    let mut memo: std::collections::BTreeMap<(usize, String), bool> = Default::default();
    let mut lost: Vec<Vec<(String, String)>> = vec![];
    for (k, b) in &best {
        let clk = b.0.roles.get("clk").map_or("", String::as_str);
        let Some((t, frames, added)) = role_frames.get(k) else {
            continue;
        };
        if b.0.score <= crate::CLAIM_COST || added.is_empty() {
            continue;
        }
        let mut gone = false;
        'lines: for d in added {
            let Some(a) = view.channels.iter().find(|a| a.name == d.as_str()) else {
                continue;
            };
            let e = role_view(t, frames, a.edges);
            let mine = role_past(view.n_samples, t, frames, &e);
            for (i, (q, dq, tq, fq)) in spi.iter().enumerate() {
                if *q == clk || !dq.contains(d) || role_past(view.n_samples, tq, fq, &e) <= mine {
                    continue;
                }
                let is_data = *memo.entry((i, d.clone())).or_insert_with(|| {
                    let rest: Vec<&str> = view
                        .channels
                        .iter()
                        .map(|c| c.name)
                        .filter(|n| *n != d.as_str())
                        .collect();
                    roles(view, tq, fq, &rest, true, &[])
                        .0
                        .iter()
                        .any(|x| x.0 == d.as_str())
                });
                if is_data {
                    gone = true;
                    break 'lines;
                }
            }
        }
        if gone {
            lost.push(k.clone());
        }
    }
    for k in lost {
        best.remove(&k);
    }
    let (out, windows): (Vec<Candidate>, Vec<Win>) = best
        .into_values()
        // (no reading of a clock with a line its frames said is none of its data, where selects share them: read
        // with each select it frames that select's transfers too, as every target's line - a free clock's burst away
        // from the frames, flat in them - and those targets tied the ones without it, spimulti-1053 + xtalk:0.3:01,
        // rust plan notes §73)
        .filter(|(c, ..)| {
            let clk = c.roles.get("clk").map(String::as_str);
            !c.roles.iter().any(|(k, v)| {
                k.starts_with("data")
                    && unfit_on
                        .iter()
                        .any(|(ck, u, no)| *no && u == v && clk == Some(ck.as_str()))
            })
        })
        .map(|(mut c, bits, m, ws)| {
            c.layers = crate::sampled::joined(&c.layers, &bits.members(), &m);
            if c.params.contains_key("dc") {
                c.layers = crate::claim::first_bit_dc(&c.layers);
            }
            (c, ws)
        })
        .unzip();
    let (mut out, windows) = whole_readings(out, windows);
    crate::latch::lift(view, &mut out);
    out.extend(shared(view, &out, &windows));
    // (a display's command line with its bus: as sure as the reading without it, or as the reading with it is itself
    // where that is surer - one colour all over a screen, `read`)
    let told: Vec<Candidate> = out
        .iter()
        .filter_map(|c| {
            // (no line another clock's bus is read with: its select moves between the transfers here as well)
            let clk = c.roles.get("clk");
            let others = |l: &str| {
                out.iter()
                    .filter(|o| o.roles.get("clk") != clk && o.score >= crate::SPECIFIC)
                    .any(|o| o.roles.values().any(|v| v == l))
            };
            let mut t = with_command_line(view, &c.roles, &c.params, &c.layers, |l| !others(l))?;
            t.score = t.score.max(c.score);
            Some(t)
        })
        .collect();
    out.retain(|c| {
        // (a reading with that line in the place of the one without it)
        let part = |t: &Candidate| {
            c.roles
                .iter()
                .all(|(r, l)| r.starts_with("data") || t.roles.get(r) == Some(l))
        };
        !told
            .iter()
            .any(|t| t.roles.len() == c.roles.len() + 1 && part(t) && data_of(c).iter().all(|d| data_of(t).contains(d)))
    });
    out.extend(told);
    // (a bus read as a serial flash's, its commands over two and four lines: told surely, no plain reading of its clock
    // beside it - each line's bits by themselves, or some of its lines: its select holds all the clock does)
    let flash = crate::flash::candidates(view, given);
    out.retain(|c| {
        !flash
            .iter()
            .any(|f| crate::flash::read_so(f) && c.roles.get("clk") == f.roles.get("clk"))
    });
    out.extend(flash);
    out
}

/// The readings without those that are another reading with a line less: a reading whose windows gather a line it
/// does not read past chance, keeping to its clock (`unexplained`, past a claim's cost as its rival `partial` asks),
/// where a reading of the same clock and select reads that line too, as surely, is that reading of a part of the bus.
/// Left in, it frees the line for a protocol on another clock that finds its frames there by chance - a free clock's
/// line as SWCLK, a PWM's as MDC - and the pair of them tied the whole bus (rust plan notes §89: spimulti-506,
/// spixtalk/multi-255; Python's `staged._whole_readings`). Where no reading reads the line (crosstalk breaks it), the
/// reading of a part stays, its rival of unknown framing beside it.
fn whole_readings(out: Vec<Candidate>, windows: Vec<Win>) -> (Vec<Candidate>, Vec<Win>) {
    let data = |c: &Candidate| -> Vec<String> {
        c.roles
            .iter()
            .filter(|(k, _)| k.starts_with("data"))
            .map(|(_, v)| v.clone())
            .collect()
    };
    let part = |s: &Candidate| -> bool {
        let (Some(u), Some(line)) = (
            s.evidence.get("unexplained").and_then(|x| x.as_f64()),
            s.evidence.get("unexplained_line").and_then(|x| x.as_str()),
        ) else {
            return false;
        };
        if s.score * u <= crate::CLAIM_COST {
            return false;
        }
        let mut need = data(s);
        need.push(line.to_string());
        out.iter().any(|t| {
            t.roles.get("clk") == s.roles.get("clk")
                && t.roles.get("cs") == s.roles.get("cs")
                && t.score >= s.score
                && {
                    let have = data(t);
                    need.iter().all(|d| have.contains(d))
                }
        })
    };
    let gone: Vec<bool> = out.iter().map(part).collect();
    out.into_iter()
        .zip(windows)
        .zip(gone)
        .filter(|(_, g)| !g)
        .map(|(x, _)| x)
        .unzip()
}

/// An SPI bus read on exactly the lines the hints name (its clock, a select, its data lines) on the edge they give it
/// (its mode; none given: the one farther from where the data changes, the rising one where it does not): its words
/// however few, where the lines' own evidence is too little for a reading of them - a lone word, the first of a
/// stream, a data line that does not change - as a decode with the user's settings, or a trigger on a decoded value,
/// reads them. No claim (`reading_only`): what the hints say is no evidence that it is SPI.
pub fn fixed(view: &View, clk: &str, cs: Option<&str>, data: &[&str], given: Given) -> Option<Candidate> {
    let clk = view.channel(clk)?;
    let cs = match cs {
        Some(c) => Some(view.channel(c)?),
        None => None,
    };
    let datas: Vec<&Channel> = data.iter().map(|d| view.channel(d)).collect::<Option<_>>()?;
    if datas.is_empty() {
        return None;
    }
    let ck = clock_of(clk, deglitch, AS_IS)?;
    let as_told = |given| read(view, clk, &ck, cs, &datas, given, &Paced::new(view), &Lines::default());
    let rising = Given {
        rise: Some(true),
        ..given
    };
    let (mut c, mut p) = as_told(given).or_else(|| as_told(rising).filter(|_| given.rise.is_none()))?;
    c.params.insert("clean".into(), json!(CLEAN_NAMES[AS_IS]));
    c.evidence.insert("reading_only".into(), json!(true));
    let m = cs
        .map(|cs| modes(&ck, cs, &datas, &p, view.n_samples))
        .unwrap_or_default();
    p.windows.clear();
    let bits = bits_of(clk, &ck, &datas, p, width(AS_IS, ck.half));
    c.layers = crate::sampled::joined(&c.layers, &bits.members(), &m);
    Some(c)
}

/// The share of the capture's time in which line `b` (a view of `a`) is at the level `a` is: the level differs
/// between every other change of the two lines' changes not both have.
fn same_time(a: &Channel, b: &Channel, n: i64) -> f64 {
    if n <= 0 {
        return 1.0;
    }
    let (mut i, mut j) = (0usize, 0usize);
    let mut sym: Vec<i64> = vec![];
    while i < a.edges.len() || j < b.edges.len() {
        match (a.edges.get(i), b.edges.get(j)) {
            (Some(&x), Some(&y)) if x == y => {
                i += 1;
                j += 1;
            }
            (Some(&x), Some(&y)) if x < y => {
                sym.push(x);
                i += 1;
            }
            (Some(&x), None) => {
                sym.push(x);
                i += 1;
            }
            (_, Some(&y)) => {
                sym.push(y);
                j += 1;
            }
            (None, None) => break,
        }
    }
    let points: Vec<i64> = std::iter::once(0).chain(sym).chain(std::iter::once(n)).collect();
    let first = usize::from(a.initial != b.initial);
    let differ: i64 = points
        .windows(2)
        .enumerate()
        .filter(|(k, _)| (k + first) % 2 == 1)
        .map(|(_, w)| (w[1].min(n) - w[0].max(0)).max(0))
        .sum();
    1.0 - differ as f64 / n as f64
}

/// The rival of an SPI reading that explains a part of its bus only (`unexplained`): a clocked bus of unknown framing
/// on the reading's lines and the line it leaves out, as sure as the reading times how surely that line is the bus's.
/// Where it is the better explanation of the lines, the clock's bus is told as unknown rather than as an SPI of a part
/// of it; where the line gathers in the windows only a little, it is no rival (under the claim's cost).
/// The bits of a reading's rival of unknown framing (`partial`): the SPI reading's sampling edges and frames, its
/// lines' bits there, and the line it leaves out sampled at them as it is (JSON members).
fn partial_bits(view: &View, c: &Candidate, line: &str) -> String {
    let lay: Value = serde_json::from_str(c.layers.get()).unwrap_or(Value::Null);
    let b = &lay["bits"];
    let Some(t) = b["t"].as_array() else {
        return String::new();
    };
    let t: Vec<i64> = t.iter().filter_map(|x| x.as_i64()).collect();
    let mut data: Vec<String> = b["data"]
        .as_array()
        .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
        .unwrap_or_default();
    let mut values: Vec<Vec<u8>> = b["values"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|r| {
                    r.as_array()
                        .map(|r| r.iter().map(|x| x.as_u64().unwrap_or(0) as u8).collect())
                        .unwrap_or_default()
                })
                .collect()
        })
        .unwrap_or_default();
    if let Some(ch) = view.channel(line) {
        data.push(line.to_string());
        values.push(t.iter().map(|&x| ch.level_at(x)).collect());
    }
    let frames = lay["frames"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|f| {
                    let s0 = f["s"].as_i64()?;
                    let k = t.partition_point(|&x| x < s0);
                    Some((k, k + f["bits"].as_u64()? as usize))
                })
                .collect()
        })
        .unwrap_or_default();
    Sampled {
        clock: b["clock"].as_str().unwrap_or_default().to_string(),
        data,
        sample_edge: if b["sample_edge"] == "fall" { "fall" } else { "rise" },
        deglitch: b["deglitch"].as_i64().unwrap_or(0),
        t,
        values,
        frames,
        skip: 0,
        conditions: vec![],
        word: 0,
    }
    .members()
}

pub fn partial(view: &View, cands: &[Candidate]) -> Vec<Candidate> {
    let mut out: Vec<Candidate> = vec![];
    for c in cands {
        // (a reading only has no rival: it is never claimed)
        if c.protocol != "spi" || c.params.contains_key("targets") || c.evidence.contains_key("reading_only") {
            continue;
        }
        let (Some(u), Some(line)) = (
            c.evidence.get("unexplained").and_then(|x| x.as_f64()),
            c.evidence.get("unexplained_line").and_then(|x| x.as_str()),
        ) else {
            continue;
        };
        let score = c.score * u;
        if score <= crate::CLAIM_COST {
            continue;
        }
        let mut roles = c.roles.clone();
        let k = roles.keys().filter(|r| r.starts_with("data")).count();
        roles.insert(format!("data{k}"), line.to_string());
        // (none where an SPI reading reads the line too: that reading explains the bus, this one a part of it - a
        // reading that can be claimed, over the claim's cost and no reading only: one of many lines on another clock,
        // scoring next to nothing, explains none of them)
        let ls: std::collections::BTreeSet<&String> = roles.values().collect();
        if cands.iter().any(|o| {
            o.protocol == "spi"
                && o.score > crate::CLAIM_COST
                && !o.evidence.contains_key("reading_only")
                && ls.iter().all(|l| o.roles.values().any(|v| v == *l))
        }) {
            continue;
        }
        let mut params = Map::new();
        params.insert("sample_edge".into(), c.params["sample_edge"].clone());
        params.insert(
            "delimiter".into(),
            json!(if c.roles.contains_key("cs") { "select" } else { "gap" }),
        );
        let mut evidence = Map::new();
        evidence.insert("part_read_as".into(), json!("spi"));
        evidence.insert("part_score".into(), json!(c.score));
        evidence.insert("unexplained".into(), json!(u));
        evidence.insert("unexplained_line".into(), json!(line));
        let r = Candidate {
            protocol: "sync_unknown".into(),
            roles,
            score,
            alt: None,
            params,
            evidence,
            layers: crate::claim::raw(r#"{"summary": {"part_read_as": "spi"}}"#.to_string()),
        };
        let with_bits = |mut r: Candidate| {
            r.layers = crate::sampled::joined(&r.layers, &partial_bits(view, c, line), "");
            r
        };
        // (each set of lines once, its best)
        match out.iter_mut().find(|o| o.roles == r.roles) {
            Some(o) if o.score >= r.score => {}
            // (its bits written for the one kept only)
            Some(o) => *o = with_bits(r),
            None => out.push(with_bits(r)),
        }
    }
    out
}

/// A target of a shared bus: its reading, its selections' spans, its score with the others' transfers not counted.
type Target<'a> = (&'a Candidate, Vec<(i64, i64)>, f64);

/// A reading's transfers' windows, and each window's sampling edges and whether the capture cuts it.
type Win = (Vec<(i64, i64)>, Vec<(usize, bool)>);

pub const SHARED_COVER: f64 = 0.95; // the targets' selections together hold this share of the clock's bursts or more
pub const SHARED_SNUG: f64 = 0.5; // each target's select snug round its bursts this share at least
pub const SHARED_MAX: usize = 8; // select lines on one clock tried in sets for one bus of targets
pub const SHARED_CUT: f64 = 0.1; // a target's select cutting this share of the bursts it reaches at most
pub const SHARED_END: f64 = 16.0; // half periods: a select ends this soon after its last transfer (a byte's time)
pub const SHARED_FREE: usize = 2; // transfers outside every captured select: a target of its own, read without its CS

/// How many of the clock's bursts wake an SD card (74 clocks or more before the first select, at `at`, the data at rest,
/// high).
fn woken_bursts(view: &View, clock: &[i64], data: &[String], at: i64) -> usize {
    let bursts = transfers_of(clock);
    let before: Vec<(i64, i64)> = bursts
        .into_iter()
        .filter(|(a, b)| b > a)
        .take_while(|b| b.1 < at)
        .collect();
    let (Some(a), Some(b)) = (before.first(), before.last()) else {
        return 0;
    };
    let changes = |e: &[i64], a: i64| e.partition_point(|&x| x <= b.1) - e.partition_point(|&x| x < a);
    if changes(clock, a.0) + 1 < 2 * WAKE_CLOCKS {
        return 0;
    }
    // (the data is put to rest as the clock begins: looked at from the clock's second change on)
    let from = clock[clock.partition_point(|&x| x < a.0) + 1];
    let rests = |l: &String| {
        view.channel(l)
            .is_some_and(|c| changes(c.edges, from) == 0 && level_at(c.edges, c.initial, from) == 1)
    };
    if data.iter().all(rests) { before.len() } else { 0 }
}

/// One clocked bus with a target on each select line (Python's `staged.shared_buses`): CLK and the data lines
/// shared, each select's own reading counting the other targets' transfers against it. Selections that never
/// overlap and hold the clock's bursts between them are the bus: one candidate of all its lines, its targets'
/// readings in its layers (`targets`), each a claim of its own when the bus is chosen.
/// `windows`: each candidate's transfers' windows (its selections; the transfers' own times are their sampling edges').
fn shared(view: &View, cands: &[Candidate], windows: &[Win]) -> Vec<Candidate> {
    let mut by: std::collections::BTreeMap<(String, Vec<String>), Vec<&Candidate>> = Default::default();
    // the lines read without a select: a target whose CS is not captured (Python's `free` member)
    let mut nocs: std::collections::BTreeMap<(String, Vec<String>), &Candidate> = Default::default();
    for c in cands {
        let mut data: Vec<String> = c
            .roles
            .iter()
            .filter(|(k, _)| k.starts_with("data"))
            .map(|(_, v)| v.clone())
            .collect();
        data.sort();
        let key = (c.roles["clk"].clone(), data);
        if c.roles.contains_key("cs") {
            by.entry(key).or_default().push(c);
        } else if nocs.get(&key).is_none_or(|b| c.score > b.score) {
            nocs.insert(key, c);
        }
    }
    let mut out = vec![];
    for ((clk, data), per) in by {
        // (one whose transfers a latch tells apart has no select: no target of a select's bus)
        let free = nocs.get(&(clk.clone(), data.clone())).copied();
        let free = free.filter(|f| !f.evidence.contains_key("latched"));
        let least = if free.is_some() { 1 } else { 2 };
        // each select line once (its best reading)
        let mut by_cs: std::collections::BTreeMap<&str, &Candidate> = Default::default();
        for c in per {
            let cs = c.roles["cs"].as_str();
            if by_cs.get(cs).is_none_or(|b| c.score > b.score) {
                by_cs.insert(cs, c);
            }
        }
        if by_cs.len() < least {
            continue;
        }
        let Some(ch) = view.channel(&clk) else { continue };
        // (the clock as the targets' readings took it: its pulses shorter than a quarter period out (two samples at
        // least), as Python's gated view of the clock takes them, or as it is where they read it so - a clock of a few
        // samples a period has runs of a sample of its own; crosstalk's pulses go: pulses of two samples coupled into a
        // clock of twelve, kept with a sample's out, made bursts of their own outside every select, a target read
        // without its select out of nothing, spimulti-137 + xtalk:0.3:01, rust plan notes §94)
        let as_is = by_cs
            .values()
            .filter(|c| c.params.get("clean").and_then(|v| v.as_str()) == Some(CLEAN_NAMES[AS_IS]))
            .count();
        let ce = if 2 * as_is > by_cs.len() {
            ch.edges.to_vec()
        } else {
            let d = deglitch(ch.edges, 2);
            let h = median(&d.windows(2).map(|w| (w[1] - w[0]) as f64).collect::<Vec<_>>());
            deglitch(ch.edges, ((h / 2.0) as i64).max(2))
        };
        let mid: Vec<i64> = transfers_of(&ce)
            .iter()
            .filter(|(a, b)| b > a)
            .map(|(a, b)| (a + b) / 2)
            .collect();
        if mid.is_empty() {
            continue;
        }
        // a target's score with the other targets' transfers not counted against it: the clock's bursts outside its
        // windows (select_frames), the sampling edges outside them (covered) and the data's changes outside them
        // (inside) are the other targets' (the set below is held to hold the clock's bursts between them)
        let adjusted = |c: &Candidate| {
            let e = |k: &str| c.evidence.get(k).and_then(|x| x.as_f64()).unwrap_or(1.0);
            let f = e("select_frames");
            let out = (f * f * (e("covered") / 0.9).min(1.0) * e("inside") * e("single_window")).max(1e-12);
            (c.score / out).min(0.99)
        };
        // (a target's selections: the windows its transfers were read in)
        let spans = |c: &Candidate| -> Vec<(i64, i64)> {
            let mut s = cands
                .iter()
                .position(|x| std::ptr::eq(x, c))
                .and_then(|i| windows.get(i).map(|w| w.0.clone()))
                .unwrap_or_default();
            s.sort();
            s
        };
        // (an SD card's waking clocks, before any select: nobody's transfers)
        let first = by_cs.values().filter_map(|c| spans(c).first().map(|w| w.0)).min();
        let woken = first.map_or(0, |at| woken_bursts(view, &ce, &data, at));
        let mid = mid[woken..].to_vec();
        if mid.is_empty() {
            continue;
        }
        // a select never cuts a transfer: each burst of the clock its windows reach lies inside one of them (a line
        // toggling on its own cuts them anywhere), SHARED_CUT of them at most (a spike, a bounce) - with the bursts as
        // the clock is taken and as it is with its pulses of a sample out, a select cutting them in both: a select's
        // own edge coupled into the clock a tick after its last transfer is a pulse of the burst outside the window in
        // the first and gone in the second (spimulti-1122 + xtalk:0.3's target of three windows, rust plan notes §87)
        let bursts_of = [transfers_of(&ce), transfers_of(&deglitch(ch.edges, 2))];
        // (a window opening and closing inside one burst of the clock is a pulse on the select - a neighbour's edge
        // coupled in - no selection: it cuts that burst and overlaps the window of the target the burst is, and kept
        // that target out of the bus, its transfers read without a select: spimulti-519 + xtalk:0.3:01, holdout 1125's
        // shape, rust plan notes §89)
        let no_pulses = |sp: &[(i64, i64)]| -> Vec<(i64, i64)> {
            sp.iter()
                .copied()
                .filter(|&(s, e)| !bursts_of[0].iter().any(|&(a, b)| a < s && e < b))
                .collect()
        };
        let cuts = |sp: &[(i64, i64)]| cuts_bursts(&no_pulses(sp), &bursts_of);
        let holds = |sp: &[(i64, i64)]| -> Vec<bool> {
            mid.iter()
                .map(|&m| {
                    let k = sp.partition_point(|&(a, _)| a <= m);
                    k > 0 && m <= sp[k - 1].1
                })
                .collect()
        };
        // (a target is a reading: a select whose reading scores nothing, the others' transfers not counted, is none -
        // with the sets taken in turn, a busy line's no reading made a bus of one select and the lines read without
        // one: spixtalk-54, rust plan notes §83;
        // and a target selects: its windows that are no pulses hold a burst - another clock's select, its windows
        // inside this clock's bursts where their transfers meet, all pulses here, made a bus with this clock's target
        // as a target of nothing, rust plan notes §93)
        let mut list: Vec<Target> = by_cs
            .values()
            .map(|&c| (c, spans(c), adjusted(c)))
            .filter(|x| !x.1.is_empty() && !cuts(&x.1) && x.2 > 0.0 && holds(&no_pulses(&x.1)).contains(&true))
            .collect();
        list.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap());
        list.truncate(SHARED_MAX);
        let held_by: Vec<Vec<bool>> = list.iter().map(|x| holds(&x.1)).collect();
        let apart =
            |a: &[(i64, i64)], b: &[(i64, i64)]| !b.iter().any(|&(s, e)| a.iter().any(|&(x, y)| x <= e && y >= s));
        let whole: Vec<Vec<(i64, i64)>> = list.iter().map(|x| no_pulses(&x.1)).collect();
        // every set of targets whose selections never overlap, as a reading of the bus: the one holding the most
        // bursts, then scoring best, of those that make a bus (each select snug, two targets or more with the one read
        // without its select): a set that does not - a line whose wide windows hold every burst, alone - leaves the
        // next one its place (rust plan notes §83: spimultimix-1022's targets of one and two windows)
        let mut sets: Vec<((f64, f64), Vec<usize>)> = vec![];
        let n = list.len();
        for mask in 1u32..(1u32 << n) {
            let set: Vec<usize> = (0..n).filter(|&i| mask & (1 << i) != 0).collect();
            if set.len() < least {
                continue;
            }
            if set
                .iter()
                .enumerate()
                .any(|(a, &i)| set[a + 1..].iter().any(|&j| !apart(&whole[i], &whole[j])))
            {
                continue;
            }
            // the bursts held, each weighed by the best score of the targets holding it (a decoy line whose wide
            // windows hold many bursts by chance, its reading poor, weighs little)
            let held: f64 = (0..mid.len())
                .map(|k| {
                    set.iter()
                        .filter(|&&i| held_by[i][k])
                        .map(|&i| list[i].2)
                        .fold(0.0, f64::max)
                })
                .sum();
            let sum: f64 = set.iter().map(|&i| list[i].2).sum();
            sets.push(((held, sum), set));
        }
        // (a stable sort: among equal keys the first mask, as the first best before)
        sets.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap());
        // (the bursts outside the selections another target's only where the selections end with their transfers:
        // a select held on after them - or a line changing at random, whose windows hold a few bursts by chance - says
        // nothing of the bursts beyond; each window's margin after the clock's last edge in it no longer than a
        // byte's time)
        let gaps: Vec<f64> = ce.windows(2).map(|w| (w[1] - w[0]) as f64).collect();
        let half = median(&gaps);
        let ends_snug = |sp: &[(i64, i64)]| -> bool {
            let (mut held, mut snug) = (0usize, 0usize);
            for &(a, b) in sp {
                let lo = ce.partition_point(|&x| x < a);
                let hi = ce.partition_point(|&x| x < b);
                if hi > lo {
                    held += 1;
                    if b - ce[hi - 1] <= (SHARED_END * half) as i64 {
                        snug += 1;
                    }
                }
            }
            snug as f64 >= SHARED_SNUG * held.max(1) as f64
        };
        let bus = |set: &[usize]| -> Option<Candidate> {
            let mut cover =
                (0..mid.len()).filter(|&k| set.iter().any(|&i| held_by[i][k])).count() as f64 / mid.len() as f64;
            let snug = set.iter().all(|&i| {
                list[i]
                    .0
                    .evidence
                    .get("select_snug")
                    .and_then(|x| x.as_f64())
                    .unwrap_or(0.0)
                    >= SHARED_SNUG
            });
            if !snug {
                return None;
            }
            // the bursts no captured select holds, read by the lines without one: a target whose CS is not on the probe
            // (SHARED_FREE of its transfers or more, all of them framed by that reading)
            let mut members: Vec<(&Candidate, f64)> = set.iter().map(|&i| (list[i].0, list[i].2)).collect();
            // (the target read without its select: its windows inside the captured selections, left to their targets)
            let mut outside: Option<(*const Candidate, Vec<bool>)> = None;
            if cover < SHARED_COVER
                && let Some(f) = free
                && set.iter().all(|&i| ends_snug(&list[i].1))
            {
                let held: Vec<bool> = (0..mid.len()).map(|k| set.iter().any(|&i| held_by[i][k])).collect();
                let fh = holds(&spans(f));
                let rest: Vec<usize> = (0..mid.len()).filter(|&k| !held[k] && fh[k]).collect();
                let both = (0..mid.len()).filter(|&k| held[k] || fh[k]).count() as f64 / mid.len() as f64;
                // (the bursts left are no target's of its own where a captured select outside the set holds every one
                // of them and selects as a CS does - snug at its start, its own windows holding the bursts snugly
                // (`tight_windows`, Python's `_tight_windows`): those are that select's transfers, and a set that left
                // it out - a line toggling on its own, a few of its windows round the bursts by chance, the I2C's slow
                // SDA - made a bus of a target of one transfer and the lines read without a select, odslow
                // nack-73's, rust plan notes §90, §94; a decoy's wide windows holding the target's transfers are not
                // tight, and a target whose CS went uncaptured stays, spicsx/lowrate-178's)
                let theirs = (0..list.len()).any(|j| {
                    !set.contains(&j)
                        && list[j]
                            .0
                            .evidence
                            .get("select_snug")
                            .and_then(|x| x.as_f64())
                            .unwrap_or(0.0)
                            >= SHARED_SNUG
                        && rest.iter().all(|&k| held_by[j][k])
                        && tight_windows(
                            view.channel(&list[j].0.roles["cs"]).unwrap_or(ch),
                            list[j].0.params.get("cs_active").and_then(|x| x.as_u64()).unwrap_or(0) as u8,
                            &bursts_of[0],
                            half,
                        ) >= SHARED_SNUG
                });
                if rest.len() >= SHARED_FREE && both >= SHARED_COVER && !theirs {
                    members.push((f, f.score));
                    cover = both;
                    let taken: Vec<(i64, i64)> = set.iter().flat_map(|&i| list[i].1.iter().copied()).collect();
                    let own = cands
                        .iter()
                        .position(|x| std::ptr::eq(x, f))
                        .and_then(|i| windows.get(i));
                    outside = own.map(|w| (f as *const Candidate, outside_of(w, &taken)));
                }
            }
            if cover < SHARED_COVER || members.len() < 2 {
                return None;
            }
            let w: Vec<f64> = members
                .iter()
                .map(|&(c, _)| {
                    c.evidence
                        .get("windows")
                        .and_then(|x| x.as_f64())
                        .unwrap_or(1.0)
                        .max(1.0)
                })
                .collect();
            let total = members.iter().zip(&w).map(|(m, w)| w * m.1).sum::<f64>() / w.iter().sum::<f64>() * cover;
            let mut roles: std::collections::BTreeMap<String, String> = Default::default();
            roles.insert("clk".into(), clk.clone());
            for (i, d) in data.iter().enumerate() {
                roles.insert(format!("data{i}"), d.clone());
            }
            let mut targets = vec![];
            let mut k = 0;
            for &(c, score) in &members {
                if let Some(cs) = c.roles.get("cs") {
                    roles.insert(if k == 0 { "cs".to_string() } else { format!("cs{k}") }, cs.clone());
                    k += 1;
                }
                let mut lay: Value = serde_json::from_str(c.layers.get()).unwrap_or(Value::Null);
                let mut evidence = c.evidence.clone();
                if let Some((p, gone)) = &outside
                    && std::ptr::eq(*p, c)
                    && let Some(w) = cands
                        .iter()
                        .position(|x| std::ptr::eq(x, c))
                        .and_then(|i| windows.get(i))
                {
                    let word = c.params.get("word_bits").and_then(|x| x.as_u64()).unwrap_or(8) as usize;
                    trim(&mut lay, &mut evidence, w, gone, word);
                }
                targets.push(
                    json!({"roles": c.roles, "score": score, "params": c.params, "evidence": evidence, "layers": lay}),
                );
            }
            let mut params = Map::new();
            params.insert("bus".into(), json!(format!("spi:{clk}")));
            params.insert("targets".into(), json!(targets.len()));
            params.insert("cover".into(), json!(cover));
            Some(Candidate {
                protocol: "spi".into(),
                roles,
                score: total,
                alt: None,
                params,
                evidence: Map::new(),
                layers: crate::claim::raw(serde_json::to_string(&json!({ "targets": targets })).unwrap()),
            })
        };
        // (of the sets making a bus, the first in that order: the bus scoring best of them all took a decoy's set or a
        // QSPI-like reading of more data lines, rust plan notes §83)
        if let Some(c) = sets.iter().find_map(|(_, set)| bus(set)) {
            out.push(c);
        }
    }
    out
}

/// How tightly a select line's own windows hold the clock's bursts (Python's `staged._tight_windows`): of its whole
/// windows at the active level `active`, a clock period long or more (its changes within a quarter period one), the
/// share holding one of `bursts` snugly - the margins before and after it together no longer than the burst, a burst
/// reaching past a window's end by a period still inside. A target's CS selects each of its transfers so; a line that
/// changes on its own (another bus's line, a decoy) holds a burst in a few of its windows by chance.
fn tight_windows(cs: &Channel, active: u8, bursts: &[(i64, i64)], half: f64) -> f64 {
    let period = 2.0 * half;
    let e = deglitch(cs.edges, ((half / 2.0) as i64).max(2));
    let tol = period as i64;
    let ws: Vec<(i64, i64)> = (0..e.len().saturating_sub(1))
        .filter(|&i| (cs.initial as usize + i + 1) & 1 == (active & 1) as usize)
        .map(|i| (e[i], e[i + 1]))
        .filter(|&(a, b)| b - a >= tol)
        .collect();
    if ws.len() < 2 {
        return 0.0;
    }
    let mut snug = vec![false; ws.len()];
    for &(bs, be) in bursts {
        let j = ws.partition_point(|&(a, _)| a <= bs + tol);
        if j == 0 {
            continue;
        }
        let (a, b) = ws[j - 1];
        if be - tol <= b && (bs - a).max(0) + (b - be).max(0) <= be - bs {
            snug[j - 1] = true;
        }
    }
    snug.iter().filter(|&&s| s).count() as f64 / ws.len() as f64
}

/// Whether a select's windows `sp` cut the clock's bursts - more than SHARED_CUT of those they reach not inside one
/// of them - in every one of `views` (the bursts of the clock as taken and with its pulses of a sample out): a pulse
/// coupled into the clock from the select's own edge lies outside its window in one and is gone in the other.
fn cuts_bursts(sp: &[(i64, i64)], views: &[Vec<(i64, i64)>]) -> bool {
    views.iter().all(|bursts| {
        let (mut reached, mut cut) = (0usize, 0usize);
        for &(a, b) in bursts {
            let over: Vec<&(i64, i64)> = sp.iter().filter(|&&(s, e)| s <= b && e >= a).collect();
            if over.is_empty() {
                continue;
            }
            reached += 1;
            if !over.iter().any(|&&(s, e)| s <= a && b <= e) {
                cut += 1;
            }
        }
        cut as f64 > SHARED_CUT * reached as f64
    })
}

/// Which of a reading's windows lie inside the spans `taken` (their middles): the transfers a target read without
/// its select leaves to the targets whose selections were captured.
fn outside_of(w: &Win, taken: &[(i64, i64)]) -> Vec<bool> {
    w.0.iter()
        .map(|&(a, b)| {
            let m = (a + b) / 2;
            taken.iter().any(|&(s, e)| s <= m && m <= e)
        })
        .collect()
}

/// A target read without its select, as its claim on a shared bus (Python's `staged._outside`): its transfers in
/// the windows `gone` left out (another target's, read by its own claim), its lower layers' items inside them too,
/// its frame counts (`frames`, `frames_whole`, `frames_fit`: `wireskein_analysis::read_fit`) of the windows kept.
fn trim(lay: &mut Value, evidence: &mut Map<String, Value>, w: &Win, gone: &[bool], word: usize) {
    if !gone.iter().any(|&g| g) {
        return;
    }
    let dropped: Vec<(i64, i64)> = w.0.iter().zip(gone).filter(|(_, g)| **g).map(|(&x, _)| x).collect();
    let inside = |v: &Value| {
        let (Some(s), Some(e)) = (v.get("s").and_then(|x| x.as_i64()), v.get("e").and_then(|x| x.as_i64())) else {
            return false;
        };
        let m = (s + e) / 2;
        dropped.iter().any(|&(a, b)| a <= m && m <= b)
    };
    if let Some(Value::Array(tr)) = lay.get_mut("transfers") {
        // (a transfer a window: in the windows' order)
        if tr.len() == gone.len() {
            let mut k = 0;
            tr.retain(|_| {
                k += 1;
                !gone[k - 1]
            });
        } else {
            tr.retain(|x| !inside(x));
        }
    }
    for key in ["frames", "words"] {
        if let Some(Value::Array(xs)) = lay.get_mut(key) {
            xs.retain(|x| !inside(x));
        }
    }
    let kept: Vec<(usize, bool)> = w.1.iter().zip(gone).filter(|(_, g)| !**g).map(|(&x, _)| x).collect();
    let whole: Vec<usize> = kept.iter().filter(|(_, c)| !*c).map(|&(k, _)| k).collect();
    evidence.insert("windows".into(), json!(kept.len()));
    evidence.insert("frames".into(), json!(kept.len()));
    evidence.insert("frames_whole".into(), json!(whole.len()));
    evidence.insert(
        "frames_fit".into(),
        json!(whole.iter().filter(|&&k| k.is_multiple_of(word)).count()),
    );
}

/// The most chance that two lines of random bits give one of them as many of an SPI bus's transfers in which it sends
/// while the other holds still through the first word as its MOSI has, for that line to be named its MOSI
/// (`name_directions`, `sender`): a bus's data both ways random, as a test's or a protocol's that sends no command
/// first, tells no direction (rust plan notes §82, §89).
pub const DIRECTION_CHANCE: f64 = 0.01;

/// A role an SPI claim numbers its data lines by (`data0`, `data1`, ...), not yet named by direction.
pub fn is_numbered_data(role: &str) -> bool {
    role.len() > 4 && role.starts_with("data") && role[4..].bytes().all(|c| c.is_ascii_digit())
}

/// Any of an SPI bus's data roles: its direction's (`mosi`, `miso`), a display's command line (`dc`) or its number's
/// (`data0`, ...): hints, specs and readers take either.
pub fn is_data_role(role: &str) -> bool {
    matches!(role, "mosi" | "miso" | "dc") || is_numbered_data(role)
}

/// Commands with what goes with them, seen on the line that tells them apart, for it to be named so (`command_select`).
const DC_COMMANDS: usize = 2;

/// Of an SPI bus's data lines, the one a display's controller tells commands from data by (D/C, RS, A0; an ILI9341's,
/// an SSD1306's): low through a command's byte, high through what goes with it. It holds its level through every byte;
/// where it changes inside a transfer, that begins with a command, each command of one byte before its data; where
/// the select is let go in between, whole transfers of commands and whole ones of data. A chip that answers only FF
/// after its command looks like it, but what goes with the commands is then the clocks for the answer, one level all
/// along on the other lines: a display is sent something.
/// None: no line does so. transfers: with each line's bytes in hex.
pub fn command_select<'a>(transfers: &[&Map<String, Value>], lines: &[&'a str]) -> Option<&'a str> {
    let hex = |t: &Map<String, Value>, l: &str| t.get(l).and_then(|v| v.as_str()).unwrap_or("").to_string();
    lines
        .iter()
        .find(|&&l| {
            let (mut inside, mut low, mut high, mut sent) = (0, 0, 0, false);
            for t in transfers {
                let h = hex(t, l);
                let levels: Option<Vec<bool>> = (0..h.len() / 2)
                    .map(|k| match &h[2 * k..2 * k + 2] {
                        "00" => Some(false),
                        "ff" => Some(true),
                        _ => None,
                    })
                    .collect();
                let Some(v) = levels.filter(|v| !v.is_empty() && h.len() % 2 == 0) else {
                    return false;
                };
                let (some_low, some_high) = (v.contains(&false), v.contains(&true));
                match (some_low, some_high) {
                    (true, true) => {
                        // (each run of commands before data one byte long, the transfer begun with one)
                        let runs: Vec<usize> = v.chunk_by(|a, b| a == b).filter(|r| !r[0]).map(<[bool]>::len).collect();
                        let last_low = !v[v.len() - 1];
                        if v[0] || runs[..runs.len() - last_low as usize].iter().any(|&n| n != 1) {
                            return false;
                        }
                        inside += runs.len() - last_low as usize;
                    }
                    (true, false) => low += 1,
                    _ => high += 1,
                }
                sent |= lines.iter().filter(|&&o| o != l).any(|&o| {
                    let b = hex(t, o);
                    v.iter()
                        .enumerate()
                        .any(|(k, &data)| data && b.get(2 * k..2 * k + 2).is_some_and(|x| x != "00" && x != "ff"))
                });
            }
            sent && (inside >= DC_COMMANDS || inside + low.min(high) >= DC_COMMANDS)
        })
        .copied()
}

/// An SPI reading (its roles, params and layers) read over with the line that tells a display's commands from data, where
/// one of `spare` does so: it moves between the transfers as often as in them (low before the select, or between a
/// command and its data), as no data line does, so the reading left it out. By its look (`command_select`) where the bus
/// has a select; without one, or where several commands come before their data (a small OLED's), only by what is said
/// (`display`).
fn with_command_line(
    view: &View,
    roles: &std::collections::BTreeMap<String, String>,
    params: &Map<String, Value>,
    layers: &serde_json::value::RawValue,
    spare: impl Fn(&str) -> bool,
) -> Option<Candidate> {
    let (clk, cs) = (roles.get("clk")?, roles.get("cs"));
    let data: Vec<&str> = roles
        .iter()
        .filter(|(r, _)| is_data_role(r))
        .map(|(_, l)| l.as_str())
        .collect();
    if !(1..=2).contains(&data.len()) || params.contains_key("commands") {
        return None;
    }
    let spare: Vec<&Channel> = view
        .channels
        .iter()
        .filter(|l| l.edges.len() >= DC_COMMANDS && !roles.values().any(|n| n == l.name) && spare(l.name))
        .collect();
    if spare.is_empty() {
        return None;
    }
    let transfers = |layers: &serde_json::value::RawValue| {
        let told: Told = serde_json::from_str(layers.get()).unwrap_or_default();
        told.transfers
    };
    let had = transfers(layers);
    let spans: Vec<(i64, i64)> = had
        .iter()
        .filter_map(|t| Some((t.get("s")?.as_i64()?, t.get("e")?.as_i64()?)))
        .collect();
    let given = Given {
        rise: Some(params.get("sample_edge")?.as_str()? == "rise"),
        cs_active: params.get("cs_active").and_then(|v| v.as_u64()).map(|a| a as u8),
        word_bits: None,
        views: 0,
    };
    spare.iter().find_map(|l| {
        // (what the levels at the transfers' ends tell before any byte is read: low as two begin, or as one does where
        // it hardly moves, and high as one ends)
        let at = |t: i64| level_at(l.edges, l.initial, t) == 1;
        let low = spans.iter().filter(|x| !at(x.0)).take(DC_COMMANDS).count();
        let least = if l.edges.len() <= 4 {
            1
        } else {
            DC_COMMANDS.min(spans.len())
        };
        if low < least || !spans.iter().any(|x| at(x.1)) {
            return None;
        }
        let all: Vec<&str> = data.iter().copied().chain([l.name]).collect();
        let mut read = fixed(view, clk, cs.map(String::as_str), &all, given)?;
        let now = transfers(&read.layers);
        let alike = now.len() == had.len()
            && now
                .iter()
                .zip(&had)
                .all(|(a, b)| data.iter().all(|d| a.get(*d) == b.get(*d)));
        read.evidence.remove("reading_only");
        // (it falls for a command and rises after it, and has no other business)
        let commands: usize = now
            .iter()
            .filter_map(|t| t.get(l.name)?.as_str())
            .map(|h| h.as_bytes().chunk_by(|a, b| a == b).filter(|r| r[0] == b'0').count())
            .sum();
        let alike = alike && l.edges.len() <= 2 * (commands + 1);
        let looks = || cs.is_some() && command_select(&now.iter().collect::<Vec<_>>(), &all) == Some(l.name);
        let says = || {
            let lay: Map<String, Value> = serde_json::from_str(read.layers.get()).unwrap_or_default();
            crate::display::read(&lay, &read.params).is_some_and(|m| m.evidence["dc_pin"] == l.name)
        };
        (alike && (looks() || says())).then_some(read)
    })
}

/// The targets of a bus of several (`shared`) among the claims and the buses with no select, each with its display's
/// command line where a line that no claim has is one: the targets of a bus share its lines, and that line is one
/// target's alone.
pub fn command_lines_of_claims(view: &View, claims: &mut [crate::Claim]) {
    let open = |c: &crate::Claim| c.protocol == "spi" && (c.bus.is_some() || !c.roles.contains_key("cs"));
    if !claims.iter().any(open) {
        return;
    }
    let used: std::collections::BTreeSet<String> = claims.iter().flat_map(|c| c.roles.values().cloned()).collect();
    for c in claims.iter_mut().filter(|c| open(c)) {
        if let Some(read) = with_command_line(view, &c.roles, &c.params, &c.layers, |l| !used.contains(l)) {
            c.roles = read.roles;
            c.layers = read.layers;
        }
    }
}

/// The buses read on one data line, each with the other where a line that no claim has is it but moved too little to be
/// found: a register read once and answered with 0x80 or 0xFF. Each of its changes is where a data line's are: between
/// two sampling edges and nearer the first, or in the pause before a transfer or after it. That is enough where its name
/// says that it is the other data line; without a name they come at one moment of the clock's period, and some of them
/// inside a byte, so that no line of no part in the bus would do so by chance.
pub fn quiet_lines_of_claims(view: &View, claims: &mut [crate::Claim]) {
    let mut used: std::collections::BTreeSet<String> = claims.iter().flat_map(|c| c.roles.values().cloned()).collect();
    for c in claims.iter_mut() {
        if c.protocol != "spi" || c.bus.is_some() || c.params.contains_key("commands") || c.roles.contains_key("dc") {
            continue;
        }
        let spare: Vec<&Channel> = (view.channels.iter())
            .filter(|l| (1..QUIET_MOST).contains(&l.edges.len()) && !used.contains(l.name))
            .collect();
        if let Some((read, line)) = with_quiet_line(view, c, &spare) {
            c.roles = read.roles;
            c.layers = read.layers;
            used.insert(line);
        }
    }
}

/// A line of so many changes is found as any data line is.
const QUIET_MOST: usize = 9;
/// Changes without a name to them, at least, and how rarely another's would be so.
const QUIET_LEAST: usize = 2;
const QUIET_CHANCE: f64 = 0.02;

fn with_quiet_line(view: &View, c: &crate::Claim, spare: &[&Channel]) -> Option<(Candidate, String)> {
    #[derive(serde::Deserialize, Default)]
    struct Bits {
        #[serde(default)]
        t: Vec<i64>,
    }
    #[derive(serde::Deserialize, Default)]
    struct Lay {
        #[serde(default)]
        bits: Bits,
        #[serde(default)]
        transfers: Vec<Map<String, Value>>,
    }
    let (clk, cs) = (c.roles.get("clk")?, c.roles.get("cs"));
    let data: Vec<&str> = (c.roles.iter())
        .filter(|(r, _)| is_data_role(r))
        .map(|(_, l)| l.as_str())
        .collect();
    let &[own] = data.as_slice() else { return None };
    if spare.is_empty() {
        return None;
    }
    let lay: Lay = serde_json::from_str(c.layers.get()).ok()?;
    let t = lay.bits.t;
    let spans: Vec<(i64, i64)> = (lay.transfers.iter())
        .filter_map(|x| Some((x.get("s")?.as_i64()?, x.get("e")?.as_i64()?)))
        .collect();
    let within: Vec<f64> = (t.windows(2))
        .filter(|w| spans.iter().any(|s| s.0 <= w[0] && w[1] <= s.1))
        .map(|w| (w[1] - w[0]) as f64)
        .collect();
    if within.len() < 7 {
        return None;
    }
    let period = median(&within);
    let busy: i64 = spans.iter().map(|s| s.1 - s.0).sum();
    let share = busy as f64 / view.n_samples.max(1) as f64;
    let given = Given {
        rise: Some(c.params.get("sample_edge")?.as_str()? == "rise"),
        cs_active: c.params.get("cs_active").and_then(|v| v.as_u64()).map(|a| a as u8),
        word_bits: None,
        views: 0,
    };
    let shifts: Vec<i64> = {
        let ck = view.channel(clk)?;
        let first = usize::from((ck.initial == 0) == (given.rise == Some(true)));
        ck.edges.iter().copied().skip(first).step_by(2).collect()
    };
    let selected = |v: i64| {
        cs.and_then(|l| view.channel(l))
            .is_none_or(|l| given.cs_active.is_none_or(|a| level_at(l.edges, l.initial, v) == a))
    };
    spare.iter().find_map(|l| {
        let says = crate::named::direction(l.name);
        let named = says.is_some() && says != crate::named::direction(own);
        if !named && (says.is_some() || l.edges.len() < QUIET_LEAST) {
            return None;
        }
        // (how far after the clock's other edge a change is, and which bit of its transfer it begins)
        let (mut after, mut bits) = (vec![], vec![]);
        for &v in l.edges {
            let Some(s) = spans.iter().find(|s| s.0 < v && v <= s.1) else {
                // (between transfers: its first bit, set before the clock; let go after the last)
                let near = |s: &&(i64, i64)| (s.0 - v).abs().min((v - s.1).abs()) as f64 <= period;
                if named && (selected(v) || spans.iter().any(|s| near(&s))) || spans.iter().any(|s| near(&s)) {
                    continue;
                }
                return None;
            };
            let k = t.partition_point(|&x| x < v);
            let shift = shifts.partition_point(|&x| x <= v + 1).checked_sub(1)?;
            let late = (v - shifts[shift]) as f64;
            let next = t.get(k)? - v;
            if late > period / 2.0 || (next as f64) < period / 8.0 {
                return None;
            }
            after.push(late);
            bits.push(k - t.partition_point(|&x| x < s.0));
        }
        if !named {
            let k = after.len();
            let (min, max) = (
                after.iter().copied().fold(f64::MAX, f64::min),
                after.iter().copied().fold(f64::MIN, f64::max),
            );
            let wide = ((max - min + 1.0) / period).min(1.0);
            let chance = 2.0 * k as f64 * wide.powi(k as i32 - 1) * share.powi(k as i32).max(ROLE_NEAR);
            if k < QUIET_LEAST || bits.iter().all(|b| b.is_multiple_of(8)) || chance > QUIET_CHANCE {
                return None;
            }
        }
        let all = [own, l.name];
        let mut read = fixed(view, clk, cs.map(String::as_str), &all, given)?;
        let now: Lay = serde_json::from_str(read.layers.get()).unwrap_or_default();
        let alike = now.transfers.len() == lay.transfers.len()
            && (now.transfers.iter().zip(&lay.transfers)).all(|(a, b)| a.get(own) == b.get(own));
        read.evidence.remove("reading_only");
        alike.then(|| (read, l.name.to_string()))
    })
}

/// Where a transfer's bits sent on one line first change (bits in the order sent: `lsb`, each byte's lowest first),
/// None when they never do.
fn first_change(hex: &str, lsb: bool) -> Option<usize> {
    let mut first = None;
    let mut k = 0;
    for i in 0..hex.len() / 2 {
        let b = u8::from_str_radix(hex.get(2 * i..2 * i + 2)?, 16).ok()?;
        for j in 0..8 {
            let bit = if lsb { (b >> j) & 1 } else { (b >> (7 - j)) & 1 };
            match first {
                None => first = Some(bit),
                Some(f) if f != bit => return Some(k),
                _ => {}
            }
            k += 1;
        }
    }
    None
}

pub const DIRECTION_WORD: usize = 8; // bits: a command's word, the answer's line holding still through it

/// Of two data lines, the one that sends while the other holds still through the first word (`DIRECTION_WORD`) in
/// most of the transfers of a word or more on both, and in more of them than two lines of random bits would give it
/// but by DIRECTION_CHANCE (a line of random bits holds still through a word one time in 2^(word - 1), either line
/// one in 2^(word - 2)): a controller sends a command in every transfer and the target answers after it (a flash's,
/// an SD card's, a sensor's register address), its line idle meanwhile. Which line moves first was asked before (rust
/// plan notes §82): random bits both ways give that to one line or the other half the time, and the tail at 1 % named
/// one random bus in a hundred, half of them the wrong way round; a line holding still through the command in most
/// of the transfers random bits never give (rust plan notes §89). None when no line does so. Where the other line holds
/// still to the end of every such transfer, it may as well be the controller's, with nothing to say to a converter that
/// only answers: told so only where each of them is of the one line and the names do not say otherwise.
/// transfers: each with its bit order (`lsb`: each byte's lowest bit sent first).
pub fn sender<'a>(transfers: &[(&Map<String, Value>, bool)], lines: &[&'a str; 2]) -> Option<&'a str> {
    let w = DIRECTION_WORD;
    let (mut votes, mut answered, mut total) = ([0usize; 2], [false; 2], 0usize);
    for (t, lsb) in transfers {
        let hex = lines.map(|l| t.get(l).and_then(|v| v.as_str()));
        let [Some(a), Some(b)] = hex else { continue };
        if 4 * a.len().min(b.len()) < w {
            continue;
        }
        total += 1;
        // (still: no change within the first word)
        let first = [a, b].map(|h| first_change(h, *lsb));
        if let Some(i) = match first.map(|k| k.is_none_or(|k| k >= w)) {
            [false, true] => Some(0),
            [true, false] => Some(1),
            _ => None,
        } {
            votes[i] += 1;
            answered[i] |= first[1 - i].is_some();
        }
    }
    let otherwise = |i: usize| {
        let says = lines.map(crate::named::direction);
        votes[1 - i] > 0 || says[i] == Some("miso") || says[1 - i] == Some("mosi")
    };
    let chance = 0.5f64.powi(w as i32 - 2);
    (0..2)
        .find(|&i| 2 * votes[i] > total && crate::i2c::tail(total, votes[i], chance) <= DIRECTION_CHANCE)
        .filter(|&i| answered[i] || !otherwise(i))
        .map(|i| lines[i])
}

/// The line a device pack the bus fits (identified or consistent) read its commands on (`command_pin`).
fn command_line<'a>(devices: &[Value], lines: &[&'a str]) -> Option<&'a str> {
    devices
        .iter()
        .filter(|d| matches!(d["level"].as_str(), Some("identified" | "consistent")))
        .find_map(|d| {
            let p = d["evidence"]["command_pin"].as_str()?;
            lines.iter().find(|l| **l == p).copied()
        })
}

/// What `name_directions` reads of a claim's layers.
#[derive(serde::Deserialize, Default)]
struct Told {
    #[serde(default)]
    transfers: Vec<Map<String, Value>>,
    #[serde(default)]
    devices: Vec<Value>,
}

/// The SPI claims' data lines named by direction where it can be told (docs/analysis-format.md §3.1: `mosi`,
/// `miso`), once for each bus: the claims of one clock and the same data lines (a bus's targets, each on its select)
/// are named alike, from all of their transfers and device packs (rust plan notes §82). The line a device pack the
/// bus fits read its commands on is MOSI; else of two lines the one sending while the other holds still through the
/// first word in most of the transfers, past chance (`sender`, §89). Where it cannot be told, the lines keep their numbers (`data0`, `data1`) and `params.direction`
/// is "unknown". A display's line that tells commands from data is `dc` (`command_select`), and is none of them. A
/// bus of more data lines (quad SPI: IO0..IO3) keeps its numbers; a claim named already (by hints) is left as it is.
pub fn name_directions(claims: &mut [crate::Claim]) {
    let mut buses: std::collections::BTreeMap<(String, Vec<String>), Vec<usize>> = Default::default();
    for (i, c) in claims.iter().enumerate() {
        if c.protocol != "spi" || c.roles.contains_key("mosi") || c.roles.contains_key("miso") {
            continue;
        }
        let mut lines: Vec<String> = c
            .roles
            .iter()
            .filter(|(r, _)| is_numbered_data(r))
            .map(|(_, l)| l.clone())
            .collect();
        if lines.is_empty() || lines.len() > 3 {
            continue;
        }
        lines.sort();
        let clk = c.roles.get("clk").cloned().unwrap_or_default();
        buses.entry((clk, lines)).or_default().push(i);
    }
    for ((_, mut lines), members) in buses {
        let told: Vec<(Told, bool)> = members
            .iter()
            .map(|&i| {
                let c = &claims[i];
                let lsb = c.params.get("bit_order").and_then(|v| v.as_str()) == Some("lsb");
                (serde_json::from_str(c.layers.get()).unwrap_or_default(), lsb)
            })
            .collect();
        let dc = {
            let ls: Vec<&str> = lines.iter().map(String::as_str).collect();
            let transfers: Vec<&Map<String, Value>> = told.iter().flat_map(|(t, _)| &t.transfers).collect();
            // (the line a display's commands were told by, else the one that looks like it)
            let told_by = told.iter().flat_map(|(t, _)| &t.devices);
            let told_by = told_by.filter_map(|d| d["evidence"]["dc_pin"].as_str());
            let told_by = told_by.filter_map(|p| ls.iter().copied().find(|l| *l == p)).next();
            told_by
                .or_else(|| command_select(&transfers, &ls).filter(|_| ls.len() > 1))
                .map(String::from)
        };
        if dc.is_none() && lines.len() > 2 {
            continue;
        }
        lines.retain(|l| Some(l) != dc.as_ref());
        let display = dc.is_some() || members.iter().any(|&i| claims[i].params.contains_key("dc"));
        let ls: Vec<&str> = lines.iter().map(String::as_str).collect();
        let devices: Vec<Value> = told.iter().flat_map(|(t, _)| t.devices.iter().cloned()).collect();
        let mosi = command_line(&devices, &ls)
            .or_else(|| match ls.as_slice() {
                [a, b] => {
                    let transfers: Vec<(&Map<String, Value>, bool)> = told
                        .iter()
                        .flat_map(|(t, lsb)| t.transfers.iter().map(|x| (x, *lsb)))
                        .collect();
                    sender(&transfers, &[a, b])
                }
                // (what a display is sent)
                [a] if display => Some(*a),
                _ => None,
            })
            .map(String::from);
        // (a part that only answers: a thermocouple's converter, a shift register read in)
        let loaded = members.iter().any(|&i| claims[i].params.contains_key("load"));
        let answers = match ls.as_slice() {
            [a] if mosi.is_none() => devices.iter().any(|d| d["evidence"]["answer_pin"] == **a) || loaded,
            _ => false,
        };
        for &i in &members {
            let c = &mut claims[i];
            if let Some(dc) = &dc {
                c.roles.retain(|_, l| l != dc);
                c.roles.insert("dc".into(), dc.clone());
            }
            if answers {
                c.roles.retain(|r, _| !is_numbered_data(r));
                c.roles.insert("miso".into(), lines[0].clone());
                continue;
            }
            let Some(mosi) = mosi.clone() else {
                c.params.insert("direction".into(), json!("unknown"));
                continue;
            };
            c.roles.retain(|r, _| !is_numbered_data(r));
            if let Some(m) = lines.iter().find(|l| **l != mosi) {
                c.roles.insert("miso".into(), m.clone());
            }
            c.roles.insert("mosi".into(), mosi);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_only_line_that_moves_is_the_controllers_unless_the_names_say_otherwise() {
        // a converter: zeros go out, results come in
        let told = |lines: &[&str; 2]| {
            let maps: Vec<Map<String, Value>> = (0..12)
                .map(|k| {
                    json!({lines[0]: "000000", lines[1]: format!("1234{:02x}", 9 * k)})
                        .as_object()
                        .cloned()
                        .unwrap()
                })
                .collect();
            let all: Vec<_> = maps.iter().map(|m| (m, false)).collect();
            sender(&all, lines).map(|s| s.to_string())
        };
        assert_eq!(told(&["MOSI", "MISO"]), None);
        assert_eq!(told(&["MISO", "MOSI"]).as_deref(), Some("MOSI"));
    }

    #[test]
    fn the_data_lines_named_by_who_sends_while_the_other_holds_still_or_the_command_a_pack_read() {
        let claim = |cs: &str, layers: Value| crate::Claim {
            protocol: "spi".into(),
            roles: [("clk", "SCLK"), ("cs", cs), ("data0", "MISO"), ("data1", "MOSI")]
                .iter()
                .map(|(r, l)| (r.to_string(), l.to_string()))
                .collect(),
            verdict: "confirmed".into(),
            score: 1.0,
            margin: 1.0,
            params: Map::new(),
            evidence: Map::new(),
            layers: crate::claim::raw(layers.to_string()),
            total: 1.0,
            rival: false,
            bus: None,
        };
        // a flash's JEDEC id: 0x9F out, the id back after it
        let ids =
            |k: usize| json!({"transfers": vec![json!({"s": 0, "e": 31, "MISO": "ffef4018", "MOSI": "9f000000"}); k]});
        let mut cs = vec![claim("CS", ids(7))];
        name_directions(&mut cs);
        assert_eq!(cs[0].roles.get("mosi").map(|s| s.as_str()), Some("MOSI"));
        assert_eq!(cs[0].roles.get("miso").map(|s| s.as_str()), Some("MISO"));
        assert!(!cs[0].roles.contains_key("data0") && !cs[0].params.contains_key("direction"));
        // one transfer: as likely from two lines of random bits, not told
        let mut cs = vec![claim("CS", ids(1))];
        name_directions(&mut cs);
        assert_eq!(cs[0].roles.get("data0").map(|s| s.as_str()), Some("MISO"));
        assert_eq!(cs[0].params["direction"], "unknown");
        // the same line moving first in every transfer, the other changing within the first byte too: random bits
        // give that order to one line or the other, no command and answer - not told (rust plan notes §89)
        let mut cs = vec![claim(
            "CS",
            json!({"transfers": vec![json!({"s": 0, "e": 7, "MISO": "3c", "MOSI": "9f"}); 12]}),
        )];
        name_directions(&mut cs);
        assert_eq!(cs[0].params["direction"], "unknown");
        // the answer's line still through the command in most transfers, not in every one: told
        let mut tr = vec![json!({"s": 0, "e": 15, "MISO": "ff12", "MOSI": "0b00"}); 5];
        tr.extend(vec![json!({"s": 0, "e": 15, "MISO": "3c12", "MOSI": "9f00"}); 3]);
        let mut cs = vec![claim("CS", json!({ "transfers": tr }))];
        name_directions(&mut cs);
        assert_eq!(cs[0].roles.get("mosi").map(|s| s.as_str()), Some("MOSI"));
        // both lines moving at once: not told, the numbers kept
        let mut cs = vec![claim(
            "CS",
            json!({"transfers": vec![json!({"s": 0, "e": 7, "MISO": "55", "MOSI": "aa"}); 9]}),
        )];
        name_directions(&mut cs);
        assert_eq!(cs[0].params["direction"], "unknown");
        // a bus's two targets told together: four ids each, too few alone, both named alike
        let mut cs = vec![claim("CS0", ids(4)), claim("CS1", ids(4))];
        name_directions(&mut cs);
        assert!(
            cs.iter()
                .all(|c| c.roles.get("mosi").map(|s| s.as_str()) == Some("MOSI"))
        );
        // a pack read its commands on one of them: that one is MOSI, whoever moved first, for the bus's every target
        let mut cs = vec![
            claim(
                "CS0",
                json!({"transfers": [{"s": 0, "e": 7, "MISO": "55", "MOSI": "aa"}],
                "devices": [{"device": "flash", "level": "identified", "evidence": {"command_pin": "MISO"}}]}),
            ),
            claim("CS1", ids(7)),
        ];
        name_directions(&mut cs);
        assert!(
            cs.iter()
                .all(|c| c.roles.get("mosi").map(|s| s.as_str()) == Some("MISO"))
        );
    }

    /// A display's line that tells commands from data is named by it, whether the select is held or let go in between;
    /// a chip whose answers are all FF is none.
    #[test]
    fn a_display_s_command_line_is_no_data_line() {
        let told = |rows: &[(&str, &str)]| -> Option<&'static str> {
            let t: Vec<Map<String, Value>> = rows
                .iter()
                .map(|(sda, dc)| json!({"SDA": sda, "DC": dc}).as_object().unwrap().clone())
                .collect();
            command_select(&t.iter().collect::<Vec<_>>(), &["DC", "SDA"])
        };
        let held = [
            ("2a00000007", "00ffffffff"),
            ("2b00000007", "00ffffffff"),
            ("2c0000", "00ffff"),
        ];
        assert_eq!(told(&held), Some("DC"));
        // all in one selection; the select let go between a command and its data; commands alone beside them
        assert_eq!(
            told(&[("2a000000072b0000000729", "00ffffffff00ffffffff00")]),
            Some("DC")
        );
        assert_eq!(
            told(&[("ae", "00"), ("a6d5", "0000"), ("3c7e", "ffff"), ("18ff", "ffff")]),
            Some("DC")
        );
        // a chip that answers FF, its register's number before each; an erased flash; one that tells its state
        assert_eq!(told(&[("0fff", "00ff"), ("2000", "00ff"), ("2100", "00ff")]), None);
        assert_eq!(
            told(&[("030010000000", "00000000ffff"), ("030020000000", "00000000ffff")]),
            None
        );
        assert_eq!(
            told(&[("0500", "ff00"), ("0300100055", "ffffffffff"), ("0500", "ff00")]),
            None
        );
        assert_eq!(told(&held[..1]), None);
    }

    #[test]
    fn a_reading_with_a_line_less_than_another_as_sure_is_left_out() {
        let cand = |data: &[&str], score: f64, unexplained: Option<(f64, &str)>| {
            let mut roles: std::collections::BTreeMap<String, String> = [
                ("clk".to_string(), "C".to_string()),
                ("cs".to_string(), "S".to_string()),
            ]
            .into();
            for (i, d) in data.iter().enumerate() {
                roles.insert(format!("data{i}"), d.to_string());
            }
            let mut evidence = Map::new();
            if let Some((u, l)) = unexplained {
                evidence.insert("unexplained".into(), json!(u));
                evidence.insert("unexplained_line".into(), json!(l));
            }
            Candidate {
                protocol: "spi".into(),
                roles,
                score,
                alt: None,
                params: Map::new(),
                evidence,
                layers: crate::claim::raw("{}".to_string()),
            }
        };
        let win = || -> Win { (vec![(0, 10)], vec![(8, false)]) };
        let kept = |out: Vec<Candidate>| -> Vec<usize> {
            let n = out.len();
            let (left, w) = whole_readings(out, (0..n).map(|_| win()).collect());
            assert_eq!(left.len(), w.len());
            left.iter().map(|c| c.roles.len() - 2).collect()
        };
        // MOSI alone leaves MISO gathering in its windows, the reading of both as sure: the part left out
        assert_eq!(
            kept(vec![
                cand(&["M"], 0.99, Some((0.9, "N"))),
                cand(&["M", "N"], 0.99, None)
            ]),
            vec![2]
        );
        // the reading of both less sure (the line read badly): the part stays
        assert_eq!(
            kept(vec![cand(&["M"], 0.99, Some((0.9, "N"))), cand(&["M", "N"], 0.6, None)]),
            vec![1, 2]
        );
        // the line gathering only a little (under a claim's cost): the part stays
        assert_eq!(
            kept(vec![
                cand(&["M"], 0.99, Some((0.2, "N"))),
                cand(&["M", "N"], 0.99, None)
            ]),
            vec![1, 2]
        );
        // the other reading reads another line, not the one left unexplained: the part stays
        assert_eq!(
            kept(vec![
                cand(&["M"], 0.99, Some((0.9, "N"))),
                cand(&["M", "X"], 0.99, None)
            ]),
            vec![1, 2]
        );
    }

    #[test]
    fn a_line_settled_against_it_as_captured() {
        // a data line with two one-tick pulses taken out: the same but for 2 ticks of 1000
        let a = [100, 101, 300, 500, 501, 700];
        let b = [300, 700];
        let (ca, cb) = (Channel::new("D", 0, &a), Channel::new("D", 0, &b));
        assert!((same_time(&ca, &cb, 1000) - 0.998).abs() < 1e-12);
        // a clock of 10-tick runs rubbed out to a flat line: half the time
        let clk: Vec<i64> = (1..100).map(|k| k * 10).collect();
        assert!((same_time(&Channel::new("C", 0, &clk), &Channel::new("C", 0, &[]), 1000) - 0.5).abs() < 0.011);
        assert_eq!(same_time(&ca, &ca, 1000), 1.0);
    }

    #[test]
    fn a_data_line_under_pulses_is_found_by_the_frames() {
        // 4 transfers of 2 bytes, mode 0 (a period of 10 ticks, data set on falls); MISO's own changes buried under
        // crosstalk's pulses of a tick every 7 ticks, many more than the clock's edges; a line of pulses only (no
        // changes of its own) beside it: MISO is the bus's data in its role's view, the other no line of it
        let (mut clk, mut miso) = (vec![], vec![]);
        let (mut ld, mut t) = (0u8, 100i64);
        let mut frames = vec![];
        for (i, m) in [[0x9fu8, 0x00], [0x03, 0x10], [0xa5, 0x5a], [0x01, 0x80]]
            .iter()
            .enumerate()
        {
            t += 10;
            for b in m {
                for k in 0..8 {
                    let x = (b >> (7 - k)) & 1;
                    if x != ld {
                        miso.push(t);
                        ld = x;
                    }
                    t += 5;
                    clk.push(t);
                    t += 5;
                    clk.push(t);
                }
            }
            frames.push((16 * i, 16 * i + 16));
            t += 60;
        }
        let n = t + 100;
        // (none on a tick MISO changes at: its changes are on multiples of 5)
        let pulses: Vec<i64> = (0..n / 7)
            .filter(|k| (7 * k + 3) % 5 != 0 && (7 * k + 4) % 5 != 0)
            .flat_map(|k| [7 * k + 3, 7 * k + 4])
            .collect();
        let mut noisy: Vec<i64> = miso.iter().chain(&pulses).copied().collect();
        noisy.sort();
        noisy.dedup();
        let v = View::new(
            1e6,
            n,
            vec![
                Channel::new("SCK", 0, &clk),
                Channel::new("MISO", 0, &noisy),
                Channel::new("X", 0, &pulses),
            ],
        )
        .unwrap();
        let rises: Vec<i64> = clk.iter().copied().step_by(2).collect();
        let (data, sel, ..) = roles(&v, &rises, &frames, &["SCK"], true, &[]);
        assert_eq!(data.iter().map(|d| d.0).collect::<Vec<_>>(), ["MISO"]);
        assert!(sel.is_empty());
        // a free clock of 4 ticks a period beside it, rubbed out at the bus's pace: flat through the frames in a data
        // line's view though busy as captured, a line of no word; MISO under its pulses is no such line
        let free: Vec<i64> = (1..n / 2).map(|k| 2 * k).collect();
        let fc = Channel::new("F", 0, &free);
        let mc = Channel::new("MISO", 0, &noisy);
        assert!(flat_data(&rises, &frames, &[&fc]));
        assert!(!flat_data(&rises, &frames, &[&mc]));
    }

    #[test]
    fn roles_finds_selects_that_share_the_frames_and_one_split_by_pulses() {
        // six frames of 16 bits at 10 ticks a period; CS0 low around frames 0, 2, 4, CS1 around 1, 3, 5 (rust plan
        // notes §72): neither holds the frames alone, the two together do. CS2 low around every frame, but pulses of
        // 12 ticks (past a period) in the middle of each window split it: whole at twice the period
        let (mut clk, mut cs0, mut cs1, mut cs2) = (vec![], vec![], vec![], vec![]);
        let (mut t, mut frames) = (100i64, vec![]);
        for i in 0..6usize {
            let cs = if i % 2 == 0 { &mut cs0 } else { &mut cs1 };
            cs.push(t);
            cs2.push(t);
            t += 10;
            for k in 0..16 {
                t += 5;
                clk.push(t);
                t += 5;
                clk.push(t);
                if k == 7 {
                    cs2.extend([t - 3, t + 9]);
                }
            }
            frames.push((16 * i, 16 * i + 16));
            t += 10;
            cs.push(t);
            cs2.push(t);
            t += 200;
        }
        let v = View::new(
            1e6,
            t + 100,
            vec![
                Channel::new("SCK", 0, &clk),
                Channel::new("CS0", 1, &cs0),
                Channel::new("CS1", 1, &cs1),
            ],
        )
        .unwrap();
        let rises: Vec<i64> = clk.iter().copied().step_by(2).collect();
        let (_, sel, ..) = roles(&v, &rises, &frames, &["SCK"], false, &[]);
        assert_eq!(sel.iter().map(|s| s.0).collect::<Vec<_>>(), ["CS0", "CS1"]);
        assert!(sel.iter().all(|s| (s.2 - 1.0).abs() < 1e-9));
        let v = View::new(
            1e6,
            t + 100,
            vec![Channel::new("SCK", 0, &clk), Channel::new("CS2", 1, &cs2)],
        )
        .unwrap();
        let (_, sel, ..) = roles(&v, &rises, &frames, &["SCK"], false, &[]);
        assert_eq!(sel.iter().map(|s| s.0).collect::<Vec<_>>(), ["CS2"]);
        assert_eq!(sel[0].1.len(), 12);
    }

    #[test]
    fn a_pulse_of_the_select_on_the_clock_cuts_no_burst() {
        // three bursts of 8 periods of 4 ticks, a select low round each; a pulse of a tick on the clock a tick after
        // the select's last rise (its own edge coupled in, spimulti-1122 + xtalk:0.3, rust plan notes §87): the burst
        // as taken runs past the window, with the pulses of a sample out it does not
        let (mut clk, mut sp) = (vec![], vec![]);
        let mut t = 100i64;
        for k in 0..3 {
            let s = t;
            t += 4;
            for _ in 0..8 {
                clk.extend([t, t + 2]);
                t += 4;
            }
            t += 2;
            sp.push((s, t));
            if k == 2 {
                clk.extend([t + 1, t + 2]);
            }
            t += 100;
        }
        let taken = transfers_of(&clk);
        let quiet = transfers_of(&deglitch(&clk, 2));
        assert!(cuts_bursts(&sp, std::slice::from_ref(&taken)));
        assert!(!cuts_bursts(&sp, &[taken, quiet.clone()]));
        // (a window ending in the middle of a burst cuts it in both)
        let mut short = sp.clone();
        short[1].1 -= 20;
        assert!(cuts_bursts(&short, &[transfers_of(&clk), quiet]));
    }

    #[test]
    fn reads_mode0_with_a_select() {
        // 4 transfers of 2 bytes, mode 0: data set on falls, sampled on rises; CS low around each
        let (mut clk, mut mosi, mut cs) = (vec![], vec![], vec![]);
        let (mut ld, mut t) = (0u8, 100i64);
        let msgs: [[u8; 2]; 4] = [[0x9f, 0x00], [0x03, 0x10], [0xa5, 0x5a], [0x01, 0x80]];
        for m in msgs {
            cs.push(t);
            t += 10;
            for b in m {
                for k in 0..8 {
                    let x = (b >> (7 - k)) & 1;
                    if x != ld {
                        mosi.push(t);
                        ld = x;
                    }
                    t += 5;
                    clk.push(t);
                    t += 5;
                    clk.push(t);
                }
            }
            t += 10;
            cs.push(t);
            t += 50;
        }
        let v = View::new(
            1e6,
            t + 100,
            vec![
                Channel::new("SCK", 0, &clk),
                Channel::new("MOSI", 0, &mosi),
                Channel::new("CS", 1, &cs),
            ],
        )
        .unwrap();
        let cs_ = candidates(&v);
        let c = cs_
            .iter()
            .filter(|c| c.roles.contains_key("cs"))
            .max_by(|a, b| a.score.partial_cmp(&b.score).unwrap());
        let c = c.expect("an SPI reading with its select");
        assert_eq!(c.evidence["mode"], json!(0));
        let lay: Value = serde_json::from_str(c.layers.get()).unwrap();
        assert_eq!(lay["transfers"][2]["MOSI"], json!("a55a"), "{lay}");
        assert!(c.score > 0.5, "{:?}", c.evidence);
        // (a transfer's times its first and last sampling edge, as Python's: the rises, not the select's window)
        let rises: Vec<i64> = clk.iter().step_by(2).copied().collect();
        for (k, tr) in lay["transfers"].as_array().unwrap().iter().enumerate() {
            assert_eq!(tr["s"], json!(rises[16 * k]), "{tr}");
            assert_eq!(tr["e"], json!(rises[16 * k + 15]), "{tr}");
        }
    }

    /// Lines of a bus asked `frames` (what is sent, what comes back) in mode 0 at 16 samples a bit, the answer pulled
    /// up: the clock, MOSI, MISO, the select.
    fn asked(frames: &[(&[u8], &[u8])]) -> ([Vec<i64>; 4], i64) {
        let (mut e, mut lv, mut t) = ([vec![], vec![], vec![], vec![]], [0u8, 0, 1, 1], 400i64);
        let mut put = |i: usize, t: i64, v: u8| {
            if lv[i] != v {
                lv[i] = v;
                e[i].push(t);
            }
        };
        for (sent, back) in frames {
            put(3, t, 0);
            for (a, b) in sent.iter().zip(*back) {
                for k in (0..8).rev() {
                    put(1, t + 1, a >> k & 1);
                    put(2, t + 2, b >> k & 1);
                    put(0, t + 8, 1);
                    put(0, t + 16, 0);
                    t += 16;
                }
            }
            put(3, t + 8, 1);
            put(2, t + 9, 1);
            t += 600;
        }
        (e, t + 4000)
    }

    #[test]
    fn a_transfer_alone_holds_its_data_lines_and_no_other() {
        // (an identity read once, a register read once: no line changes often enough to be told to keep to the clock,
        // and the select has one window)
        for f in [
            (&[0x9fu8, 0, 0, 0][..], &[0xffu8, 0xef, 0x40, 0x18][..]),
            (&[0x8a, 0][..], &[0xff, 0x5b][..]),
        ] {
            let ([clk, mosi, miso, cs], n) = asked(&[f]);
            assert!(mosi.len() < ROLE_MIN && miso.len() < 10);
            // (an interrupt beside it, in and out of the transfer, at no one place of the clock's period)
            let int = [430, 551, 613, 860, 1631];
            let v = View::new(
                16e6,
                n,
                vec![
                    Channel::new("SCK", 0, &clk),
                    Channel::new("MOSI", 0, &mosi),
                    Channel::new("MISO", 1, &miso),
                    Channel::new("CS", 1, &cs),
                    Channel::new("INT", 0, &int),
                ],
            )
            .unwrap();
            let all = candidates(&v);
            let c = all
                .iter()
                .max_by(|a, b| {
                    let worth = |c: &&Candidate| c.roles.len() as f64 * (c.score - crate::CLAIM_COST);
                    worth(a).partial_cmp(&worth(b)).unwrap()
                })
                .expect("a reading");
            let mut lines: Vec<&str> = c.roles.values().map(|x| x.as_str()).collect();
            lines.sort();
            assert_eq!(lines, ["CS", "MISO", "MOSI", "SCK"], "{:?}", c.roles);
        }
    }

    #[test]
    fn its_bits_frames_words_and_modes() {
        // 3 transfers of 2 bytes, mode 0 (data set on the falls), CS low around each
        let (mut clk, mut mosi, mut cs) = (vec![], vec![], vec![]);
        let (mut ld, mut t) = (0u8, 100i64);
        for m in [[0x9fu8, 0x00], [0x03, 0x10], [0xa5, 0x5a]] {
            cs.push(t);
            t += 10;
            for b in m {
                for k in 0..8 {
                    let x = (b >> (7 - k)) & 1;
                    if x != ld {
                        mosi.push(t);
                        ld = x;
                    }
                    t += 5;
                    clk.push(t);
                    t += 5;
                    clk.push(t);
                }
            }
            t += 10;
            cs.push(t);
            t += 50;
        }
        let v = View::new(
            1e6,
            t + 100,
            vec![
                Channel::new("SCK", 0, &clk),
                Channel::new("MOSI", 0, &mosi),
                Channel::new("CS", 1, &cs),
            ],
        )
        .unwrap();
        let cands = candidates(&v);
        let c = cands
            .iter()
            .filter(|c| c.roles.contains_key("cs"))
            .max_by(|a, b| a.score.partial_cmp(&b.score).unwrap())
            .unwrap();
        let lay: Value = serde_json::from_str(c.layers.get()).unwrap();
        assert_eq!(lay["bits"]["sample_edge"], json!("rise"));
        assert_eq!(lay["bits"]["t"].as_array().unwrap().len(), 48);
        let fr = lay["frames"].as_array().unwrap();
        assert_eq!(fr.len(), 3);
        assert!(fr.iter().all(|f| f["bits"] == json!(16)));
        let w: Vec<i64> = lay["words"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x["value"].as_i64().unwrap())
            .collect();
        assert_eq!(w, [0x9f, 0x00, 0x03, 0x10, 0xa5, 0x5a]);
        assert_eq!(lay["words"][2]["s"], fr[1]["s"]);
        assert_eq!(lay["words"][0]["pin"], json!("MOSI"));
        // the data changing on the falls: read on the rises only (mode 0), the bytes it reads per mode
        assert_eq!(lay["modes_ok"], json!([0]));
        assert_eq!(
            lay["modes"][0],
            json!({"mode": 0, "readable": true, "bytes": {"MOSI": "9f000310a55a"}})
        );
        assert_eq!(lay["modes"][1]["readable"], json!(false));
        // (the layers in Python's order)
        let raw = c.layers.get();
        let at: Vec<usize> = [
            "\"bits\"",
            "\"frames\"",
            "\"words\"",
            "\"transfers\"",
            "\"modes\"",
            "\"modes_ok\"",
        ]
        .iter()
        .map(|k| raw.find(k).unwrap())
        .collect();
        assert!(at.windows(2).all(|w| w[0] < w[1]), "{at:?}");
    }

    #[test]
    fn a_reading_of_a_part_of_the_bus_has_a_rival() {
        // a clock of 4 ticks a period and two data lines with no select; the second line takes a noisy neighbour's
        // crosstalk as pulses of three ticks over the whole capture, so that no reading takes it as data (not in a
        // data line's view either, `roles`: its runs under 3 ticks taken out; pulses of two ticks it reads through,
        // spivar-36+xtalk:0.3), but its own changes gather in the transfers as the first's: the SPI reading of the
        // clock and the first line explains a part of the bus only
        let (mut clk, mut a, mut b) = (vec![], vec![], vec![]);
        let (mut la, mut lb, mut t, mut x) = (0u8, 0u8, 100i64, 0x2545_f491u32);
        let mut next = || {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x
        };
        for _ in 0..9 {
            for _ in 0..32 {
                let r = next();
                let (ba, bb) = ((r & 1) as u8, ((r >> 1) & 1) as u8);
                if ba != la {
                    a.push(t);
                    la = ba;
                }
                if bb != lb {
                    b.push(t);
                    lb = bb;
                }
                clk.push(t + 2);
                clk.push(t + 4);
                t += 4;
            }
            t += 600;
        }
        // (the pulses toggle the line: a tick both the line and a pulse change at cancels)
        let mut toggles: std::collections::BTreeMap<i64, u32> = b.iter().map(|&e| (e, 1)).collect();
        let mut p = 50i64;
        while p < t {
            *toggles.entry(p).or_insert(0) += 1;
            *toggles.entry(p + 3).or_insert(0) += 1;
            p += 12 + (next() % 20) as i64;
        }
        let bn: Vec<i64> = toggles
            .into_iter()
            .filter(|&(_, k)| k % 2 == 1)
            .map(|(e, _)| e)
            .collect();
        let v = View::new(
            1e6,
            t + 100,
            vec![
                Channel::new("CLK", 0, &clk),
                Channel::new("A", 0, &a),
                Channel::new("B", 0, &bn),
            ],
        )
        .unwrap();
        let cands = crate::candidates(&v);
        let part = cands
            .iter()
            .find(|c| c.protocol == "spi" && c.roles.len() == 2 && c.roles.values().any(|l| l == "A"))
            .expect("the SPI reading of CLK and A");
        assert!(
            cands
                .iter()
                .all(|c| c.protocol != "spi" || !c.roles.values().any(|l| l == "B")),
            "B read as data: the test's line is no line left out"
        );
        assert_eq!(part.evidence["unexplained_line"], json!("B"), "{:?}", part.evidence);
        let rival = cands
            .iter()
            .find(|c| c.protocol == "sync_unknown" && c.roles.values().any(|l| l == "B"))
            .expect("the rival of the part's reading");
        assert!(rival.score > 0.6, "{:?}", rival);
        let claims = crate::analyze(&v, &Value::Null);
        assert!(
            claims.iter().all(|c| c.protocol != "spi" || c.verdict != "confirmed"),
            "{:?}",
            claims
                .iter()
                .map(|c| (&c.protocol, &c.verdict, c.score))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn only_a_reading_that_can_be_claimed_takes_the_rival_away() {
        // the part's reading (CLK and A, B left out) and an SPI reading of all the lines on another clock: scoring
        // next to nothing (a group of every line keeping to a decoy's clock, spivar-36+xtalk:0.3) it explains none of
        // them and the rival stays; over the claim's cost it reads the bus and there is none
        let v = View::new(
            1e6,
            1000,
            vec![
                Channel::new("CLK", 0, &[10, 12]),
                Channel::new("A", 0, &[11]),
                Channel::new("B", 0, &[11]),
            ],
        )
        .unwrap();
        let spi = |roles: &[(&str, &str)], score: f64, evidence: Value| Candidate {
            protocol: "spi".into(),
            roles: roles.iter().map(|&(k, l)| (k.to_string(), l.to_string())).collect(),
            score,
            alt: None,
            params: json!({"sample_edge": "rise"}).as_object().cloned().unwrap(),
            evidence: evidence.as_object().cloned().unwrap(),
            layers: crate::claim::raw("{}".into()),
        };
        let part = spi(
            &[("clk", "CLK"), ("data0", "A")],
            0.96,
            json!({"unexplained": 0.89, "unexplained_line": "B"}),
        );
        let wide = |score: f64| spi(&[("clk", "B"), ("data0", "A"), ("data1", "CLK")], score, json!({}));
        let rivals = partial(&v, &[part.clone(), wide(0.03)]);
        assert_eq!(rivals.len(), 1, "{rivals:?}");
        assert_eq!(rivals[0].protocol, "sync_unknown");
        assert!(partial(&v, &[part, wide(0.9)]).is_empty());
    }

    #[test]
    fn a_window_the_capture_ends_in_is_a_selection_too() {
        // one transfer of 5 bytes selected, then the select made active again and the capture cut after a bit of the
        // next: the select's windows two, no lone window (crop:0:0.25 of synth-mixed-179)
        let (mut clk, mut mosi, mut cs) = (vec![], vec![], vec![]);
        let (mut ld, mut t) = (0u8, 100i64);
        cs.push(t);
        t += 10;
        for b in [0x9fu8, 0x12, 0x34, 0x56, 0x78] {
            for k in 0..8 {
                let x = (b >> (7 - k)) & 1;
                if x != ld {
                    mosi.push(t);
                    ld = x;
                }
                t += 5;
                clk.push(t);
                t += 5;
                clk.push(t);
            }
        }
        t += 10;
        cs.push(t);
        t += 300;
        cs.push(t);
        t += 10;
        clk.push(t + 5);
        clk.push(t + 10);
        let v = View::new(
            1e6,
            t + 20,
            vec![
                Channel::new("SCK", 0, &clk),
                Channel::new("MOSI", 0, &mosi),
                Channel::new("CS", 1, &cs),
            ],
        )
        .unwrap();
        let cands = candidates(&v);
        let with = cands
            .iter()
            .find(|c| c.roles.contains_key("cs"))
            .expect("read with its select");
        assert_eq!(with.evidence["single_window"], json!(1.0), "{:?}", with.evidence);
        let without = cands.iter().find(|c| !c.roles.contains_key("cs"));
        assert!(
            without.is_none_or(|w| w.score <= with.score),
            "{:?} {} {:?}",
            without.map(|w| w.score),
            with.score,
            with.evidence
        );
    }

    #[test]
    fn windows_the_capture_cuts_every_one_are_no_select_seen() {
        // 8 transfers of 2 bytes in two runs, a line low from the capture's start to between the runs and from there
        // again to its end: its two windows frame all the transfers with no selection seen whole (another I2C's SCL,
        // busy in the middle of the capture: mixed-189 + xtalk:0.3:01, rust plan notes §77)
        let (mut clk, mut mosi) = (vec![], vec![]);
        let (mut ld, mut t) = (0u8, 100i64);
        let mut other = vec![];
        for k in 0..8u8 {
            if k == 4 {
                other.push(t);
                t += 400;
                other.push(t);
                t += 100;
            }
            for b in [0x9fu8 ^ k, 0x30 | k] {
                for j in 0..8 {
                    let x = (b >> (7 - j)) & 1;
                    if x != ld {
                        mosi.push(t);
                        ld = x;
                    }
                    t += 5;
                    clk.push(t);
                    t += 5;
                    clk.push(t);
                }
            }
            t += 100;
        }
        let v = View::new(
            1e6,
            t + 100,
            vec![
                Channel::new("SCK", 0, &clk),
                Channel::new("MOSI", 0, &mosi),
                Channel::new("SCL", 0, &other),
            ],
        )
        .unwrap();
        let cands = candidates(&v);
        let with = cands
            .iter()
            .find(|c| c.roles.get("cs").is_some_and(|s| s == "SCL"))
            .expect("read with the line as its select");
        assert_eq!(with.evidence["frames_whole"], json!(0), "{:?}", with.evidence);
        assert_eq!(
            with.evidence["single_window"],
            json!(SINGLE_WINDOW),
            "{:?}",
            with.evidence
        );
        let without = cands
            .iter()
            .find(|c| !c.roles.contains_key("cs"))
            .expect("read without a select");
        assert!(without.score > with.score, "{} {}", without.score, with.score);
        let claims = crate::choose(cands);
        assert!(
            claims
                .iter()
                .all(|c| c.protocol != "spi" || !c.roles.contains_key("cs")),
            "{claims:?}"
        );
    }

    #[test]
    fn a_select_whose_own_windows_hold_the_bursts_is_tight() {
        // four bursts of the clock; a CS low snug round each, and a line low round the first only and then on its own
        // three times (the I2C's slow SDA beside an SPI clock: odslow nack-73, rust plan notes §94)
        let bursts = [(100, 180), (300, 380), (500, 580), (700, 780)];
        let cs = [95i64, 185, 295, 385, 495, 585, 695, 785];
        let sda = [95i64, 185, 1000, 1100, 1200, 1300, 1400, 1500];
        let t = tight_windows(&Channel::new("CS", 1, &cs), 0, &bursts, 5.0);
        assert!((t - 1.0).abs() < 1e-9, "{t}");
        let t = tight_windows(&Channel::new("SDA", 1, &sda), 0, &bursts, 5.0);
        assert!((t - 0.25).abs() < 1e-9, "{t}");
        // (its idle level's windows, the others' transfers between its selections, are none of its own)
        let t = tight_windows(&Channel::new("CS", 1, &cs), 1, &bursts, 5.0);
        assert!(t < SHARED_SNUG, "{t}");
    }
}
