//! I2C on two lines (R2 of bench/notes/2026-11-24-rust-plan.ja.md), after the idea of Python's declared I2C
//! (`decl/i2c.toml`): START / STOP where SDA moves while SCL is high, a bit at each rise of SCL, 9-bit words (8 data bits,
//! MSB first, and the ACK), a frame of 9n or 9n + 1 bits. The evidence is how many frames fit, against chance, with the
//! conditions clear of SCL's edges, SDA moving once or twice a bit, and SCL no faster than I2C allows.

use crate::Candidate;
use crate::kernels::median;
use crate::sampled::Sampled;
use crate::view::{Channel, View};
use serde_json::{Map, Value, json};

pub const CHANCE: f64 = 0.3; // a frame's chance to fit
const ONE_MORE: usize = 3; // frames of one clock more after a NACK, at least, that tell it is the controller's way
const PLAIN: f64 = 0.2; // the share of the frames of the plain length rule beside them ...
const ASKED: usize = 2; // ... or so many of those to the address of (nearly) each of them
pub const ABOVE: f64 = 2.0 / 9.0; // the rule's own chance (9n + 1: 2 in 9): the share fitting counted above it
pub const SOFT: f64 = 0.25; // the side terms weigh this much
pub const MAX_CLOCK_HZ: f64 = 5e6;
pub const FREE_CLOCK: f64 = 0.5; // a free clock's edges inside chance "frames": about half of them (none counts) ...
pub const HELD: f64 = 0.9; // ... a master's clock inside its frames, this share or more (whole)
pub const CLEAR: f64 = 0.15; // a condition this share of the clock's local half from its edges at least is clear
pub const TOLD: f64 = 3.0; // samples: a clear zone this wide at least tells a condition near an edge ...
pub const TOLD_FRAMES: f64 = 8.0; // ... weighing whole over a few frames, less over many (e^-frames/this)

/// P(X >= k) for X ~ Binomial(n, p), summed in logs (thousands of frames underflow the terms themselves).
pub fn tail(n: usize, k: usize, p: f64) -> f64 {
    if k == 0 {
        return 1.0;
    }
    if k > n {
        return 0.0;
    }
    let (lp, lq) = (p.ln(), (1.0 - p).ln());
    // log C(n, k) p^k q^(n - k), then each next term by the ratio
    let mut lt =
        (1..=k).map(|i| ((n - k + i) as f64 / i as f64).ln()).sum::<f64>() + k as f64 * lp + (n - k) as f64 * lq;
    let mut terms = vec![lt];
    for i in k..n {
        lt += ((n - i) as f64 / (i + 1) as f64).ln() + lp - lq;
        terms.push(lt);
    }
    let m = terms.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    (m.exp() * terms.iter().map(|t| (t - m).exp()).sum::<f64>()).min(1.0)
}

struct Frame {
    s: i64,
    e: i64,
    bits: Vec<u8>,
    rises: Vec<i64>, // SCL's rise of each bit
    start_cond: &'static str,
    end_cond: Option<&'static str>,
}

fn soft(x: f64) -> f64 {
    1.0 - SOFT * (1.0 - x.clamp(0.0, 1.0))
}

/// The frames on (scl, sda), and the side measures: (frames, conditions clear of SCL's edges, conditions, SCL lows
/// with at most two SDA changes, SCL lows inside frames, conditions near
/// SCL's edges where the clock's half is wide enough in samples to tell, the conditions themselves - every change of
/// SDA while SCL is high, "S" / "Sr" / "P" and its tick).
type Framed = (Vec<Frame>, usize, usize, usize, usize, usize, Vec<(&'static str, i64)>);
fn frames(scl: &Channel, sda: &Channel) -> Framed {
    let (ce, de) = (scl.edges, sda.edges);
    let (mut i, mut j) = (0usize, 0usize);
    let (mut lc, mut ld) = (scl.initial, sda.initial);
    let mut out: Vec<Frame> = vec![];
    let mut cur: Option<Frame> = None;
    let (mut clear, mut conds, mut quiet, mut lows) = (0usize, 0usize, 0usize, 0usize);
    let mut sda_in_low = 0usize;
    let mut near_told = 0usize;
    let mut events: Vec<(&'static str, i64)> = vec![];
    let near = |t: i64| -> (bool, bool) {
        // nearer one of SCL's edges than CLEAR of the clock's local half, or than a sample (Python's
        // startstop_clearance: a clock of a few samples a period has its conditions a sample from its edges)
        if ce.len() < 4 {
            let k = ce.partition_point(|&x| x < t - 1);
            return (k < ce.len() && ce[k] <= t + 1, false);
        }
        let j = ce.partition_point(|&x| x < t).clamp(1, ce.len() - 1);
        let d = (t - ce[j - 1]).abs().min((ce[j] - t).abs());
        let jj = j.clamp(2, ce.len() - 2);
        let half = (ce[jj] - ce[jj - 1])
            .min(ce[jj + 1] - ce[jj])
            .min(ce[jj - 1] - ce[jj - 2]);
        ((d as f64) < (CLEAR * half as f64).max(1.0), CLEAR * half as f64 >= TOLD)
    };
    while i < ce.len() || j < de.len() {
        // at one tick, SCL's change first: SDA moving as SCL falls is data, not a condition
        let take_scl = j >= de.len() || (i < ce.len() && ce[i] <= de[j]);
        if take_scl {
            let t = ce[i];
            lc ^= 1;
            i += 1;
            if let Some(f) = cur.as_mut() {
                if lc == 1 {
                    f.bits.push(ld); // a bit at each rise
                    f.rises.push(t);
                    lows += 1;
                    if sda_in_low <= 2 {
                        quiet += 1;
                    }
                } else {
                    sda_in_low = 0;
                }
                f.e = t;
            }
        } else {
            let t = de[j];
            ld ^= 1;
            j += 1;
            if lc == 1 {
                // SDA moves while SCL is high: a condition
                conds += 1;
                match near(t) {
                    (false, _) => clear += 1,
                    (true, true) => near_told += 1,
                    _ => {}
                }
                let kind = match (ld, cur.is_some()) {
                    (0, true) => "Sr",
                    (0, false) => "S",
                    _ => "P",
                };
                events.push((kind, t));
                if ld == 0 {
                    let sr = cur.is_some();
                    if let Some(mut f) = cur.take() {
                        f.end_cond = Some("Sr");
                        f.e = t;
                        out.push(f);
                    }
                    cur = Some(Frame {
                        s: t,
                        e: t,
                        bits: vec![],
                        rises: vec![],
                        start_cond: if sr { "Sr" } else { "S" },
                        end_cond: None,
                    });
                    sda_in_low = 0;
                } else if let Some(mut f) = cur.take() {
                    f.end_cond = Some("P");
                    f.e = t;
                    out.push(f);
                }
            } else {
                sda_in_low += 1;
            }
        }
    }
    if let Some(f) = cur.take() {
        out.push(f);
    }
    (out, clear, conds, quiet, lows, near_told, events)
}

pub const BUS_FREE_ALLOW: usize = 2; // SCL's changes after a STOP before the next START, at most (a spike)
/// Whether a line's longest run is at its high level.
fn rests_at_high(c: &Channel, n: i64) -> bool {
    let (_, length, level) = crate::kernels::runs(c, n);
    length
        .iter()
        .zip(&level)
        .max_by_key(|(l, _)| **l)
        .is_some_and(|(_, &v)| v == 1)
}

pub const REST_HIGHS: f64 = 2.0; // SCL's longest high this many times its usual one: the bus at rest, not a bit

/// Whether the two rest high together: SDA high in the middle of SCL's longest high, one far longer than a bit's. A
/// piece of a busy bus that starts inside a transfer rests high for a shorter time than SDA is low for a byte's zeros,
/// neither line high at its longest run (Python's `staged.i2c_rest_together`).
fn rest_together(scl: &Channel, sda: &Channel, n: i64) -> bool {
    let (start, length, level) = crate::kernels::runs(scl, n);
    let mut highs: Vec<i64> = vec![];
    let mut longest = (0i64, 0i64);
    for ((&s, &l), _) in start.iter().zip(&length).zip(&level).filter(|(_, v)| **v == 1) {
        if highs.is_empty() || l > longest.1 {
            longest = (s, l);
        }
        highs.push(l);
    }
    if highs.len() < 4 {
        return false;
    }
    highs.sort_unstable();
    if (longest.1 as f64) < REST_HIGHS * highs[highs.len() / 2] as f64 {
        return false;
    }
    let at = longest.0 + longest.1 / 2;
    sda.initial ^ (sda.edges.partition_point(|&e| e <= at) & 1) as u8 == 1
}

pub const STOPPED_AFTER: usize = 16; // SDA's changes after SCL's last one, for SCL to have stopped part way

/// SDA's changes to where SCL stopped, where it did: SCL silent from some point to the end, longer than ever before in
/// its life, SDA going on (a glitch filter locked up, a wire come off). The bus is read up to there; what SDA does
/// after it, no clock tells.
fn to_the_clock_s_end<'a>(scl: &Channel, sda: &Channel<'a>) -> Option<Channel<'a>> {
    let last = *scl.edges.last()?;
    let quiet = scl.edges.windows(2).map(|w| w[1] - w[0]).max()?;
    let k = sda.edges.partition_point(|&e| e <= last);
    if sda.edges.len() - k < STOPPED_AFTER || sda.edges.last()? - last <= quiet {
        return None;
    }
    // (the STOP that ends the last transfer: SDA's next change where it is low)
    let stop = (sda.initial ^ (k & 1) as u8 == 0) as usize;
    Some(Channel::new(sda.name, sda.initial, &sda.edges[..k + stop]))
}

pub const TRANSFER_CHANGES: usize = 8; // a line of this many changes or fewer may be one transfer's SDA

/// Whether the two lines are one I2C transfer and nothing else: both high at rest, a START, whole bytes with their
/// acknowledges, a STOP, SDA else changing with SCL low only. An address whose ones are together (0x20, 0x3C) changes
/// SDA twice between the two: too few changes to tell how they keep to the clock, but nine clocks between a START and a
/// STOP are no chance (Python's `survey.one_transfer`).
fn one_transfer(scl: &Channel, sda: &Channel) -> bool {
    let (c, d) = (scl.edges, sda.edges);
    if scl.initial != 1 || sda.initial != 1 || !(4..=TRANSFER_CHANGES).contains(&d.len()) || d.len() % 2 == 1 {
        return false;
    }
    // (SCL's rises: a bit's each, and the STOP's)
    if c.len() < 20 || c.len() % 2 == 1 || !(c.len() / 2 - 1).is_multiple_of(9) {
        return false;
    }
    d[0] < c[0]
        && c[c.len() - 1] < d[d.len() - 1]
        && d[1..d.len() - 1]
            .iter()
            .all(|&x| c.partition_point(|&e| e <= x) % 2 == 1)
}

const FEW_FRAMES: usize = 3; // of so many frames ended ...
const STOPPED: f64 = 8.0; // ... a clock this many times its period away inside a byte ...
const STOPPED_CLOCKS: f64 = 18.0; // ... more often than once in so many ...
const STOPPED_KEEPS: f64 = 0.6; // ... leaves this share of the score, each
const EVEN_LOWS: (usize, usize) = (8, 150); // so many clocks: their lows of one length ...
const EVEN: (f64, f64) = (0.35, 0.6); // ... this share of them near their median: none a master's, all one's

pub const STATIC_SHARE: f64 = 0.95; // one value this share of the words at least ...
pub const STATIC_DATA: f64 = 0.1; // ... a line held: the reading keeps this share of its score
const STATIC_FEW: f64 = 0.6; // ... and this, of fewer words, every one so
pub const REST: f64 = 8.0; // half periods: a high run this long is a rest (a bounced clock's runs merge to a few)

/// Whether a clock has a high run of REST times its half period or more (the capture's ends included).
fn rests_high(scl: &Channel, n: i64) -> bool {
    let (_, length, level) = crate::kernels::runs(scl, n);
    if length.len() < 3 {
        return true;
    }
    // (its half period from its longer runs: a bounced clock's median run is a bounce's)
    let med = crate::rebuild::half(scl.edges);
    length
        .iter()
        .zip(&level)
        .any(|(&l, &v)| v == 1 && l as f64 >= REST * med)
}

const WORD_AFTER_WORD: f64 = 0.9; // from one fall of SDA to the next, this share of them 9 clocks: a byte repeated

/// Whether SDA falls once every 9 clocks: one byte (and its ACK) again and again (Python's
/// `declarative.word_after_word`).
fn word_after_word(scl: &Channel, sda: &Channel) -> bool {
    let first = usize::from(sda.initial == 0);
    let falls: Vec<i64> = sda.edges.iter().skip(first).step_by(2).copied().collect();
    let clocks = |t: i64| {
        let k = scl.edges.partition_point(|&x| x <= t);
        (k + usize::from(scl.initial == 0)) / 2
    };
    let nine = falls.windows(2).filter(|w| clocks(w[1]) - clocks(w[0]) == 9).count();
    falls.len() >= 4 && nine as f64 >= WORD_AFTER_WORD * (falls.len() - 1) as f64
}

pub const TOGETHER: usize = 2; // SDA's changes in the very sample SCL changes, this many or more: a view for them
pub const TOGETHER_REST: f64 = 3.0; // an SCL high this many times the runs beside it is a rest: a STOP or a START there

/// SDA with its changes in the very sample SCL rises put a sample earlier (Python's `staged.i2c_together_view`): a
/// capture of a few samples a clock shows SDA set up under a sample before the rise as moving with it, and read in
/// the other order each is a START or a STOP that is not there. Not a rise of SDA the clock then rests high after: a
/// STOP. And a fall of SDA with the fall of SCL that ends such a rest is the START before it. None where fewer than
/// TOGETHER are.
fn together_view(scl: &Channel, sda: &Channel) -> Option<(i64, Vec<i64>, Vec<i64>)> {
    let rise = usize::from(scl.initial == 1);
    // (from the change before change i to it: the capture's start counts as a rest, its end too)
    let run = |i: usize| match i {
        0 => i64::MAX,
        i if i < scl.edges.len() => scl.edges[i] - scl.edges[i - 1],
        _ => i64::MAX,
    };
    let rests = |high: usize, a: usize, b: usize| run(high) as f64 > TOGETHER_REST * run(a).min(run(b)) as f64;
    let mut out = sda.edges.to_vec();
    let mut moved = 0;
    for (j, &t) in sda.edges.iter().enumerate() {
        let Ok(i) = scl.edges.binary_search(&t) else { continue };
        let up = sda.initial ^ (((j + 1) & 1) as u8) == 1;
        let before = if i % 2 == rise {
            // (the high after it, beside the low and the high before)
            !up || !rests(i + 1, i, i.saturating_sub(1))
        } else {
            // (the high before it, beside the low and the high after)
            !up && rests(i, i + 1, i + 2)
        };
        if before && (j == 0 || out[j - 1] < t - 1) {
            out[j] = t - 1;
            moved += 1;
        }
    }
    (moved >= TOGETHER).then(|| (0, scl.edges.to_vec(), out))
}

pub const SCL_WAIT: f64 = 4.0; // an SCL low longer than this many times the frame's median low is a wait

/// A frame's rises as Python's frames hold their times (`fr.source.t[a:b]`): every rise, the extra clock before a STOP
/// or a repeated START too (its words leave it out, its times do not).
fn sampled(f: &Frame) -> &[i64] {
    &f.rises
}

/// (the median SCL low, the lows longer than SCL_WAIT times it) inside a frame's sampling rises `t` (Python's
/// `typed._scl_waits`): each (the word it comes after, -1 inside the first; its bit in the next word, 0 between
/// words; its ticks; its start). A target holding SCL (a stretch) and a controller pausing look alike: not named.
#[allow(clippy::type_complexity)]
fn scl_waits(scl: &Channel, t: &[i64]) -> (Option<f64>, Vec<(i64, usize, i64, i64)>) {
    if t.len() < 2 {
        return (None, vec![]);
    }
    let e = scl.edges;
    let (a, b) = (
        e.partition_point(|&x| x <= t[0]),
        e.partition_point(|&x| x < t[t.len() - 1]),
    );
    // SCL's falls strictly inside, each with the edge after it
    let lows: Vec<(i64, i64)> = (a..b)
        .filter(|&q| scl.initial ^ (((q + 1) & 1) as u8) == 0)
        .map(|q| (e[q], e[(q + 1).min(e.len() - 1)] - e[q]))
        .collect();
    if lows.is_empty() {
        return (None, vec![]);
    }
    let med = median(&lows.iter().map(|&(_, n)| n as f64).collect::<Vec<_>>());
    let waits = lows
        .iter()
        .filter(|&&(_, n)| n as f64 > SCL_WAIT * med)
        .map(|&(s, n)| {
            let k = t.partition_point(|&x| x < s); // the sampling rises before it
            (k as i64 / 9 - 1, k % 9, n, s)
        })
        .collect();
    (Some(med), waits)
}

/// A frame a clock short (9n bits, one short of the 9n + 1 its STOP or repeated START makes) with an SCL wait in it
/// (Python's `typed._lost_in_wait`): a controller that gave up waiting for a target stretching the clock clocks on
/// while SCL is held, that clock not on the lines and where in the wait not seen, so from the word the first wait
/// falls in (or before) the two count the bits apart. -> (that word, the wait's start), or None.
fn lost_in_wait(scl: &Channel, f: &Frame) -> Option<(usize, i64)> {
    if f.end_cond.is_none() || f.bits.is_empty() || !f.bits.len().is_multiple_of(9) || f.rises.len() < 2 {
        return None;
    }
    let (_, waits) = scl_waits(scl, sampled(f));
    let &(after, _, _, s) = waits.first()?;
    Some(((after + 1) as usize, s))
}

pub const CUT_HALVES: f64 = 4.0; // half periods of SCL: a START never closed this near the capture's end, a transfer cut
pub const CLOCK_SHARE: f64 = 0.5; // of SCL's median high and low in its frames: a rise between ones this long, a clock's

/// Of the bus's clock, the share its frames explain (`bit_coverage`, Python's `declarative.startstop_coverage`): of
/// SCL's rises after a low and before a high of CLOCK_SHARE of their medians inside the frames or longer (a clock's: a
/// spike or a crosstalk pulse makes a short one), those from the condition opening a frame to the one closing it, of
/// the frames a STOP or a repeated START closed holding a clock (those `frames` counts), over those from the first
/// condition (`first`) on (before it: a transfer the capture starts in). A START never closed is a transfer the
/// capture ends in where SCL runs to within CUT_HALVES of its half periods (Python's `typed.CUT_HALVES`, the half
/// period half the median between its rises) of the end: its rises left out, as `frames` leaves it out; else (the
/// clock gone quiet long before the end) its rises are in no frame. A clean bus clocks inside its frames only; a
/// capture that lost most of its conditions (a probe's glitch filter locked) frames a few of its transfers and clocks
/// the rest outside any frame, unread, though every frame it cut fits. None: no clock in a frame.
fn coverage(view: &View, scl: &Channel, frs: &[Frame], first: Option<i64>) -> Option<f64> {
    let first = first?;
    let spans: Vec<(i64, i64)> = frs
        .iter()
        .filter(|f| f.end_cond.is_some() && !f.rises.is_empty())
        .map(|f| (f.s, f.e))
        .collect();
    let e = scl.edges;
    // each rise: its tick, the high after it and the low before it (none before: as long as can be)
    let rises: Vec<(i64, f64, f64)> = (0..e.len())
        .filter(|&q| scl.initial ^ (((q + 1) & 1) as u8) == 1)
        .map(|q| {
            let high = e.get(q + 1).copied().unwrap_or(view.n_samples) - e[q];
            let low = if q > 0 {
                (e[q] - e[q - 1]) as f64
            } else {
                i64::MAX as f64
            };
            (e[q], high as f64, low)
        })
        .collect();
    let inside: Vec<bool> = rises
        .iter()
        .map(|&(t, ..)| {
            // (the last span starting at or before it: frames follow one another, a repeated START's ending where
            // the next starts)
            let k = spans.partition_point(|&(s, _)| s <= t);
            k > 0 && t <= spans[k - 1].1
        })
        .collect();
    let of = |f: fn(&(i64, f64, f64)) -> f64| -> Vec<f64> {
        rises
            .iter()
            .zip(&inside)
            .filter(|(_, i)| **i)
            .map(|(r, _)| f(r))
            .collect()
    };
    let (highs, lows) = (of(|r| r.1), of(|r| r.2));
    if highs.is_empty() {
        return None;
    }
    let (mh, ml) = (CLOCK_SHARE * median(&highs), CLOCK_SHARE * median(&lows));
    let hi = match frs.last() {
        Some(f) if f.end_cond.is_none() => {
            let near = if rises.len() > 1 {
                let d: Vec<f64> = rises.windows(2).map(|w| (w[1].0 - w[0].0) as f64).collect();
                CUT_HALVES * median(&d) / 2.0
            } else {
                0.0
            };
            let last = f.s.max(e.last().copied().unwrap_or(0));
            if ((view.n_samples - last) as f64) <= near {
                f.s
            } else {
                i64::MAX
            }
        }
        _ => i64::MAX,
    };
    let (mut all, mut held) = (0usize, 0usize);
    for (&(t, high, low), &i) in rises.iter().zip(&inside) {
        if t < first || t >= hi || high < mh || low < ml {
            continue;
        }
        all += 1;
        held += i as usize;
    }
    if all == 0 {
        return None;
    }
    Some(held as f64 / all as f64)
}

fn fits(n: usize) -> bool {
    n >= 9 && (n.is_multiple_of(9) || n % 9 == 1)
}

/// How many of the frames are of the length rule: 9n or 9n + 1 clocks, or one more after a NACK, where the bus has it
/// after each NACK it has it after at all (a controller that clocks once more before the STOP: an EEPROM asked again
/// and again while it writes). Told of `ONE_MORE` such frames, and of a bus that `PLAIN` of the frames tell without, or
/// `ASKED` to the address asked so.
fn fitting(frames: &[&&Frame]) -> usize {
    let plain = frames.iter().filter(|f| fits(f.bits.len())).count();
    let more: Vec<bool> = (frames.iter())
        .filter(|f| f.bits.len() > 9 && f.bits.len() % 9 == 2)
        .map(|f| f.bits[f.bits.len() - 3] == 1)
        .collect();
    let nacked = more.iter().filter(|x| **x).count();
    if nacked < ONE_MORE || 10 * nacked < 9 * more.len() {
        return plain;
    }
    // (an EEPROM is asked for as long as it writes: many times for each write)
    let asked = |long: bool| {
        let of = move |f: &&&&Frame| {
            if long {
                f.bits.len() % 9 == 2
            } else {
                fits(f.bits.len())
            }
        };
        (frames.iter().filter(of))
            .filter(|f| f.bits.len() >= 9)
            .map(|f| &f.bits[..7])
    };
    let to = |address: &[u8]| asked(false).filter(|a| *a == address).count() >= ASKED;
    let same = asked(true).filter(|a| to(a)).count();
    let told = plain as f64 >= PLAIN * frames.len() as f64 || 10 * same >= 9 * more.len();
    plain + if told { nacked } else { 0 }
}

/// The I2C reading of (scl, sda), or None where nothing frames.
pub fn read(view: &View, scl: &Channel, sda: &Channel) -> Option<Candidate> {
    read_restored(view, scl, sda, &[], false)
}

/// The I2C reading of (scl, sda) where the clocks at `restored` were put back (`i2cin::input`): each transaction
/// holding one tells it (`restored`, as Python's `_adapt_i2c`).
fn read_restored(view: &View, scl: &Channel, sda: &Channel, restored: &[i64], ten: bool) -> Option<Candidate> {
    let (frs, clear, conds, quiet, lows, near_told, events) = frames(scl, sda);
    let cov = coverage(view, scl, &frs, events.first().map(|&(_, t)| t));
    read_frames(
        view,
        scl,
        sda,
        frs,
        (clear, conds, quiet, lows, near_told),
        restored,
        cov,
        ten,
    )
}

/// Transactions read with 10-bit addresses (`claim::i2c_ten_bit`, as the hints' `addr_bits` 10 has them written).
fn ten_bit(txs: &[Value]) -> Vec<Value> {
    let lay = crate::claim::raw(serde_json::to_string(&json!({ "transactions": txs })).unwrap());
    let v: Value = serde_json::from_str(crate::claim::i2c_ten_bit(&lay).get()).unwrap_or_default();
    v["transactions"].as_array().cloned().unwrap_or_default()
}

/// The bits a reading of (scl, sda) sampled, its lines settled by `deglitch` (framed again: for the reading kept
/// only).
fn bits_of(scl: &Channel, sda: &Channel, deglitch: i64) -> Sampled {
    let (frs, .., events) = frames(scl, sda);
    let mut s = sampled_bits(scl, sda, &frs, events);
    s.deglitch = deglitch;
    s
}

/// The bits the reading sampled (Python's `bits`, `frames`, `conditions` and `words` of 9 bits): SCL's every rise,
/// SDA's level there (as `frames` reads it: SDA changing at a rise's own tick, after it), the frames' rises.
fn sampled_bits(scl: &Channel, sda: &Channel, frs: &[Frame], events: Vec<(&'static str, i64)>) -> Sampled {
    let t = crate::sync::edges_to(scl, 1);
    let mut j = 0usize;
    let values: Vec<u8> = t
        .iter()
        .map(|&x| {
            while j < sda.edges.len() && sda.edges[j] < x {
                j += 1;
            }
            sda.initial ^ (j as u8 & 1)
        })
        .collect();
    let frames = frs
        .iter()
        .filter_map(|f| {
            let ts = sampled(f);
            let r0 = *ts.first()?;
            let a = t.partition_point(|&x| x < r0);
            Some((a, a + ts.len()))
        })
        .collect();
    Sampled {
        clock: scl.name.to_string(),
        data: vec![sda.name.to_string()],
        sample_edge: "rise",
        deglitch: 0,
        t,
        values: vec![values],
        frames,
        skip: 0,
        conditions: events,
        word: 9,
    }
}

/// The I2C reading of (scl, sda) from its frames and side measures (`frames`).
#[allow(clippy::too_many_arguments)]
fn read_frames(
    view: &View,
    scl: &Channel,
    sda: &Channel,
    frs: Vec<Frame>,
    (clear, conds, quiet, lows, near_told): (usize, usize, usize, usize, usize),
    restored: &[i64],
    coverage: Option<f64>,
    ten: bool,
) -> Option<Candidate> {
    let used: Vec<&Frame> = frs.iter().collect();
    if used.iter().all(|f| f.bits.is_empty()) {
        return None;
    }
    // the frames counted, as Python's declared I2C counts them (`decl/i2c.toml`, `count = "binomial"`): those ended
    // (a transfer the capture ends in is no evidence of a length) holding a bit at least (a START and a STOP with no
    // clock between is no frame of any length)
    let ended: Vec<&&Frame> = used
        .iter()
        .filter(|f| f.end_cond.is_some() && !f.bits.is_empty())
        .collect();
    let n = ended.len();
    let k = fitting(&ended);
    // the share fitting above the rule's own chance (ABOVE), times how unlikely that many fit by chance (Python's
    // `frame_score`: a few frames short of the rule tell a reading from a better one however many fit)
    // (no frame fitting: a reading of no weight, kept for what reads a named bus whatever its score - a decode
    // spec's, its lines told stopped or oscillating)
    let fit = if k == 0 {
        0.0
    } else {
        ((k as f64 / n as f64 - ABOVE) / (1.0 - ABOVE)).max(0.0) * (1.0 - tail(n, k, CHANCE))
    };
    // SCL's rate inside the frames
    let (mut per, mut lows_of): (Vec<f64>, Vec<Vec<f64>>) = (vec![], vec![]);
    for f in &used {
        let a = scl.edges.partition_point(|&x| x < f.s);
        let b = scl.edges.partition_point(|&x| x <= f.e);
        let rises: Vec<i64> = scl.edges[a..b]
            .iter()
            .enumerate()
            .filter(|&(q, _)| scl.initial ^ (((a + q + 1) & 1) as u8) == 1)
            .map(|(_, &x)| x)
            .collect();
        per.extend(rises.windows(2).map(|w| (w[1] - w[0]) as f64));
        let low = (a + 1..b).filter(|&q| scl.initial ^ (((q + 1) & 1) as u8) == 1);
        lows_of.push(low.map(|q| (scl.edges[q] - scl.edges[q - 1]) as f64).collect());
    }
    let hz = if per.is_empty() { 0.0 } else { view.rate / median(&per) };
    // (no I2C runs this fast: no weight, the reading kept as above)
    let fit = if hz > MAX_CLOCK_HZ * 1.2 { 0.0 } else { fit };
    let clearance = if conds > 0 { clear as f64 / conds as f64 } else { 0.0 };
    let once = if lows > 0 { quiet as f64 / lows as f64 } else { 0.0 };
    // the transactions
    let mut txs = vec![];
    for f in &frs {
        let lost = lost_in_wait(scl, f);
        // (cut at a clock lost in a wait: the words from there not read)
        let words = lost.map_or(f.bits.len() / 9, |(k, _)| k);
        let bytes: Vec<u8> = (0..words)
            .map(|w| f.bits[w * 9..w * 9 + 8].iter().fold(0u8, |a, &b| (a << 1) | b))
            .collect();
        let acks: Vec<bool> = (0..words).map(|w| f.bits[w * 9 + 8] == 0).collect();
        // (as Python's: a closed frame without a whole word is no transaction; its times the first and the last
        // rise of SCL in it, the extra clock before a STOP too - the conditions a clock and less around them)
        // (nor one the capture ends in before a clock: Python's frames end at its last sampling rise, and a START
        // with none after it is none)
        if (words == 0 && f.end_cond.is_some() && lost.is_none()) || f.rises.is_empty() {
            continue;
        }
        let ts = sampled(f);
        let (s, e) = (ts.first().copied().unwrap_or(f.s), ts.last().copied().unwrap_or(f.e));
        let mut t = Map::new();
        t.insert("s".into(), json!(s));
        t.insert("e".into(), json!(e));
        if let Some(&b0) = bytes.first() {
            t.insert("addr".into(), json!(b0 >> 1));
            t.insert("rw".into(), json!(if b0 & 1 == 1 { "read" } else { "write" }));
            t.insert("addr_ack".into(), json!(acks[0]));
            let rest: String = bytes[1..].iter().map(|b| format!("{b:02x}")).collect();
            t.insert("bytes".into(), json!(rest));
            t.insert("acks".into(), json!(acks[1..]));
        } else {
            t.insert("addr".into(), Value::Null);
            t.insert("rw".into(), Value::Null);
            t.insert("addr_ack".into(), json!(false));
            t.insert("bytes".into(), json!(""));
            t.insert("acks".into(), json!([]));
        }
        t.insert("start_cond".into(), json!(f.start_cond));
        t.insert("end_cond".into(), f.end_cond.map_or(Value::Null, |c| json!(c)));
        if f.end_cond.is_none() || lost.is_some() {
            // (a transfer the capture ends in: its bits after the last whole word, as they came; or those from the
            // word a clock was lost in a wait before)
            t.insert("complete".into(), json!(false));
            t.insert("pending_bits".into(), json!(f.bits[words * 9..]));
        }
        if let Some((_, s)) = lost {
            t.insert("clock_lost".into(), json!(s));
        }
        let (med, waits) = scl_waits(scl, ts);
        t.insert("scl_low_ticks".into(), med.map_or(Value::Null, |m| json!(m)));
        t.insert(
            "scl_waits".into(),
            json!(
                waits
                    .iter()
                    .map(|&(after, bit, ticks, s)| json!({"after_word": after, "bit": bit, "ticks": ticks, "s": s}))
                    .collect::<Vec<_>>()
            ),
        );
        // (a clock restored inside it, from its first rise to its last: Python's `_adapt_i2c`)
        let back: Vec<i64> = restored.iter().copied().filter(|&at| s <= at && at <= e).collect();
        if !back.is_empty() {
            t.insert("restored".into(), json!(back));
        }
        txs.push(Value::Object(t));
    }
    // SCL rests high between a STOP and the next START (a master clocks only its transfers): a clock that never rests
    // high (no high run of REST of its median run, the capture's ends included) and runs on between the "frames" is
    // a free clock, its conditions another line's chance changes while it is high (a bounced bus's SDA ending frames
    // early leaves its clock outside them too, but it rests)
    let inside: usize = frs
        .iter()
        .map(|f| scl.edges.partition_point(|&x| x <= f.e) - scl.edges.partition_point(|&x| x < f.s))
        .sum();
    let held = inside as f64 / scl.edges.len().max(1) as f64;
    let rests = if rests_high(scl, view.n_samples) {
        1.0
    } else {
        ((held - FREE_CLOCK) / (HELD - FREE_CLOCK)).clamp(0.0, 1.0)
    };
    // the bus free between a STOP and the next START (Python's bus_free): of the STOPs, the share after which SCL
    // stays still (BUS_FREE_ALLOW changes at most: a spike) until the next START; a clock going on after them is
    // no master's (a free clock, or clocks with SDA high: no START, nothing to read)
    let stops: Vec<(i64, i64)> = frs
        .iter()
        .enumerate()
        .filter(|(_, f)| f.end_cond == Some("P"))
        .map(|(i, f)| (f.e, frs.get(i + 1).map_or(view.n_samples, |g| g.s)))
        // (a STOP the bus stays free after: SDA high until the next START - a bounce of SDA while SCL is high is a
        // "STOP" SDA leaves at once, no bus going free)
        .filter(|&(a, b)| sda.edges.partition_point(|&x| x < b) == sda.edges.partition_point(|&x| x <= a))
        .collect();
    let free = if stops.is_empty() {
        1.0
    } else {
        stops
            .iter()
            .filter(|&&(a, b)| {
                scl.edges.partition_point(|&x| x < b) - scl.edges.partition_point(|&x| x <= a) <= BUS_FREE_ALLOW
            })
            .count() as f64
            / stops.len() as f64
    };
    // the words of one value, a line held low or high - the 9 bits with the ACK all 0s (0x000) or all 1s (0x1FF) -
    // STATIC_SHARE of 4 or more words of the ended frames (Python's static_data on the declared I2C's 9-bit words): a
    // data line held while a clock runs reads nothing. (Python counts 0x0FF too, the 8-bit words' all 1s: for I2C an
    // address 0x3F read unanswered, a bus as any other - bench/notes/2026-11-24-rust-plan.ja.md §57)
    let stat = {
        let words: Vec<u16> = frs
            .iter()
            .filter(|f| f.end_cond.is_some())
            .flat_map(|f| {
                f.bits
                    .as_chunks::<9>()
                    .0
                    .iter()
                    .map(|w| w.iter().fold(0u16, |a, &b| (a << 1) | b as u16))
            })
            .collect();
        let mut c = std::collections::HashMap::new();
        for &v in &words {
            *c.entry(v).or_insert(0usize) += 1;
        }
        match c.iter().max_by_key(|(_, n)| **n) {
            Some((&v, &n))
                if words.len() >= 4 && n as f64 >= STATIC_SHARE * words.len() as f64 && (v == 0 || v == 0x1FF) =>
            {
                STATIC_DATA
            }
            // (a word or two of a line held: little told)
            Some((&v, &n)) if n == words.len() && (v == 0 || v == 0x1FF) => STATIC_FEW,
            _ => 1.0,
        }
    };
    // (a condition near SCL's edges where the clock's half is many samples wide - the clear zone told - is no
    // condition's: those weigh whole, the rest softly, a capture's few samples a half putting true ones by an edge)
    let clear_term = if conds > 0 {
        let told = near_told as f64 / conds as f64;
        (1.0 - (-(frs.len() as f64) / TOLD_FRAMES).exp() * told) * soft((clear + near_told) as f64 / conds as f64)
    } else {
        soft(clearance)
    };
    // (words of one value weigh nothing less unless that value is a line held - all 0s or all 1s, `stat`: an address
    // probed again and again, unanswered, or a register polled, is read, as Python's, whose I2C has no `degenerate`)
    // and SDA no clock divided (its runs of one length for each level, a bit SCL's period inside the frames: Python's
    // declarative term `divided`, kernels::divided, rust plan notes §80)
    // (one byte read again and again runs so too, each run of SDA's a word long: no counter divides a clock by 9)
    let divided = if per.is_empty() || word_after_word(scl, sda) {
        1.0
    } else {
        crate::kernels::divided(sda.edges, median(&per), view.channel(sda.name).map(|c| c.edges))
    };
    // a master's lows are of one length in a frame but where someone waits: a few clocks whose lows are of any length
    // (two buttons' bounces) are no master's (many clocks have the count of their frames for them)
    let clocks: usize = lows_of.iter().map(|l| l.len()).sum();
    let even = if (EVEN_LOWS.0..EVEN_LOWS.1).contains(&clocks) {
        let near = |l: &Vec<f64>| {
            let m = if l.is_empty() { 0.0 } else { median(l) };
            l.iter().filter(|&&x| x <= 1.5 * m + 1.0 && x >= m / 1.5 - 1.0).count()
        };
        let share = lows_of.iter().map(near).sum::<usize>() as f64 / clocks as f64;
        ((share - EVEN.0) / (EVEN.1 - EVEN.0)).clamp(0.0, 1.0)
    } else {
        1.0
    };
    // a clock stopped for long inside a byte, where neither a target nor a master's next byte is waited for: of a
    // frame or two, the more often the less a bus's
    let stopped = if n <= FEW_FRAMES {
        let inside = |f: &&Frame| {
            let gaps: Vec<f64> = f.rises.windows(2).map(|w| (w[1] - w[0]) as f64).collect();
            let long = if gaps.is_empty() { 0.0 } else { STOPPED * median(&gaps) };
            (gaps.iter().enumerate())
                .filter(|&(k, &g)| k % 9 < 7 && g > long)
                .count()
        };
        used.iter().map(inside).sum::<usize>()
    } else {
        0
    };
    let mut score = fit * clear_term * soft(once) * stat * rests * free * divided * even;
    score *= STOPPED_KEEPS.powf((stopped as f64 - clocks as f64 / STOPPED_CLOCKS).max(0.0));
    // few addresses, repeatedly, acknowledged at least sometimes: a real bus's (Python's staged.i2c_addresses), its
    // support raising the score. A bus the hints say addresses with 10 bits counts its targets so (`ten_bit`: a
    // target's two address bytes one address, not the 11110xx0 every 10-bit target shares; Python's the same)
    let tens = if ten { ten_bit(&txs) } else { vec![] };
    let addrs: Vec<(i64, bool)> = (if ten { &tens } else { &txs })
        .iter()
        .filter_map(|t| Some((t["addr"].as_i64()?, t["addr_ack"].as_bool().unwrap_or(false))))
        .collect();
    let mut addresses = None;
    if addrs.len() >= 3 {
        let mut cnt = std::collections::HashMap::new();
        for &(a, _) in &addrs {
            *cnt.entry(a).or_insert(0usize) += 1;
        }
        let mut c: Vec<usize> = cnt.into_values().collect();
        c.sort_unstable_by(|a, b| b.cmp(a));
        let top2 = c.iter().take(2).sum::<usize>() as f64 / addrs.len() as f64;
        let acked = addrs.iter().any(|&(_, k)| k);
        let d = top2 * (1.0 - 0.5f64.powf(addrs.len() as f64 / 3.0)) * if acked { 1.0 } else { 0.3 };
        score += 0.5 * (1.0 - score) * d * score;
        addresses = Some(d);
    }
    let mut evidence = Map::new();
    for (k_, x) in [
        ("fit", fit),
        ("clearance", clearance),
        ("data_once_a_bit", once),
        ("scl_hz", hz),
        ("clock_in_frames", held),
        ("bus_free", free),
        ("static_data", stat),
    ] {
        evidence.insert(k_.into(), json!(x));
    }
    if stopped > 0 {
        evidence.insert("stopped_in_bytes".into(), json!(stopped));
    }
    if even < 1.0 {
        evidence.insert("even_lows".into(), json!(even));
    }
    if divided < 1.0 {
        evidence.insert("divided".into(), json!(divided));
    }
    evidence.insert("frames".into(), json!(n));
    evidence.insert("frames_fit".into(), json!(k));
    if let Some(c) = coverage {
        evidence.insert("bit_coverage".into(), json!(c));
    }
    if let Some(d) = addresses {
        evidence.insert("addresses".into(), json!((d * 1e4).round() / 1e4));
    }
    let layers = crate::claim::raw(serde_json::to_string(&json!({ "transactions": txs })).unwrap());
    Some(Candidate {
        protocol: "i2c".into(),
        roles: [
            ("scl".to_string(), scl.name.to_string()),
            ("sda".to_string(), sda.name.to_string()),
        ]
        .into(),
        score,
        alt: None,
        params: Map::new(),
        evidence,
        layers,
    })
}

pub const GLITCH_SHARE: f64 = 0.6; // a clock's runs this short a share or less: views with them taken out ...
pub const GLITCH_SHARE_CLEANED: f64 = 0.9; // ... where its typical run is its cleaned one's (crosstalk from a fast clock)
pub const CLEAN_NOISE_SHARE: f64 = 0.3; // a clock's runs this share a noise's: its typical run from it cleaned
pub const SPIKE_PERIOD: f64 = 4.0; // samples: a clock's period this long or more has halves of two samples

/// The views a pair is read on besides its input view (Python's `staged.glitch_views` for a group of SCL and SDA):
/// the lines as they are, and where SCL shows short pulses, rare beside its own runs (or, its runs clean, SDA does:
/// crosstalk onto it), the two with pulses of 2, 3 and 5 samples and of a width from the pulses seen taken out - none
/// over half the clock's typical run, and each only where the clock around is slow enough for it (`slowat::slow_at`:
/// a capture whose clock changes speed keeps its fast clock's runs of a few samples, which a width over the whole
/// capture took out with the clock, reading the slow part alone as whole, bench/notes/2026-11-24-rust-plan.ja.md
/// §63); a clock too fast for those but with halves of two samples, its lines with pulses of a sample taken out.
/// Each (k, scl's edges, sda's edges), those that change nothing left out.
fn views(scl: &Channel, sda: &Channel) -> Vec<(i64, Vec<i64>, Vec<i64>)> {
    use crate::kernels::{deglitch, deglitch_allow, median, quantile, shortest_first_middle};
    use crate::slowat::{BOUNCE_TICKS, Clock, noise_runs, own_short_runs, rises, slow_at};
    let mut out = vec![(0, scl.edges.to_vec(), sda.edges.to_vec())];
    let inner: Vec<f64> = scl.edges.windows(2).map(|w| (w[1] - w[0]) as f64).collect();
    if inner.len() < 16 {
        return out;
    }
    // the clock's typical run, or its runs' with its pulses under BOUNCE_TICKS taken out where those are left in
    // number (a bounce makes two short runs: with bounces at half the edges most runs are a bounce's)
    let n = inner.len() as f64;
    let raw_med = median(&inner);
    let mut med = raw_med;
    let clean: Vec<f64> = deglitch(scl.edges, BOUNCE_TICKS)
        .windows(2)
        .map(|w| (w[1] - w[0]) as f64)
        .collect();
    let c = clean.len() as f64;
    let noisy = *noise_runs(scl.edges, BOUNCE_TICKS).last().unwrap_or(&0) as f64 >= CLEAN_NOISE_SHARE * n;
    if clean.len() >= 16 && (c >= 0.25 * n || (clean.len() >= 64 && (c >= 0.1 * n || noisy))) {
        med = med.max(median(&clean));
    }
    let share_max = if med > raw_med {
        GLITCH_SHARE_CLEANED
    } else {
        GLITCH_SHARE
    };
    let lim = 1f64.max(0.25 * med);
    let short_n = inner.iter().filter(|&&r| r <= lim).count();
    let short_share = short_n as f64 / n;
    let mut seen: Vec<f64> = inner.iter().copied().filter(|&r| r <= lim).collect();
    if short_n == 0 && sda.edges.len() > 2 {
        let r: Vec<f64> = sda.edges.windows(2).map(|w| (w[1] - w[0]) as f64).collect();
        let s: Vec<f64> = r.iter().copied().filter(|&x| x <= lim).collect();
        let share = s.len() as f64 / r.len() as f64;
        if share > 0.0 && share < GLITCH_SHARE {
            seen.extend(s);
        }
    }
    if med >= 3.0 && !seen.is_empty() && short_share < share_max {
        seen.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let k_rel = 2f64.max((0.3 * med).min(quantile(&seen, 0.95) + 1.0)) as i64;
        let mut ks = vec![2, 3, 5, k_rel];
        ks.sort_unstable();
        ks.dedup();
        let clock = Clock::new(scl.edges, scl.initial);
        for k in ks {
            if k as f64 > 0.5 * med {
                continue;
            }
            let r = rises(&deglitch(scl.edges, k), scl.initial);
            let a = deglitch_allow(scl.edges, k, Some(&slow_at(scl.edges, k, &r, &clock)));
            let b = deglitch_allow(sda.edges, k, Some(&slow_at(sda.edges, k, &r, &clock)));
            if out.iter().any(|(_, x, y)| *x == a && *y == b) {
                continue;
            }
            out.push((k, a, b));
        }
    }
    if 2.0 * med >= SPIKE_PERIOD && 2.0 > 0.5 * med && short_share < share_max {
        // (the clock's own runs of a sample kept as they are, SDA still cleaned)
        let a = if own_short_runs(scl.edges) {
            scl.edges.to_vec()
        } else {
            shortest_first_middle(scl.edges, 2, true)
        };
        let b = shortest_first_middle(sda.edges, 2, false);
        if a.len() != scl.edges.len() || b.len() != sda.edges.len() {
            out.push((2, a, b));
        }
    }
    out
}

pub const REBUILD_BELOW: f64 = 0.85; // a pair read under this on the width views: read on SCL rebuilt too
pub const SETTLE: i64 = 7; // ticks: a change's bounces within this of it (`kernels::settled`)
pub const SETTLE_PERIODS: f64 = 2.0; // the clock around this many times SETTLE a period or more: bounces merged there

/// The pair with each change's bounces within SETTLE ticks of its first change taken as one (`kernels::settled`),
/// where the clock around is slow enough (its period SETTLE_PERIODS times SETTLE: its half longer than the window)
/// and SCL's half overall is longer than SETTLE: a fast bus whose bounces ring on near its next change, which no
/// width tells from its own runs (Python's `staged.i2c_settled_view`). None where it changes nothing.
fn settled_view(scl: &Channel, sda: &Channel) -> Option<(i64, Vec<i64>, Vec<i64>)> {
    use crate::kernels::{deglitch, settled_allow};
    use crate::slowat::{Clock, rises, slow_at_periods};
    if scl.edges.len() < 17 || crate::rebuild::half(scl.edges) <= SETTLE as f64 {
        return None;
    }
    let clock = Clock::new(scl.edges, scl.initial);
    let r = rises(&deglitch(scl.edges, SETTLE), scl.initial);
    let allow = |e: &[i64]| slow_at_periods(e, SETTLE, &r, &clock, SETTLE_PERIODS);
    let a = settled_allow(scl.edges, SETTLE, Some(&allow(scl.edges)));
    let b = settled_allow(sda.edges, SETTLE, Some(&allow(sda.edges)));
    (a != scl.edges || b != sda.edges).then_some((SETTLE, a, b))
}

/// The I2C readings of a part: every two lines both idling high, SCL changing no less than half as often as SDA (a
/// clock stopped part way: a glitch filter locked) and SDA keeping to it as data (`sync::pair_data_better`, as
/// Python's survey groups the lines), each read on its views, the best kept.
pub fn candidates(view: &View) -> Vec<Candidate> {
    candidates_named(view, &[], &Default::default(), &Default::default())
}

/// As `candidates`, the (SCL, SDA) pairs `named` as I2C buses (a decode spec's) read whether or not SDA keeps to SCL
/// (Python's `staged._hinted_groups`: a bus a hint names whole is tried though the survey did not group it).
/// `freq`: SCL's rate the hints give a bus (by either line, Python's `freq_hz`): how far a slow edge's crossings may
/// spread in the input view (`i2cin::input`). `ten_bit`: the lines of a bus the hints say addresses with 10 bits (its
/// address term counts its targets so).
pub fn candidates_named(
    view: &View,
    named: &[(String, String)],
    freq: &std::collections::BTreeMap<String, f64>,
    ten_bit: &std::collections::BTreeSet<String>,
) -> Vec<Candidate> {
    let mut out = vec![];
    let act: Vec<&Channel> = view.channels.iter().filter(|c| c.edges.len() >= 4).collect();
    // each line as it settles (pulses under 4 samples out: spikes, crosstalk) and its idle level, for the pairing
    let settled: Vec<(usize, u8)> = act
        .iter()
        .map(|c| {
            (
                crate::kernels::deglitch(c.edges, 4).len(),
                crate::features::features(c, view.n_samples).idle,
            )
        })
        .collect();
    // each line rebuilt as a clock from its period where its short runs are a bounce's (each way, those that differ),
    // and each with its bounces merged as beside a rebuilt clock
    let rebuilt: Vec<Vec<(&str, Vec<i64>)>> = act
        .iter()
        .map(|c| {
            let mut v: Vec<(&str, Vec<i64>)> = vec![];
            if crate::spi::bounced(c.edges) {
                for (name, e) in [
                    ("rebuilt_refused", crate::rebuild::refused(c.edges, c.initial)),
                    ("rebuilt_followed", crate::rebuild::followed(c.edges, c.initial)),
                    ("rebuilt_gridded", crate::rebuild::gridded(c.edges, c.initial)),
                ] {
                    if e.len() >= 16 && !v.iter().any(|(_, x)| *x == e) {
                        v.push((name, e));
                    }
                }
            }
            v
        })
        .collect();
    let merged: Vec<Vec<i64>> = act
        .iter()
        .map(|c| crate::kernels::debounce(c.edges, crate::spi::REBUILD_DATA))
        .collect();
    for (ia, a) in act.iter().enumerate() {
        for (ib, b) in act.iter().enumerate() {
            if ia == ib {
                continue;
            }
            // SDA keeping to SCL as data, KEEPS_MIN or more (Python reads I2C on the survey's groups only: a clock and
            // the lines keeping to it as data, taxonomy's DATA_PAIR or more, as `survey.better_relation` scores them)
            let named = named.iter().any(|(c, d)| c == a.name && d == b.name);
            let ten = ten_bit.contains(a.name) || ten_bit.contains(b.name);
            let pairs = |b: &Channel, (n_b, idle_b): (usize, u8), n: i64| {
                // (counted as the lines settle and as they are: a clock of a few samples a half loses its own runs to
                // the settling)
                let fewer = 2 * settled[ia].0 < n_b && 2 * a.edges.len() < b.edges.len();
                // (idling high, or high as the capture starts - a bus left held low at its end: a target stopped mid
                // byte - or resting high at its longest run - a piece of a busy bus, SDA low more than high; or the
                // two at rest together, a piece that starts inside a transfer)
                let high = |idle: u8, c: &Channel| idle == 1 || c.initial == 1 || rests_at_high(c, n);
                !fewer
                    && (high(settled[ia].1, a) && high(idle_b, b) || rest_together(a, b, n))
                    && (named
                        || crate::sync::pair_data_better(b.edges, a) >= crate::clocked::KEEPS_MIN
                        || one_transfer(a, b))
            };
            // (a clock that stopped part way: the two up to there, where the whole is no pair)
            let cut;
            let (b, merged) = if pairs(b, settled[ib], view.n_samples) {
                (*b, merged[ib].clone())
            } else {
                let Some(c) = to_the_clock_s_end(a, b) else { continue };
                let n = a.edges.last().max(c.edges.last()).map_or(0, |e| e + 1);
                let as_settled = (
                    crate::kernels::deglitch(c.edges, 4).len(),
                    crate::features::features(&c, n).idle,
                );
                if !pairs(&c, as_settled, n) {
                    continue;
                }
                cut = c;
                (&cut, crate::kernels::debounce(cut.edges, crate::spi::REBUILD_DATA))
            };
            // (the best reading with the lines it read them on and their settling: its bits sampled at the end)
            let mut best: Option<(Candidate, Vec<i64>, Vec<i64>, i64)> = None;
            // the lines as an I2C input sees them, a clock clipped shorter than a sample restored where one reading
            // is left (Python's i2c_input view, where it changes something): at a rate that shows t_SP (2 samples or
            // more in it) the whole reading, as Python's - that view, or the lines as they are where it changes
            // nothing; no view dropping short pulses by width, which would drop clocks clipped short and restored
            // ones, nor a rebuilt clock (bench/notes/2026-11-24-rust-plan.ja.md §55, §56); slower, read after the
            // width views (Python's last view there), first where a rate between rounds t_SP up to 2 samples
            let input = crate::i2cin::input(
                (a.edges, a.initial),
                (b.edges, b.initial),
                view.rate,
                crate::i2cin::SPIKE_S,
                freq.get(a.name).or_else(|| freq.get(b.name)).copied(),
            );
            let spike_k = (crate::i2cin::SPIKE_S * view.rate - 1e-9).ceil() as i64;
            let first = spike_k >= 2;
            let only = crate::i2cin::SPIKE_S * view.rate >= 2.0 - 1e-9;
            let read_input = |best: &mut Option<(Candidate, Vec<i64>, Vec<i64>, i64)>| {
                let Some((ea, eb, restored)) = &input else { return };
                let (ca, cb) = (Channel::new(a.name, a.initial, ea), Channel::new(b.name, b.initial, eb));
                if let Some(mut c) = read_restored(view, &ca, &cb, restored, ten)
                    && best.as_ref().is_none_or(|x| c.score > x.0.score)
                {
                    c.params.insert("deglitch".into(), json!(spike_k.max(0)));
                    c.params.insert("clean".into(), json!("i2c_input"));
                    *best = Some((c, ea.clone(), eb.clone(), spike_k.max(0)));
                }
            };
            if first {
                read_input(&mut best);
            }
            let widths = if only {
                if input.is_some() {
                    vec![]
                } else {
                    vec![(0, a.edges.to_vec(), b.edges.to_vec())]
                }
            } else {
                views(a, b)
            };
            let read_view = |best: &mut Option<(Candidate, Vec<i64>, Vec<i64>, i64)>,
                             (k, ea, eb): (i64, Vec<i64>, Vec<i64>)| {
                let (ca, cb) = (
                    Channel::new(a.name, a.initial, &ea),
                    Channel::new(b.name, b.initial, &eb),
                );
                if let Some(mut c) = read_restored(view, &ca, &cb, &[], ten)
                    && best.as_ref().is_none_or(|x| c.score > x.0.score)
                {
                    c.params.insert("deglitch".into(), json!(k));
                    *best = Some((c, ea, eb, k));
                }
            };
            for w in widths {
                read_view(&mut best, w);
            }
            if !first {
                read_input(&mut best);
            }
            // each change's bounces merged at its first change, where the clock is slow enough (Python's view of
            // that name, read after its input view)
            if let Some(w) = settled_view(a, b).filter(|_| !only) {
                read_view(&mut best, w);
            }
            // SDA's changes in the sample SCL rises taken as before it
            if let Some(w) = together_view(a, b).filter(|_| !only) {
                read_view(&mut best, w);
            }
            // SCL rebuilt from its period, SDA's bounces merged (Python's rebuilt views of a group, SPI's here): a
            // clock of a few samples a half bouncing through it has no width a filter tells from its own runs (read
            // only where the width views read the pair under REBUILD_BELOW, as Python's)
            let below = !only && best.as_ref().is_none_or(|x| x.0.score < REBUILD_BELOW);
            for (name, ea) in rebuilt[ia].iter().filter(|_| below) {
                let (ca, cb) = (
                    Channel::new(a.name, a.initial, ea),
                    Channel::new(b.name, b.initial, &merged),
                );
                if let Some(mut c) = read_restored(view, &ca, &cb, &[], ten)
                    && best.as_ref().is_none_or(|x| c.score > x.0.score)
                {
                    c.params.insert("deglitch".into(), json!(crate::spi::REBUILD_DATA));
                    c.params.insert("clean".into(), json!(name));
                    best = Some((c, ea.clone(), merged.clone(), crate::spi::REBUILD_DATA));
                }
            }
            // (the bits written for the reading kept only: a long capture's rises are millions)
            out.extend(best.map(|(mut c, ea, eb, k)| {
                let s = bits_of(
                    &Channel::new(a.name, a.initial, &ea),
                    &Channel::new(b.name, b.initial, &eb),
                    k,
                );
                c.layers = crate::sampled::joined(&c.layers, &s.members(), "");
                c
            }));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tails() {
        assert!((tail(1, 1, 0.3) - 0.3).abs() < 1e-12);
        assert!((tail(2, 2, 0.3) - 0.09).abs() < 1e-12);
        assert!((tail(3, 1, 0.3) - (1.0 - 0.343)).abs() < 1e-12);
        assert!(tail(4113, 49, 0.3) > 0.999_999);
        assert!(tail(4113, 4000, 0.3) < 1e-300);
    }

    #[test]
    fn a_transfer_alone_whose_data_hardly_changes() {
        let (scl, sda, n) = i2c(&[(0x3c, &[])], 20);
        let (c, d) = (Channel::new("SCL", 1, &scl), Channel::new("SDA", 1, &sda));
        assert_eq!(sda.len(), 4);
        assert!(one_transfer(&c, &d) && !one_transfer(&d, &c));
        // (a clock more or less is no whole byte)
        assert!(!one_transfer(&Channel::new("SCL", 1, &scl[2..]), &d));
        let got = candidates(&View {
            rate: 4e6,
            n_samples: n,
            channels: vec![c, d],
        });
        assert_eq!(got.len(), 1, "{got:?}");
        assert!(got[0].score >= 0.6, "{got:?}");
    }

    /// I2C writes: (addr, bytes), SCL period 2 * h ticks.
    fn i2c(txs: &[(u8, &[u8])], h: i64) -> (Vec<i64>, Vec<i64>, i64) {
        i2c_as(txs, h, 0, 0)
    }

    /// As `i2c`, the address byte's R/W bit `rw` and every acknowledge `ack` (1: none answers).
    fn i2c_as(txs: &[(u8, &[u8])], h: i64, rw: u8, ack: u8) -> (Vec<i64>, Vec<i64>, i64) {
        let (mut scl, mut sda, mut t) = (vec![], vec![], 100i64);
        let (mut lc, mut ld) = (1u8, 1u8);
        let set = |v: &mut Vec<i64>, l: &mut u8, x: u8, t: i64| {
            if *l != x {
                v.push(t);
                *l = x;
            }
        };
        for (addr, data) in txs {
            set(&mut sda, &mut ld, 0, t); // START
            t += h;
            set(&mut scl, &mut lc, 0, t);
            let bytes: Vec<u8> = std::iter::once((addr << 1) | rw).chain(data.iter().copied()).collect();
            for b in bytes {
                for k in (0..8).map(|k| (b >> (7 - k)) & 1).chain([ack]) {
                    t += h / 2;
                    set(&mut sda, &mut ld, k, t);
                    t += h / 2;
                    set(&mut scl, &mut lc, 1, t);
                    t += h;
                    set(&mut scl, &mut lc, 0, t);
                }
            }
            t += h / 2;
            set(&mut sda, &mut ld, 0, t);
            t += h / 2;
            set(&mut scl, &mut lc, 1, t);
            t += h;
            set(&mut sda, &mut ld, 1, t); // STOP
            t += 4 * h;
        }
        (scl, sda, t + 10 * h)
    }

    #[test]
    fn a_line_held_is_static_an_unanswered_address_is_not() {
        // words of one value weigh little where they are a line held - the 9 bits with the acknowledge all 0s or all
        // 1s - as Python's static_data on its 9-bit words; an address 0x3F read unanswered (0x0FF), the general call
        // unanswered (0x001) and 0x7F read and answered (0x1FE) are buses as any other
        let score = |addr: u8, rw: u8, ack: u8| {
            let (scl, sda, n) = i2c_as(&[(addr, &[][..]); 8], 10, rw, ack);
            let v = View::new(2e6, n, vec![Channel::new("SCL", 1, &scl), Channel::new("SDA", 1, &sda)]).unwrap();
            let cs = candidates(&v);
            cs.iter().find(|c| c.roles["scl"] == "SCL").map_or(0.0, |c| c.score)
        };
        assert!(score(0x00, 0, 0) < 0.2, "0x000");
        assert!(score(0x7F, 1, 1) < 0.2, "0x1FF");
        for (addr, rw, ack) in [(0x3F, 1, 1), (0x00, 0, 1), (0x7F, 1, 0)] {
            assert!(score(addr, rw, ack) > 0.8, "{addr:#x} {rw} {ack}");
        }
    }

    #[test]
    fn reads_writes() {
        let (scl, sda, n) = i2c(&[(0x50, &[1, 2, 3]), (0x50, &[4]), (0x1d, &[0xaa, 0x55])], 10);
        let v = View::new(2e6, n, vec![Channel::new("SCL", 1, &scl), Channel::new("SDA", 1, &sda)]).unwrap();
        let cs = candidates(&v);
        let c = cs.iter().find(|c| c.roles["scl"] == "SCL").expect("an I2C reading");
        assert!(c.score > 0.9, "{:?}", c.evidence);
        let lay: Value = serde_json::from_str(c.layers.get()).unwrap();
        assert_eq!(lay["transactions"][0]["addr"], json!(0x50));
        assert_eq!(lay["transactions"][2]["bytes"], json!("aa55"));
    }

    #[test]
    fn an_address_again_and_again_is_read() {
        // one address probed over and over, nothing written: every word the same value, read as Python's (no
        // weight off for it; only a line held, all 0s or all 1s, is no data)
        let none: &[u8] = &[];
        let (scl, sda, n) = i2c(&[(0x13u8, none); 8], 10);
        let v = View::new(2e6, n, vec![Channel::new("SCL", 1, &scl), Channel::new("SDA", 1, &sda)]).unwrap();
        let c = candidates(&v)
            .into_iter()
            .find(|c| c.roles["scl"] == "SCL")
            .expect("an I2C reading");
        assert!(c.score > 0.9, "{} {:?}", c.score, c.evidence);
        let lay: Value = serde_json::from_str(c.layers.get()).unwrap();
        assert_eq!(lay["transactions"].as_array().unwrap().len(), 8);
        assert!(
            lay["transactions"]
                .as_array()
                .unwrap()
                .iter()
                .all(|t| t["addr"] == json!(0x13))
        );
    }

    #[test]
    fn its_bits_frames_conditions_and_words() {
        let (scl, sda, n) = i2c(&[(0x50, &[1, 2, 3]), (0x50, &[4]), (0x1d, &[0xaa, 0x55])], 10);
        let v = View::new(2e6, n, vec![Channel::new("SCL", 1, &scl), Channel::new("SDA", 1, &sda)]).unwrap();
        let c = candidates(&v).into_iter().find(|c| c.roles["scl"] == "SCL").unwrap();
        let lay: Value = serde_json::from_str(c.layers.get()).unwrap();
        // every rise of SCL, SDA there (each transfer's words and the rise before its STOP: 9n + 1 bits)
        let t = lay["bits"]["t"].as_array().unwrap();
        assert_eq!(t.len(), scl.len() / 2);
        assert_eq!(lay["bits"]["clock"], json!("SCL"));
        assert_eq!(lay["bits"]["data"], json!(["SDA"]));
        assert_eq!(lay["bits"]["values"][0].as_array().unwrap().len(), t.len());
        let bits: Vec<u64> = lay["frames"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["bits"].as_u64().unwrap())
            .collect();
        assert_eq!(bits, vec![37, 19, 28]);
        // the frames from their first rise to their last, as their transactions
        for (f, x) in lay["frames"]
            .as_array()
            .unwrap()
            .iter()
            .zip(lay["transactions"].as_array().unwrap())
        {
            assert_eq!((&f["s"], &f["e"]), (&x["s"], &x["e"]));
        }
        let kinds: Vec<&str> = lay["conditions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x["kind"].as_str().unwrap())
            .collect();
        assert_eq!(kinds, ["S", "P", "S", "P", "S", "P"]);
        // words of 9 bits: the byte and its acknowledge (0: acknowledged)
        let w = lay["words"].as_array().unwrap();
        assert_eq!(w.len(), 4 + 2 + 3);
        assert_eq!(w[0]["value"], json!(0x50 << 2));
        assert_eq!(w[1]["value"], json!(1 << 1));
        assert_eq!(w[8]["value"], json!(0x55 << 1));
        assert_eq!(w[0]["s"], lay["frames"][0]["s"]);
        // the transactions' SCL lows (h = 10: lows of 10 ticks), no wait among them
        assert_eq!(lay["transactions"][0]["scl_low_ticks"], json!(10.0));
        assert_eq!(lay["transactions"][0]["scl_waits"], json!([]));
    }

    #[test]
    fn an_scl_wait_is_told() {
        // SCL held low 100 ticks longer after its 11th fall (in the first word after the address: its second bit)
        let (mut scl, mut sda, n) = i2c(&[(0x50, &[1, 2, 3])], 10);
        let at = scl[20];
        for e in scl.iter_mut().chain(sda.iter_mut()) {
            if *e > at {
                *e += 100;
            }
        }
        let v = View::new(
            2e6,
            n + 100,
            vec![Channel::new("SCL", 1, &scl), Channel::new("SDA", 1, &sda)],
        )
        .unwrap();
        let c = candidates(&v).into_iter().find(|c| c.roles["scl"] == "SCL").unwrap();
        let lay: Value = serde_json::from_str(c.layers.get()).unwrap();
        let tx = &lay["transactions"][0];
        assert_eq!(tx["scl_low_ticks"], json!(10.0));
        assert_eq!(
            tx["scl_waits"],
            json!([{"after_word": 0, "bit": 1, "ticks": 110, "s": at}])
        );
    }
}
