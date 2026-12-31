"""Declarative framing plugins (docs/design.ja.md §3.2).

A TOML file describes how the bits of a frame become fields, which frame
lengths are valid and which fields are checked; the interpreter turns that into
a plugin with the same interface as the hand-written ones in staged.py.

Two shapes are supported:

  word-based    [word] bits/order/fields, [frame] length rule, first-word fields, rest
                (I2C: 9-bit words with ACK; SPI: 8-bit words per data line)
  layout-based  [[layout]] fixed-length frames with named bit fields and parity checks
                (RVSWD 53/54-clock frames)
  sequence      [[sequence]] fields read in order; a width may be an expression of
                earlier fields ("8 * min(dlc, 8)"), a field may be conditional
                (when = "ack == 1"), bit stuffing is a reader mode, checks are
                value / valid set / parity / CRC (SWD packets, CAN frames)

Anything that needs state or search (re-framing RVSWD at stop intervals) is not
expressed in the schema; the schema can only name a core kernel for it
(`frame.reframe = "rvswd_stop"`), so the exception stays in core code. The
expressions are deliberately small: integer arithmetic, comparisons, and/or/not,
`a if c else b`, min/max, over fields read earlier. No loops, no state across
frames; that is the boundary to script plugins.
"""

from __future__ import annotations

import ast
import bisect
import math
import re
from dataclasses import replace
from . import defs
from pathlib import Path

import numpy as np

from . import canbus
from . import kernels as K
from . import swd_connect
from . import typed
from .scoring import divided, selected
from .stack import Node, Stream

HERE = Path(__file__).resolve().parents[1] / "decl"


FRAMED_PART = 0.2       # a line left out this surely of the bus: the select's framing counts no words


def _left_out(c, fr, sb) -> float:
    """How surely a line that a reading under a select leaves out is its bus's, the most such line's: its changes, its
    runs shorter than a clock period out, gathering in the reading's frames past chance, weighed by how many fall
    inside and by how the line keeps to the clock (the Rust core's spi `unexplained`; staged._left_out asks it of one
    line and a whole reading)."""
    t = np.asarray(sb.t, np.int64)
    b = np.asarray(fr.bounds, np.int64).reshape(-1, 2)
    b = b[b[:, 1] > b[:, 0]]
    ck = c.sv.clocks.get(sb.clock)
    if not len(b) or ck is None:
        return 0.0
    period, n = max(2, int(round(ck.period))), int(c.cap.n_samples)
    lo, hi = np.maximum(t[b[:, 0]] - period, 0), np.minimum(t[b[:, 1] - 1] + period, n)
    chance = float(np.maximum(hi - lo, 0).sum()) / max(1, n)
    if chance >= 1.0:
        return 0.0
    worst, taken = 0.0, {sb.clock, sb.select, *sb.data}
    for ch in c.cap.channels:
        rel = c.sv.pairs.get((sb.clock, ch.name))
        if ch.name in taken or rel is None or rel.keeps <= 0.0:
            continue
        e = K.deglitch(np.asarray(ch.edges, np.int64), period)
        if not len(e):
            continue
        i = np.searchsorted(lo, e, side="right") - 1
        k = int(np.count_nonzero((i >= 0) & (e < hi[np.maximum(i, 0)])))
        lift = max(0.0, (k / len(e) - chance) / (1.0 - chance))
        worst = max(worst, lift * (1.0 - math.exp(-k / 5.0)) * min(1.0, rel.keeps / 0.5))
    return worst


def frame_score(e: dict) -> float:
    """A framed protocol's score before the core's terms (select_boundary, degenerate, single_frame_penalty, ...): the
    frames' fit to the length rule (as evidence) x the checked fields x the quantity of words x how clock-like the
    clock is x how the weakest data pin keeps to it. e: the evidence (see _score_inputs); a swapped step
    (methods "frame_score") is given the same.

    A definition's `count = "binomial"` counts it by its frames instead: of n frames k fit the length rule, by chance
    (`chance` a frame) at least k with probability P(X >= k); the score is the fit above the rule's own chance
    (`above`) x (1 - P(X >= k)) x the clock and pair terms, softened (`soft`). A true bus comes near 1 with a few
    frames whatever their length; lines whose frames fit about as often as chance stay near 0 however many."""
    if e.get("count") == "binomial":
        p, pa, soft = e["chance"], e["above"], e["soft"]
        above = max(0.0, (e["fit"] - pa) / (1 - pa))
        a = 1 - soft
        return above * (1 - binomial_tail(e["frames"], e["fits"], p)) * (a + soft * e["clk"]) * (a + soft * e["pair"])
    return (e["fit_evidence"] * (1 - e["check_weight"] + e["check_weight"] * e["check_rate"])
            * q(e["words"], e["evidence_scale"]) * (0.5 + 0.5 * e["clk"]) * (0.5 + 0.5 * e["pair"]))


REBUILT_TRUST = 0.5    # a clock as captured this clock-like or more: a reading on its rebuilt view scored as that view has it


def view_clk_pair(c, sb, clk: float, pair: float) -> tuple[float, float]:
    """How clock-like the clock is and how the weakest data pin keeps to it, as a rebuilt view (staged.rebuilt_views)
    has them where it changed the bus's lines (the larger of both): a bounced clock read on its rebuilt view is held
    to the lines as captured otherwise (0.7-0.8 each: a right SPI bus kept at 0.77, likely)."""
    view = getattr(sb, "view", None)
    if view is None or view is c.cap:
        return clk, pair
    # (and a view of the lines in their roles' scales, staged.spi_roles: the lines as captured are what it reads past)
    how = str(getattr(sb, "deglitched", ""))
    if how != "role" and (not how.startswith("rebuilt") or clk < REBUILT_TRUST):
        # only a rebuilt view: a width view's reading of a word or two (a decimated I2C read on SDA's spike-free view,
        # pair 0.51) is held to the lines as captured. And a clock rebuilt from its period is regular whatever was
        # read on it: as captured, a clock this broken (a bounce at half its edges: 0.35-0.41) gives a reading on its
        # rebuilt view no more than the lines do
        return clk, pair
    if all(np.array_equal(np.asarray(view.channel(p).edges), np.asarray(c.cap.channel(p).edges))
           for p in (sb.clock, *sb.data)):
        return clk, pair
    from .features import channel_features
    from .survey import clock_info, pair_relation
    memo = _memo(c)
    key = ("view_clk", _view_id(memo, view), sb.clock)
    if key not in memo:
        memo[key] = clock_info(view, channel_features(view, view.channel(sb.clock)))
    ci = memo[key]
    if ci is None:
        return clk, pair
    def rel(d):
        k2 = ("view_pair", _view_id(memo, view), sb.clock, d)
        if k2 not in memo:
            memo[k2] = pair_relation(view, ci, d).data_score
        return memo[k2]
    return max(clk, ci.clock_score), max(pair, min(rel(d) for d in sb.data))


def _view_id(memo: dict, view) -> tuple:
    """A view's key in the memo: its id, with the view it was made for held weakly - a view dropped and another made
    at the same address is told apart (the second read the first one's answers: an analysis's result changed with
    what ran before it in the process, 2026-11-22, spivar-77 with crosstalk); the view itself is not kept alive."""
    import weakref
    refs = memo.setdefault("_views", {})
    r = refs.get(id(view))
    if r is None or r() is not view:
        refs[id(view)] = weakref.ref(view)
        gen = memo["_view_gen"] = memo.get("_view_gen", 0) + 1
        memo[("_gen", id(view))] = gen
    return id(view), memo[("_gen", id(view))]


def _memo(c) -> dict:
    """One analysis' store of what its groups ask again and again (kept on its survey, which lives as long)."""
    m = getattr(c.sv, "_declarative_memo", None)
    if m is None:
        m = {}
        try:
            c.sv._declarative_memo = m
        except AttributeError:
            pass
    return m


def binomial_tail(n: int, k: int, p: float) -> float:
    """P(X >= k) for X ~ Binomial(n, p): how likely k fits of n frames are by chance."""
    if k <= 0:
        return 1.0
    if k > n:
        return 0.0
    i = np.arange(k, n + 1, dtype=np.float64)
    lg = math.lgamma(n + 1) - np.array([math.lgamma(x + 1) + math.lgamma(n - x + 1) for x in i.tolist()])
    t = lg + i * math.log(p) + (n - i) * math.log1p(-p)
    m = float(t.max())
    return min(1.0, math.exp(m) * float(np.exp(t - m).sum()))


def _gated_clock(e: dict, cap, sb) -> np.ndarray:
    """The clock's changes with those closer than a quarter of its period merged (views.gated): a spike on the
    clock is no change of the bus (as the pair relations and the select framing read it)."""
    from .views import GATE, gated as collapse
    ce = np.asarray(cap.channel(sb.clock).edges, np.int64)
    ci = e["survey"].clocks.get(sb.clock) if e.get("survey") is not None else None
    return collapse(ce, ci.period / GATE) if ci is not None and ci.period else ce


CLOCK_SHARE = 0.5   # of the clock's median high and low inside its frames: a rise between a low and a high this long
                    # is a clock's, a spike's or a crosstalk pulse's is not (I2C's coverage of its clock)


def _cut_frames(fr, keep) -> int:
    """Of a framing's frames kept, those the capture's start or end cuts (`fr.cut`; 0 where not known)."""
    cut = getattr(fr, "cut", None)
    if cut is None or len(cut) != len(keep):
        return 0
    return int(np.count_nonzero(np.asarray(cut, bool)[keep]))


def startstop_coverage(fr, view) -> float | None:
    """Of a START / STOP framing (I2C), the share of the bus's clock its frames explain (`bit_coverage`,
    decode.read_fit): of the clock's rises in `view` after a low and before a high of CLOCK_SHARE of their medians
    inside the frames or longer (a clock's: a spike or a crosstalk pulse makes a short one), those from the condition
    opening a frame to the one closing it, of the frames a STOP or a repeated START closed holding a clock (those
    `frames` counts), over those from the first condition on (before it: a transfer the capture starts in). A START
    never closed is a transfer the capture ends in where the clock runs to within CUT_HALVES of its half periods (half
    the median between its rises) of the end: its rises left out, as `frames` leaves it out; else (the clock gone
    quiet long before the end) its rises are in no frame. A clean bus clocks inside its frames only; a capture that
    lost most of its conditions (a probe's glitch filter locked) frames a few of its transfers and clocks the rest
    outside any frame, unread, though every frame it cut fits. None: no clock in a frame, or not a START / STOP
    framing. (The Rust core's `i2c::coverage`.)"""
    if getattr(fr, "delimiter", None) != "startstop" or not fr.events:
        return None
    sb = fr.source
    t_ev = np.array([t for _, t in fr.events], np.int64)
    start = np.array([n in ("S", "Sr") for n, _ in fr.events])
    close = np.flatnonzero(np.concatenate(([False], start[:-1])))      # the events closing a frame, in its order
    lens = np.diff(fr.bounds[:len(close)], axis=1).ravel()
    spans = np.stack([t_ev[close - 1], t_ev[close]], 1)[lens > 0]
    ch = view.channel(sb.clock)
    ce = np.asarray(ch.edges, np.int64)
    up = np.flatnonzero(K.edge_levels(ce, ch.initial) == 1)            # the rises, by their index among the changes
    if not len(up) or not len(spans):
        return None
    rises = ce[up]
    high = np.where(up + 1 < len(ce), ce[np.minimum(up + 1, len(ce) - 1)], view.n_samples) - rises
    low = np.where(up > 0, rises - ce[np.maximum(up - 1, 0)], np.iinfo(np.int64).max)
    k = np.searchsorted(spans[:, 0], rises, side="right") - 1
    inside = (k >= 0) & (rises <= spans[np.maximum(k, 0), 1])
    if not inside.any():
        return None
    clock = (high >= CLOCK_SHARE * np.median(high[inside])) & (low >= CLOCK_SHARE * np.median(low[inside]))
    hi = np.iinfo(np.int64).max
    if start[-1]:
        last = max(int(t_ev[-1]), int(ce[-1]))
        near = typed.CUT_HALVES * float(np.median(np.diff(rises))) / 2 if len(rises) > 1 else 0.0
        if view.n_samples - last <= near:
            hi = int(t_ev[-1])                # a transfer the capture ends in: no frame to tell a reading by
    counted = clock & (rises >= t_ev[0]) & (rises < hi)
    if not counted.any():
        return None
    return float((counted & inside).sum()) / float(counted.sum())


def _clear_share(ce: np.ndarray, t: np.ndarray, step: int, share: float) -> float | None:
    """Of the events t, the share at least `share` of the local clock half (the shortest of the clock's runs around
    it) and a sample (`step`) away from any change of the clock ce. None: too few changes."""
    if len(ce) < 3:
        return None
    j = np.clip(np.searchsorted(ce, t), 1, len(ce) - 1)
    d = np.minimum(np.abs(t - ce[j - 1]), np.abs(ce[j] - t))
    jj = np.clip(j, 2, len(ce) - 2)
    half = np.minimum(ce[jj] - ce[jj - 1], np.minimum(ce[jj + 1] - ce[jj], ce[jj - 1] - ce[jj - 2])).astype(float)
    return float(np.mean(d >= np.maximum(step, share * half)))


def startstop_clearance(e: dict, share: float = 0.15) -> float | None:
    """Of the frames' START / Sr / STOP events (the data line changing while the clock is high), the share at least
    `share` of the local clock half away from any clock change. I2C's are (t_SU;STA, t_HD;STA, t_SU;STO: well into the
    high); a data line that changes with its clock (SPI mode 1 / 3) makes "events" on the clock's edges. None: not
    known.
    The clock taken two ways, the better share kept: as the reading's view has it, as the Rust core's i2c frames
    measure it (gated at a quarter of its period, an open-drain clock's short highs under a slow rise went as pulses
    and its conditions' local half was many bits long - nack-67 + odslow:1000 read 2 conditions in 17 clear, rust plan
    notes §76), and gated (a clock of a few samples a period has its data's changes in the same sample as its rises,
    read as STOPs on its edges as it is: an ESP32-P4's 1 MHz bus taken at 5 MS/s had 86 % clear and was ambiguous,
    every condition clear gated, rust plan notes §87)."""
    fr, sb = e["frames_obj"], e["bits"]
    cap = getattr(sb, "view", None)
    events = [t for kind, t in (fr.events or []) if kind in ("S", "Sr", "P")]
    if cap is None or not events:
        return None
    t = np.asarray(events, np.int64)
    step = max(1, cap.channel(sb.clock).step)
    got = [x for x in (_clear_share(np.asarray(cap.channel(sb.clock).edges, np.int64), t, step, share),
                       _clear_share(_gated_clock(e, cap, sb), t, step, share)) if x is not None]
    return max(got) if got else None


def bus_free(e: dict, allow: int = 2) -> float | None:
    """Of the STOPs, the share after which the clock stays still (at most `allow` changes: a spike) until the next
    START: an I2C bus is free between a STOP and a START; a free-running clock goes on. None: no STOP."""
    fr, sb = e["frames_obj"], e["bits"]
    cap = getattr(sb, "view", None)
    ev = list(fr.events or [])
    if cap is None or not any(k == "P" for k, _ in ev):
        return None
    ce = _gated_clock(e, cap, sb)
    kinds = np.asarray([k for k, _ in ev])
    times = np.asarray([t for _, t in ev], np.int64)
    m = len(ev)
    own = np.where(np.isin(kinds, ("S", "Sr")), np.arange(m), m)
    after = np.minimum.accumulate(np.concatenate((own[1:], [m]))[::-1])[::-1]     # each event's next START
    stops = np.flatnonzero(kinds == "P")
    nxt = np.where(after[stops] < m, times[np.minimum(after[stops], m - 1)], cap.n_samples)
    free = np.count_nonzero(np.searchsorted(ce, nxt) - np.searchsorted(ce, times[stops], side="right") <= allow)
    return int(free) / len(stops)


REST = 8.0          # half periods: a high run of the clock this long is a rest (I2C's clock_rests) ...
FREE_CLOCK = 0.5    # ... else a free clock's changes inside chance frames: about half of them (none counts) ...
HELD = 0.9          # ... a master's clock inside its frames, this share or more (whole)


def clock_rests(e: dict) -> float | None:
    """A master clocks its transfers only, its clock resting high between a STOP and the next START: a clock that
    never rests (no high run of REST of its half period, from its longer runs, the capture's ends included) is
    weighed by the share of its changes inside the frames (from the condition opening one to the next condition, an
    open one to the end), FREE_CLOCK (a free clock's, its conditions another line's chance changes while it is high)
    counting none, HELD whole. None: not known. (The Rust core's i2c `rests`.)"""
    from .views import _half
    fr, sb = e["frames_obj"], e["bits"]
    cap = getattr(sb, "view", None)
    ev = list(fr.events or [])
    if cap is None or not ev:
        return None
    ch = cap.channel(sb.clock)
    ce = np.asarray(ch.edges, np.int64)
    if len(ce) < 2:
        return 1.0
    _, length, level = K.runs(ce, int(ch.initial), int(cap.n_samples))
    if np.any((level == 1) & (length >= REST * _half(ce))):
        return 1.0
    inside, cur = 0, None
    for kind, t in ev:
        if cur is not None:
            inside += int(np.searchsorted(ce, t, side="right") - np.searchsorted(ce, cur))
            cur = None
        if kind in ("S", "Sr"):
            cur = t
    if cur is not None:
        inside += int(len(ce) - np.searchsorted(ce, cur))
    held = inside / len(ce)
    return float(np.clip((held - FREE_CLOCK) / (HELD - FREE_CLOCK), 0.0, 1.0))


IDLE_WORD = 0xFF         # what fills an SPI line that says nothing
SAID_SCALE = 16.0        # the words that are no filling counted as 1 - exp(-n / SAID_SCALE)
WORD_AFTER_WORD = 0.9    # from one fall of the data to the next, this share of them a word: one word repeated


def word_after_word(data, t, size: int) -> bool:
    """Whether a data line falls once every word (`size` clocks, t their ticks): one byte and its ACK again and again,
    its runs as even as a divided clock's - but no counter divides a clock by I2C's 9. (The Rust core's i2c
    word_after_word.)"""
    falls = np.asarray(data.edges, np.int64)[1 if data.initial == 0 else 0::2]
    if len(falls) < 4 or size & (size - 1) == 0:
        return False
    n = np.diff(np.searchsorted(np.asarray(t, np.int64), falls, side="right"))
    return bool(np.mean(n == size) >= WORD_AFTER_WORD)


def data_per_bit(e: dict) -> float | None:
    """Inside the frames, the most changes a data line makes per bit sampled (changes closer than a quarter of the
    clock's period merged: a bounce is one). Data on a clock edge changes at most once a bit, alternating bits
    included; a clock taken for data changes twice. None: not known."""
    from .views import GATE, gated as collapse
    fr, sb = e["frames_obj"], e["bits"]
    cap = getattr(sb, "view", None)
    if cap is None or not len(fr.bounds) or not sb.data:
        return None
    t = np.asarray(sb.t, np.int64)
    b = np.asarray(fr.bounds, np.int64).reshape(-1, 2)
    b = b[b[:, 1] - b[:, 0] >= 2]
    if not len(b):
        return None
    s0, s1 = t[b[:, 0]], t[b[:, 1] - 1]
    bits = int((b[:, 1] - b[:, 0] - 1).sum())            # the intervals between the first and the last sample
    if bits <= 0:
        return None
    ci = e["survey"].clocks.get(sb.clock) if e.get("survey") is not None else None
    worst = 0.0
    for d in sb.data:
        de = np.asarray(cap.channel(d).edges, np.int64)
        if ci is not None and ci.period:
            de = collapse(de, ci.period / GATE)
        changes = int((np.searchsorted(de, s1, side="left") - np.searchsorted(de, s0, side="right")).sum())
        worst = max(worst, changes / bits)
    return worst


def data_held(e: dict) -> dict[str, float] | None:
    """Inside the frames, of each data line the share of its bits sampled at a level it held a quarter of the clock's
    period before the sampling edge (data set up on the other edge, as SPI's is), by line. A line that only carries
    the clock's crosstalk (a pulse of a sample or two at its edges, on a free clock aliased) reads its bits from those
    pulses and holds none of them. Only a line changing more often than the clock is measured (a free clock aliased
    under the bus's crosstalk: synth-spixtalk's decoys, 10-40 times the clock's changes); a slower one is 1.0. None:
    not known."""
    fr, sb = e["frames_obj"], e["bits"]
    cap = getattr(sb, "view", None)
    if cap is None or not len(fr.bounds) or not sb.data:
        return None
    t = np.asarray(sb.t, np.int64)
    b = np.asarray(fr.bounds, np.int64).reshape(-1, 2)
    idx = np.concatenate([np.arange(x, y) for x, y in b]) if len(b) else np.zeros(0, np.int64)
    if len(idx) < 8:
        return None
    ci = e["survey"].clocks.get(sb.clock) if e.get("survey") is not None else None
    period = ci.period if ci is not None and ci.period else (float(np.median(np.diff(t))) if len(t) > 1 else 0.0)
    q = max(1, int(round(period / 4)))
    at, before = t[idx], t[idx] - q
    held = {}
    clock_changes = len(cap.channel(sb.clock).edges)
    for d in sb.data:
        ch = cap.channel(d)
        de = np.asarray(ch.edges, np.int64)
        if len(de) <= clock_changes:
            # (a line changing no more often than the clock is let be: a real data line's bits under a
            # neighbour's crosstalk miss their level as often as the crosstalk hits them - MOSI at 0.7 beside a
            # clock with crosstalk on 30 % of its edges, synth-mixed-256 + xtalk:0.3, its bus read without it)
            held[d] = 1.0
            continue
        held[d] = float(np.mean(K.level_at(de, int(ch.initial), at) == K.level_at(de, int(ch.initial), before)))
    return held


SWD_LOST = 0.5             # packets answered where no target answers (after_resets), over this share: down to 0.05
SWD_SELECTED = 0.5         # SWD's packets framed by a chip select keep this share of their score
STATIC_SHARE = 0.95        # ... one value this share of every data pin's words at least
STATIC_DATA = 0.1          # a reading whose words are all one value keeps this share of its score
WHOLE_SURE = 4             # a clock's bursts that are a frame each, this many: its data line's phase is not asked
SELECT_USED = 0.5          # a select's windows, the share of them holding a transfer at least, for a whole score


def clock_hz(e: dict) -> float | None:
    """The clock's rate inside the frames: the median interval between its sampling edges there."""
    fr, sb = e["frames_obj"], e["bits"]
    cap = getattr(sb, "view", None)
    t = np.asarray(sb.t, np.int64)
    if cap is None or len(fr.bounds) == 0 or len(t) < 3:
        return None
    iv = [np.diff(t[a:b]) for a, b in fr.bounds.tolist() if b - a >= 3]
    iv = np.concatenate(iv) if iv else np.array([], np.int64)
    return float(cap.rate) / float(np.median(iv)) if len(iv) else None


def q(n: float, scale: float = 8.0) -> float:
    return 1.0 - math.exp(-n / scale)


def _bits(spec: str) -> tuple[int, int]:
    """"hi:lo" or "b" -> (hi, lo), bit numbers of the word value (0 = LSB)."""
    if ":" in str(spec):
        hi, lo = str(spec).split(":")
        return int(hi), int(lo)
    return int(spec), int(spec)


def _field(v: int, spec: str) -> int:
    hi, lo = _bits(spec)
    return (v >> lo) & ((1 << (hi - lo + 1)) - 1)


def _field_arr(vals: np.ndarray, spec: str) -> np.ndarray:
    """_field over an array of word values at once."""
    hi, lo = _bits(spec)
    return (np.asarray(vals, np.int64) >> lo) & ((1 << (hi - lo + 1)) - 1)


def _lengths_ok(rule: str, lens: np.ndarray) -> np.ndarray:
    """_length_ok for each of an array of lengths (each distinct length judged once)."""
    u, inv = np.unique(np.asarray(lens, np.int64), return_inverse=True)
    return np.array([_length_ok(rule, int(n)) for n in u], dtype=bool)[inv].reshape(len(lens))


def _length_ok(rule: str, n: int) -> bool:
    """Rules: "9n", "9n+1", "8n", "53|54", combinations with "|". A rule kn + r asks for a word at least: the r bits
    alone (a 1-bit frame against 9n + 1) are no frame of it."""
    for part in str(rule).split("|"):
        part = part.strip()
        m = re.fullmatch(r"(\d+)n(?:\+(\d+))?", part)
        if m:
            k, r = int(m.group(1)), int(m.group(2) or 0)
            if n - r >= k and (n - r) % k == 0:
                return True
        elif part.isdigit() and n == int(part):
            return True
    return False


def _chance(rule: str) -> float:
    """Probability that a random length satisfies the rule (for scoring above chance)."""
    p = 0.0
    for part in str(rule).split("|"):
        m = re.fullmatch(r"\s*(\d+)n(?:\+\d+)?\s*", part)
        if m:
            p += 1 / int(m.group(1))
    return min(1.0, p) if p else 0.02


def _parity(bits: np.ndarray) -> int:
    return int(bits.sum()) & 1


def _int_bits(bits) -> int:
    """Bits MSB first -> int."""
    v = 0
    for x in bits:
        v = (v << 1) | int(x)
    return v


REFRAMERS = {}


class Delimited(list):
    """Frames a protocol's own START and STOP delimit: clocks outside them belong to no frame (an idle clock, a
    reflection's glitches), so what the frames explain is measured against the clocks inside them."""


def reframer(name):
    def deco(f):
        REFRAMERS[name] = f
        return f
    return deco


@reframer("rvswd_stop")
def _rvswd_stop(fr, cap):
    from .rvswd import reframe, reframe_rolling, reframe_startstop
    ss = Delimited(reframe_startstop(fr, cap))
    # START and STOP seen: the frames are theirs. The cuts at stop intervals are for captures that hide them (where
    # they would read a stretch of other activity as frames that pass a parity or two by chance, and a piece of a
    # long capture would read otherwise than the whole)
    if ss:
        return [ss]
    return [ss, reframe(fr), reframe_rolling(fr)]


# ---------------- expressions (sequence shape) ----------------

_OK_NODES = (ast.Expression, ast.BinOp, ast.UnaryOp, ast.BoolOp, ast.Compare, ast.IfExp, ast.Name, ast.Load,
             ast.Constant, ast.Call, ast.Add, ast.Sub, ast.Mult, ast.FloorDiv, ast.Mod, ast.LShift, ast.RShift,
             ast.BitOr, ast.BitAnd, ast.BitXor, ast.Invert, ast.Not, ast.USub, ast.And, ast.Or, ast.Eq,
             ast.NotEq, ast.Lt, ast.LtE, ast.Gt, ast.GtE)
_FUNCS = {"min": min, "max": max}
_EXPR_CACHE: dict[str, object] = {}


def expr(src, env: dict) -> int:
    """Evaluate a schema expression over earlier fields; ints pass through."""
    if isinstance(src, (int, bool)):
        return int(src)
    code = _EXPR_CACHE.get(src)
    if code is None:
        tree = ast.parse(src, mode="eval")
        for n in ast.walk(tree):
            if not isinstance(n, _OK_NODES) or (isinstance(n, ast.Call) and not (
                    isinstance(n.func, ast.Name) and n.func.id in _FUNCS)) or (
                    isinstance(n, ast.Constant) and not isinstance(n.value, int)):
                raise ValueError(f"expression {src!r}: {type(n).__name__} is not allowed")
        code = _EXPR_CACHE[src] = compile(tree, src, "eval")
    try:
        return int(eval(code, {"__builtins__": {}}, {**_FUNCS, **env}))  # noqa: S307 (whitelisted AST)
    except NameError as e:
        raise ValueError(f"expression {src!r}: {e}") from None


class _Stuffed(Exception):
    pass


class BitReader:
    """Reads fields from a bit array. With stuffing on, after `after` equal bits
    (of `value`, or of either value when value is None) the next bit must be the
    complement and is dropped; a violation ends the parse."""

    def __init__(self, bits: np.ndarray, pos: int, end: int, stuffing: dict | None):
        self.bits, self.pos, self.end = bits, pos, end
        self.after = int(stuffing["after"]) if stuffing else 0
        self.value = stuffing.get("value") if stuffing else None
        self.active = False
        self.last, self.run = -1, 0
        self.removed = 0

    def _raw(self) -> int:
        if self.pos >= self.end:
            raise IndexError
        b = int(self.bits[self.pos])
        self.pos += 1
        return b

    def bit(self) -> int:
        b = self._raw()
        if not self.active:
            return b
        counts = self.value is None or b == int(self.value)
        self.run = self.run + 1 if (counts and b == self.last) else (1 if counts else 0)
        self.last = b
        if self.after and self.run == self.after:
            s = self._raw()
            if s == b:
                raise _Stuffed
            self.removed += 1
            self.last, self.run = s, (1 if self.value is None or s == int(self.value) else 0)
        return b

    def read(self, n: int) -> list[int]:
        if not self.active:                    # no stuffing in effect: the bits as they are, at once
            if self.pos + n > self.end:
                raise IndexError
            b = self.bits[self.pos:self.pos + n]
            self.pos += n
            return b if isinstance(b, list) else [int(x) for x in b]
        return [self.bit() for _ in range(n)]


def _value(bits: list[int], order: str) -> int:
    v = 0
    for b in (bits if order == "msb" else bits[::-1]):
        v = (v << 1) | b
    return v


def crc_bits(bits, poly: int, width: int, init: int = 0) -> int:
    crc, top, mask = init, 1 << (width - 1), (1 << width) - 1
    for b in bits:
        fb = b ^ (1 if crc & top else 0)
        crc = (crc << 1) & mask
        if fb:
            crc ^= poly
    return crc


def fixed_prefix(seq: dict) -> list[tuple[int, list[list[int]]]]:
    """What a frame must start with: (offset, the bit patterns allowed there) of the leading fields of a fixed width
    and position whose value is expected or one of valid values, up to the first field that is conditional, of a
    computed width, or stuffed."""
    if seq.get("stuffing"):
        return []
    out, off = [], 0
    for f in seq["fields"]:
        w = f.get("width", 1)
        if "when" in f or not isinstance(w, int):
            break
        vals = [int(f["expect"])] if "expect" in f else [int(v) for v in f["valid"]] if "valid" in f else None
        if vals is not None:
            msb = f.get("order", seq.get("order", "msb")) == "msb"
            pats = []
            for v in vals:
                p = [(v >> (w - 1 - i)) & 1 for i in range(w)]
                pats.append(p if msb else p[::-1])
            out.append((off, pats))
        off += w
    return out


def _shifted_eq(bits: np.ndarray, off: int, b: int) -> np.ndarray:
    n = len(bits)
    sh = np.zeros(n, bool)
    if off < n:
        sh[:n - off] = bits[off:] == b
    return sh


def prefix_positions(seqs: list[dict], bits: np.ndarray) -> np.ndarray | None:
    """Where a frame of any of the sequences can start, by their fixed leading fields (None: any position)."""
    n = len(bits)
    any_ok = np.zeros(n, bool)
    for seq in seqs:
        pre = fixed_prefix(seq)
        if not pre:
            return None
        ok = np.ones(n, bool)
        for off, pats in pre:
            one = np.zeros(n, bool)
            for pat in pats:
                m = np.ones(n, bool)
                for i, b in enumerate(pat):
                    m &= _shifted_eq(bits, off + i, b)
                one |= m
            ok &= one
        ok &= _prefix_parity(seq, bits)
        any_ok |= ok
    return np.flatnonzero(any_ok)


def _prefix_parity(seq: dict, bits: np.ndarray) -> np.ndarray:
    """Where the parity checks over the fixed leading fields hold (a scan's match needs every check to: one failing
    would be passed over anyway, after reading the frame through)."""
    n = len(bits)
    at, off = {}, 0
    for f in seq["fields"]:
        w = f.get("width", 1)
        if "when" in f or not isinstance(w, int):
            break
        at[f["name"]] = (off, w)
        off += w
    ok = np.ones(n, bool)
    b = np.asarray(bits, np.int64)
    for chk in seq.get("checks", []):
        if chk.get("kind") != "parity" or chk["field"] not in at or at[chk["field"]][1] != 1 \
                or not all(x in at for x in chk["over"]):
            continue
        ones = np.zeros(n, np.int64)
        for x in chk["over"]:
            o, w = at[x]
            for i in range(w):
                ones += _shifted_eq(b, o + i, 1)
        ok &= _shifted_eq(b, at[chk["field"]][0], 1) == (((ones & 1) ^ int(chk.get("odd", 0))) == 1)
    return ok


def parse_sequence(seq: dict, bits: np.ndarray, pos: int, end: int, fail_fast: bool = False):
    """One frame from `pos`. Returns (record, consumed_bits, passed, checked) or None
    when the bits run out or stuffing is violated (or, fail_fast, a field is not its expected or a valid value)."""
    order0 = seq.get("order", "msb")
    st = seq.get("stuffing")
    rd = BitReader(bits, pos, end, st)
    env, raw, rec = {}, {}, {}
    passed = checked = 0
    info = 0.0   # bits of evidence: -log2(chance that random bits pass) over the passed checks
    try:
        for f in seq["fields"]:
            if "when" in f and not expr(f["when"], env):
                continue
            if st and f["name"] == st["from"]:
                rd.active = True
            w = f.get("width", 1)
            w = w if type(w) is int else expr(w, env)          # most widths are fixed: no evaluation
            b = rd.read(w) if w > 0 else []
            if st and f["name"] == st["to"]:
                rd.active = False
            v = _value(b, f.get("order", order0))
            env[f["name"]], raw[f["name"]] = v, b
            if fail_fast and (("expect" in f and v != int(f["expect"])) or ("valid" in f and v not in f["valid"])):
                return None
            if "expect" in f:
                checked += 1
                passed += v == int(f["expect"])
                info += w if v == int(f["expect"]) else 0
            if "valid" in f:
                checked += 1
                passed += v in f["valid"]
                info += (w - math.log2(len(f["valid"]))) if v in f["valid"] else 0
            if not f.get("hide"):
                if f.get("format") == "hex":               # bytes, most significant first, as hex
                    rec[f["name"]] = v.to_bytes((w + 7) // 8, "big").hex() if w else ""
                else:
                    rec[f["name"]] = f["enum"].get(str(v), v) if "enum" in f else v
    except (IndexError, _Stuffed):
        return None
    for d in seq.get("derive", []):
        env[d["name"]] = rec[d["name"]] = expr(d["expr"], env)
    names = [f["name"] for f in seq["fields"] if f["name"] in raw]
    for chk in seq.get("checks", []):
        if chk["field"] not in raw:
            continue
        checked += 1
        if chk["kind"] == "parity":
            ones = sum(sum(raw[x]) for x in chk["over"] if x in raw)
            good = env[chk["field"]] == ((ones & 1) ^ int(chk.get("odd", 0)))
            info += 1 if good else 0
        elif chk["kind"] == "crc":
            a, z = names.index(chk["from"]), names.index(chk["to"])
            data = [b for x in names[a:z + 1] for b in raw[x]]
            good = env[chk["field"]] == crc_bits(data, int(chk["poly"]), int(chk["width"]), int(chk.get("init", 0)))
            info += int(chk["width"]) if good else 0
        else:
            raise ValueError(f"unknown check kind {chk['kind']!r} (parity, crc)")
        passed += good
    info += min(STUFF_BITS, rd.removed)        # (each stuff bit is as it has to be)
    rec["ok"] = passed == checked
    # (every check held but the one bit an error flag cuts the frame at: read, its evidence as whole a frame's)
    cut = seq.get("cut")
    if cut and passed == checked - 1 and any(f["name"] == cut["field"] and env.get(f["name"]) != int(f["expect"])
                                             for f in seq["fields"] if "expect" in f):
        rec["error"] = cut["error"]
    return rec, rd.pos - pos, passed, checked, info


def _active_bits(bits: np.ndarray, a: int, b: int, run: int = 16) -> int:
    """Bits in [a, b) outside constant runs of `run` or more (idle, line resets)."""
    x = bits[a:b]
    if len(x) == 0:
        return 0
    chg = np.flatnonzero(np.diff(x)) + 1
    edges = np.concatenate(([0], chg, [len(x)]))
    lens = np.diff(edges)
    return int(lens[lens < run].sum())


def _active_bits_in(bits: np.ndarray, bounds, run: int = 16) -> int:
    """_active_bits summed over frames [a, b) (sorted, apart), at once."""
    if not len(bounds):
        return 0
    bd = np.asarray(bounds, np.int64).reshape(-1, 2)
    a, b = bd[:, 0], bd[:, 1]
    chg = np.flatnonzero(np.diff(bits)) + 1
    cuts = K.unique_ints(np.concatenate((chg, a, b)))
    seg_s, seg_e = cuts[:-1], cuts[1:]
    k = np.searchsorted(a, seg_s, side="right") - 1
    inside = (k >= 0) & (seg_s < b[np.maximum(k, 0)])
    lens = (seg_e - seg_s)[inside]
    return int(lens[lens < run].sum())


def _refined_bitrate(nb, spans) -> float:
    """Bit rate from the decoded frames: samples from SOF to the last edge inside
    each frame over the bits between them (the block estimate is coarse at a few
    samples per bit)."""
    bits_n = samples = 0
    for a, k in spans:
        x = nb.bits[a:a + k]
        chg = np.flatnonzero(np.diff(x)) + 1
        if len(chg):
            j = int(chg[-1])
            bits_n += j
            samples += int(nb.t[a + j] - nb.t[a])
    return nb.rate * bits_n / samples if samples else nb.bitrate()


STUFF_BITS = 8             # a frame's stuff bits counted as evidence, a bit each, up to so many
SCAN_MIN_PERIOD = 4       # samples: a clock this slow at least for a scan to read its lines' fields


class DeclarativePlugin:
    @property
    def _ext(self) -> dict:
        return {"external": True} if self.external else {}

    def __init__(self, spec: dict, path: str = ""):
        self.spec = spec
        self.path = path
        p = spec["plugin"]
        self.name = p["name"]
        self.consumes = tuple(p["input"]) if isinstance(p["input"], list) else (p["input"],)
        self.edge = p.get("sample_edge")
        self.data_pins = p.get("data_pins")
        # open_tail: also take the frame a capture ended inside (no STOP); it is reported, never counted as evidence
        self.open_tail = bool(p.get("open_tail", False))
        self.external = False

    @classmethod
    def load(cls, path: Path) -> "DeclarativePlugin":
        # the definition's name under decl/ (provenance in the output; never a local absolute path)
        name = path.relative_to(HERE).as_posix() if path.is_relative_to(HERE) else path.name
        return cls(defs.read(path, "protocol"), name)

    # ---------------- word-based ----------------
    def _words(self, fr, row, size: int | None = None):
        size = size or int(self.spec["word"]["bits"])
        return typed.words(fr, size, row), size

    def _more_after(self, fr, lens, keep, fits):
        """The frames of the length rule, with those a few bits longer (`length`) whose last word's field says `value`:
        where `frames` of them at least do, nine of ten of that length, and `plain` of all the frames fit without, or
        `asked` of those say in their first word (`same`) what each of (nearly) all these does."""
        rule = self.spec["frame"]["more_after"]
        size = int(self.spec["word"]["bits"])
        field = next(f for f in self.spec["word"]["fields"] if f["name"] == rule["field"])
        n = lens[keep]
        longer = np.flatnonzero(_lengths_ok(rule["length"], n) & ~fits)
        if len(longer) < rule["frames"]:
            return fits
        first = np.asarray(fr.bounds, np.int64).reshape(-1, 2)[keep, 0]

        def words(at):
            w = np.asarray(fr.source.bits[0])[at[:, None] + np.arange(size)].astype(np.int64)
            return (w << np.arange(size - 1, -1, -1)).sum(1)
        said = _field_arr(words(first[longer] + (n[longer] // size - 1) * size), field["bits"]) == rule["value"]
        if said.sum() < rule["frames"] or 10 * said.sum() < 9 * len(said):
            return fits
        if fits.mean() < rule["plain"]:
            plain, times = np.unique(_field_arr(words(first[fits]), rule["same"]), return_counts=True)
            same = np.isin(_field_arr(words(first[longer]), rule["same"]), plain[times >= rule["asked"]])
            if 10 * same.sum() < 9 * len(same):
                return fits
        fits = fits.copy()
        fits[longer[said]] = True
        return fits

    def _run_words(self, c, fr, g):
        sb = fr.source
        sp = self.spec
        tail = bool(getattr(fr, "open_tail", False))
        whole_fr, fr = fr, fr.closed()       # the evidence: closed frames only (the adapter sees the open one)
        lens = np.diff(fr.bounds, axis=1).ravel()
        keep = lens > 0
        if not keep.any() and not tail:
            return []
        rule = sp["frame"]["length"]
        # the bits of a word the hints give this protocol's bus (an SPI's word_bits: staged.spi_given): its words of
        # that size, its frames whole words of it
        size_given = (getattr(sb, "words_given", None) or {}).get(self.name)
        if size_given:
            rule = f"{size_given}n"
        fits = _lengths_ok(rule, lens[keep])
        if "more_after" in sp["frame"]:
            fits = self._more_after(fr, lens, keep, fits)
        # the length rule asked of the frames the capture holds whole, where it holds any (a select's window or a
        # burst it starts or ends in holds a part of its transfer, its length no sign of how it was read: the Rust
        # core's whole_bytes, its windows not cut)
        cut = getattr(fr, "cut", None)
        whole = ~cut[keep] if cut is not None and len(cut) == len(keep) and not cut[keep].all() else slice(None)
        fit = float(fits[whole].mean()) if len(fits) else 0.0
        fit_evidence = fit
        if sp.get("score", {}).get("count_frames"):
            # each fitting frame is evidence of its own: one frame fits a length rule by chance (1/8 for "8n"), k frames
            # all by chance only (1/8)^k - so one CS window holding a whole other bus does not tie with the real framing
            fit_evidence *= 1 - _chance(rule) ** int(fits[whole].sum())
        if self.name == "spi":
            # (a transfer begun before the capture: its words from its end)
            whole_fr = fr = typed.spi_frames(fr)
        checks = [f for f in sp["word"].get("fields", []) if "expect" in f]
        rows = range(len(sb.data)) if sp["frame"].get("per_data_pin") else [0]
        records, n_words, check_hits, check_total = [], 0, 0, 0
        per_pin = {}
        for row in rows:
            w, size = self._words(fr, row, size_given)
            vals, fof = w.values, w.frame_of
            n_words += len(vals)
            for f in checks:
                got = _field_arr(vals, f["bits"])
                check_hits += int(np.sum(got == int(f["expect"])))
                check_total += len(got)
            per_pin[sb.data[row]] = (vals, fof)
        first_fields = sp["frame"].get("first", [])
        rest = sp["frame"].get("rest")
        byte_field = {f["name"]: f["bits"] for f in sp["word"].get("fields", [])}
        vals0, fof0 = per_pin[sb.data[0]]
        nfr = len(fr.bounds)

        def by_frame(vals, fof):
            """Each frame's words: slices when the words are in frame order (as words() gives them)."""
            if len(fof) and np.all(np.diff(fof) >= 0):
                cut = np.searchsorted(fof, np.arange(nfr + 1))
                return lambda i: vals[cut[i]:cut[i + 1]]
            return lambda i: vals[fof == i]
        of0 = by_frame(vals0, fof0)
        # the fields the records take, over all the words at once (a long capture has millions of words)
        src_arr = lambda vals, name: _field_arr(vals, byte_field[name]) if name in byte_field else vals  # noqa: E731
        if rest and sp["frame"].get("per_data_pin") and size_given:
            # (the transfers' bytes as on the wire, whatever the words' size)
            rest_of = {}
            for row in rows:
                wb = typed.words(fr, 8, row)
                rest_of[sb.data[row]] = by_frame(wb.values.astype(np.uint8), wb.frame_of)
        elif rest and sp["frame"].get("per_data_pin"):
            rest_of = {pin: by_frame((src_arr(vals, rest["from"]) & 0xFF).astype(np.uint8), fof)
                       for pin, (vals, fof) in per_pin.items()}
        elif rest:
            rest_of = by_frame(src_arr(vals0, rest["from"]), fof0)
        recorded = [(f, by_frame(_field_arr(vals0, f["bits"]) == int(f["expect"]), fof0))
                    for f in checks if f.get("record")]
        for i, (a, b) in enumerate(fr.bounds.tolist()):
            ws = of0(i)
            if len(ws) == 0:
                continue
            rec = {"start": int(sb.t[a + (fr.skip if i == 0 else 0)]), "end": int(sb.t[max(a, b - 1)])}
            src = lambda v, name: _field(int(v), byte_field[name]) if name in byte_field else int(v)  # noqa: E731
            for f in first_fields:
                v = _field(src(ws[0], f.get("from", "")), f["bits"]) if f.get("from") else _field(int(ws[0]), f["bits"])
                if "enum" in f:
                    v = f["enum"].get(str(v), v)
                rec[f["name"]] = v
            if rest:
                start = 1 if first_fields else 0
                if sp["frame"].get("per_data_pin"):
                    for pin in per_pin:
                        rec[pin] = rest_of[pin](i).tobytes().hex()
                else:
                    rec[rest["name"]] = rest_of(i)[start:].tolist()
            for f, of in recorded:
                rec[f["name"]] = of(i).tolist()
            records.append(rec)
        sc = sp.get("score", {})
        check_rate = check_hits / check_total if check_total else 1.0
        cw = float(sc.get("check_weight", 0.2))
        clk = c.sv.clocks[sb.clock].clock_score
        # a bus claim is only as strong as its weakest assigned data pin
        # (quiet_data: with a select framing the transfers, how few times a line changes is what was sent, no doubt of
        # its being data - a register read is mostly zeros - and how much was read is counted by its words)
        rels = [c.sv.pairs[(sb.clock, d)] for d in sb.data]
        quiet = bool(sc.get("quiet_data")) and sb.select
        pair = float(np.min([r.keeps if quiet else r.data_score for r in rels]))
        clk, pair = view_clk_pair(c, sb, clk, pair)
        # (a select's windows cutting the clock into whole words say as much as a data line of them: a register read is
        # two or three bytes. Less so the more surely a line of the bus is left out, not at all from FRAMED_PART - the
        # Rust core's spi quantity)
        framed = len(vals0) * max(0.0, 1.0 - _left_out(c, fr, sb) / FRAMED_PART) if sc.get("count_frames") and sb.select \
            else 0.0
        from . import methods
        evidence = {"protocol": self.name, "fit": fit, "fit_evidence": fit_evidence, "rule": rule,
                    "fits": int(fits.sum()), "frames": int(keep.sum()), "check_rate": check_rate,
                    "check_hits": check_hits, "check_total": check_total, "check_weight": cw, "words": n_words + framed,
                    "evidence_scale": sc.get("evidence_scale", 8), "clk": clk, "pair": pair,
                    "delimiter": fr.delimiter,
                    # the material itself, for a swapped step that counts its evidence otherwise
                    "frames_obj": fr, "bits": sb, "survey": c.sv, "spec": sp,
                    **{k: sc[k] for k in ("count", "chance", "above", "soft") if k in sc}}
        score = methods.get("frame_score", frame_score)(evidence)
        # evidence terms the core provides by name (not protocol code)
        terms = sc.get("terms", [])
        if "select_boundary" in terms and sb.select:
            from .survey import better_relation, clock_info
            view = getattr(sb, "view", c.cap)
            # (once a view, clock and select: a parallel bus's groups asked it hundreds of times - a Z80's capture)
            memo = _memo(c)
            key = ("select_boundary", _view_id(memo, view), sb.clock, sb.select)
            if key not in memo:
                ci = clock_info(view, c.sv.features[sb.clock])
                memo[key] = better_relation(view, ci, sb.select).boundary if ci else 0.0
            b = memo[key]
            score *= b
            evidence["select_boundary"] = b
            # a select moves for its transfers: a line with many selections holding none (a random line, one of
            # whose windows held all of a JTAG's scans by chance: 2026-11-21, synth-protocols-534) is no select
            # (its windows at either level that hold any change of the clock, those the capture cuts too, however few:
            # the Rust core's select_used - a random line's three windows, one holding all of a TDM bus's clock, read
            # as its select with 801 bytes in one frame, audio-98 + bounce:0.1, rust plan notes §77)
            sch = c.cap.channel(sb.select)
            st, ln, lv = sch.runs(c.cap.n_samples)
            ce = np.asarray(c.cap.channel(sb.clock).edges)
            held = (np.searchsorted(ce, st + ln) - np.searchsorted(ce, st)) > 0
            # (windows shorter than a clock period holding none are the line's bounces or spikes, not selections)
            ck = c.sv.clocks.get(sb.clock)
            real = held | (ln >= (ck.period if ck is not None and ck.period else 0))
            # (the level whose windows hold the clock the most often: the active one; crosstalk's pulses cut the idle
            # level into hundreds of windows, a few of them reaching into transfers: 2026-11-21, protomix-14 xtalk)
            best = max(((int(held[lv == L].sum()), int(((lv == L) & real).sum())) for L in (0, 1)),
                       key=lambda x: (x[0] / max(1, x[1]), x[0]))
            used, windows = best
            if used < SELECT_USED * windows:
                score *= used / (SELECT_USED * windows)
                evidence["select_used"] = used / windows
        if "single_window" in terms and sb.select and getattr(fr, "lone", None) is not None:
            # a select framing the traffic in one window alone, not snug round it at both ends: a line changing once
            # before the traffic and once after (typed.frames_select's `lone`; the Rust core's spi single_window)
            score *= fr.lone
            evidence["single_window"] = fr.lone
        if "degenerate" in terms:
            # a bus is suspicious only if every data pin is dominated by one value
            # (a flash MISO idles at 0xFF most of the time; that is normal)
            def varied(vals):
                top = np.bincount(vals.astype(np.int64)).max() / len(vals) if len(vals) >= 4 else 0.0
                return 1.0 if top <= 0.5 else max(0.05, 1 - (top - 0.5) / 0.5)
            pins = [vals for vals, _ in per_pin.values()]
            if sc.get("degenerate") == "pooled":
                # (the pins' words together, and half the score at most: a short exchange is mostly one value - a
                # register read's dummies, a write of zeros - on a bus its frames tell; the Rust core's spi)
                # (0xFF is what a line says that has nothing to say - an SD card's bus, a flash's while it is asked:
                # what is said between counts, the more of it the more)
                every = np.concatenate(pins) if pins else np.zeros(0, np.int64)
                said = every[every != IDLE_WORD]
                if 2 * len(said) >= len(every):
                    said = said[:0]
                share = varied(said) * (1 - np.exp(-len(said) / SAID_SCALE)) if len(said) else 0.0
                score *= 0.5 + 0.5 * max(varied(every), share) if pins else 0.5
            else:
                score *= max((varied(v) for v in pins), default=0.0)
        if "divided" in terms:
            # a data pin whose runs are of one length for each level is the clock divided (a counter's bit, a pulse
            # train in step with the clock: 0x33 in every byte), no data: the reading as sure as its least pin
            # (scoring.divided, a bit the median between sampling edges; the Rust core's spi `divided`, rust plan
            # notes §79)
            view = getattr(sb, "view", c.cap)
            unit = float(np.median(np.diff(np.asarray(sb.t, np.float64)))) if len(sb.t) >= 2 else 0.0
            dv = min((divided(view.channel(d).edges, unit, c.cap.channel(d).edges) for d in sb.data), default=1.0)
            if dv < 1.0 and not (fr.delimiter == "startstop" and word_after_word(view.channel(sb.data[0]), sb.t, size)):
                score *= dv
                evidence["divided"] = dv
        if "static_data" in terms:
            # every word one value on every data pin (an I2C "general call writing 0x00", or reads of 0xff from 127
            # NACKed, over and over: a data line held low or high while a clock runs - sigrok-dumps' hp53131a, a GPIB
            # handshake; mrf24j40, an SPI's CS and an interrupt line): nothing read
            vals = [v for v, _ in per_pin.values() if len(v)]
            def one(v):
                # (that value all 0s or all 1s: a line held low or high. A device polled for one register gives one
                # value too, and is read: the h417 captures)
                # (all 1s of the word's own width: 0x1FF for I2C's 9 bits. 0x0FF there is a byte 0x7F and a NACK, a
                # value a device gives, not a line held: synthetic reads of 0x3F unanswered were missed by it)
                vals_, cnt = np.unique(v, return_counts=True)
                top = int(vals_[np.argmax(cnt)])
                return cnt.max() >= STATIC_SHARE * len(v) and top in (0, (1 << size) - 1)
            if vals and all(one(v) for v in vals) and sum(len(v) for v in vals) >= 4:
                score *= STATIC_DATA
                evidence["static_data"] = True
        if "single_frame_penalty" in terms and fr.delimiter == "gap" and int(keep.sum()) <= 1 + _cut_frames(fr, keep):
            # a lone burst, beside the pieces the capture's ends cut (no framing of their own): a free clock's run
            # through the capture, split in a view that took a few of its pulses out, framed as a whole burst
            # between two cut ones (protocols-317 + bounce:0.1's 1 MHz decoy clock reading SD's CMD line at 0.81, a
            # rival to the SD bus; the Rust core's spi reads it as one burst, SINGLE_BURST: rust plan notes §87)
            score *= 0.5
        if "startstop_clearance" in terms:
            cl = startstop_clearance(evidence)
            if cl is not None:
                score *= cl
                evidence["startstop_clearance"] = cl
        if "bus_free" in terms:
            fb = bus_free(evidence)
            if fb is not None:
                score *= fb
                evidence["bus_free"] = fb
        held = data_held(evidence) if "data_held" in terms else None
        if held and min(held.values()) < 1.0:
            # (the reading as sure as its least held line; the lines' shares kept for staged's reading without it)
            score *= min(held.values())
            evidence["data_held"] = min(held.values())
        if "clock_rests" in terms:
            r = clock_rests(evidence)
            if r is not None and r < 1.0:
                score *= r
                evidence["clock_rests"] = r
        if "data_once_a_bit" in terms:
            # a data line changing about twice a bit inside the frames is a clock, not data on this clock's edge
            r = data_per_bit(evidence)
            if r is not None:
                evidence["data_per_bit"] = r
                score *= float(np.clip(2 - r, 0, 1))
        if "max_clock_hz" in terms:
            # the clock in the frames as read, and the line as captured (its dominant period: an input view, as
            # I2C's spike filter, thins a clock too fast for the protocol into a slower-looking one)
            hz = clock_hz(evidence)
            ci = c.sv.clocks.get(sb.clock)
            raw = float(c.cap.rate) / ci.period if ci is not None and ci.period else None
            fastest = max((h for h in (hz, raw) if h is not None), default=None)
            if fastest is not None and fastest > float(sc.get("max_clock_hz", 5e6)):
                score = 0.0                       # no bus of this protocol runs this fast
        roles = {sp["roles"]["clock"]: sb.clock}
        if sb.select and "select" in sp["roles"]:
            roles[sp["roles"]["select"]] = sb.select
        names = sp["roles"]["data"]
        for i, d in enumerate(sb.data):
            roles[names[i] if isinstance(names, list) and i < len(names) else f"{names}{i}"] = d
        m = {"length_fit": fit, "check_rate": check_rate, "words": n_words, "frames": int(keep.sum()), "clk": clk, "pair": pair,
             **({"select_boundary": evidence["select_boundary"]} if "select_boundary" in evidence else {}),
             **({"single_window": evidence["single_window"]} if "single_window" in evidence else {}),
             **({"divided": evidence["divided"]} if "divided" in evidence else {})}
        if sp["frame"].get("tells_fit"):
            # the frames of the length rule, beside the frames: how much of what it framed the reading read
            # (decode.read_fit). Of the frames the capture holds whole (frames_whole): a select's window or a burst
            # the capture cuts holds a part of its transfer, its length no sign of how it was read (SPI)
            cut = getattr(fr, "cut", None)
            if cut is not None and len(cut) == len(keep):
                whole = ~cut[keep]
                m["frames_whole"] = int(whole.sum())
                m["frames_fit"] = int(fits[whole].sum())
            else:
                m["frames_fit"] = int(fits.sum())
            cov = startstop_coverage(whole_fr, getattr(sb, "view", c.cap))
            if cov is not None:
                m["bit_coverage"] = cov
        node = Node(self.name, {"sample_edge": sb.sample_edge, "declared": self.path, **self._ext}, roles,
                    Stream("records", records), m, layer_score=score, total=score)
        if held:
            node.held = held
        # (what its quantity was counted of: staged._as_whole)
        node.counted = (n_words, len(vals0), framed, float(evidence["evidence_scale"]))
        return [node]

    # ---------------- layout-based ----------------
    def _layouts(self):
        """Exact lengths (bits = 53 or [52, 53]) and length rules (bits = "38n+15", with min_bits)."""
        exact, rules = {}, []
        for L in self.spec["layout"]:
            b = L["bits"]
            if isinstance(b, str):
                rules.append(L)
            else:
                for n in (b if isinstance(b, list) else [b]):
                    exact[int(n)] = L
        return exact, rules

    def _run_layout(self, c, fr, g):
        sb = fr.source
        sp = self.spec
        exact, rules = self._layouts()

        def layout(n):
            return exact.get(n) or next((L for L in rules if n >= int(L.get("min_bits", 0)) and _length_ok(L["bits"], n)),
                                        None)

        reframe = sp.get("frame", {}).get("reframe")
        views = REFRAMERS[reframe](fr, c.cap) if reframe else [fr.bounds.tolist()]
        best = None
        bits = sb.bits[0]
        ends = bool(self.spec.get("frame", {}).get("ends"))
        for frames in views:
            delimited = isinstance(frames, Delimited)
            recs, checked, passed, matched, checked_frames, explained = [], 0, 0, 0, 0, 0
            # frames of one length and layout read together (a matrix of their bits), the others one by one
            rows: list = [None] * len(frames)
            groups: dict = {}
            for i, fr_ in enumerate(frames):
                a, b = fr_[0], fr_[1]
                skip = fr_[2] if len(fr_) > 2 else ()      # glitch clocks dropped (a reframer's repair)
                ins = fr_[3] if len(fr_) > 3 else ()       # clocks lost between samples, restored: (at, bit, tick)
                L = layout(b - a - len(skip) + len(ins))
                if L is None or (delimited and L.get("undelimited_only")):
                    continue
                if skip or ins or "repeat" in L:
                    rows[i] = (L, None)
                else:
                    groups.setdefault(b - a, (L, []))[1].append(i)
            for n, (L, idx) in groups.items():
                starts = np.asarray([frames[i][0] for i in idx], np.int64)
                M = bits[starts[:, None] + np.arange(n)[None, :]].astype(np.int64)
                vals = {}
                for fld in L["fields"]:
                    w = fld["width"]
                    vals[fld["name"]] = M[:, fld["at"]:fld["at"] + w] @ (1 << np.arange(w - 1, -1, -1, dtype=np.int64))
                q = L.get("unanswered_if_ones")
                unans = M[:, q[0]:q[1] + 1].all(axis=1) if q else np.zeros(len(idx), bool)
                goods = []
                for chk in L.get("checks", []):
                    if chk["kind"] == "parity":
                        lo, hi = chk["over"]
                        goods.append(M[:, chk["bit"]] == ((M[:, lo:hi + 1].sum(axis=1) & 1) ^ int(chk.get("odd", 0))))
                    elif chk["kind"] == "equal":     # one run of bits repeats another (an echo)
                        (a0, a1), (b0, b1) = chk["a"], chk["b"]
                        goods.append((M[:, a0:a1 + 1] == M[:, b0:b1 + 1]).all(axis=1))
                    else:
                        raise ValueError(f"unknown layout check kind {chk['kind']!r} (parity, equal)")
                for k, i in enumerate(idx):
                    rows[i] = (L, (vals, k, bool(unans[k]), [bool(g[k]) for g in goods]))
            for i, row in enumerate(rows):
                if row is None:
                    continue
                L, got = row
                fr_ = frames[i]
                a, b = fr_[0], fr_[1]
                skip = fr_[2] if len(fr_) > 2 else ()
                ins = fr_[3] if len(fr_) > 3 else ()
                matched += 1
                explained += b - a
                rec = {"start": int(sb.t[a]), **L.get("const", {})}
                if L.get("keep_span"):                   # the frame's sampling edges, for an adapter that reads more
                    rec["_span"] = (int(a), int(b), tuple(skip), tuple(ins))
                if skip:
                    rec["repaired"] = len(skip)
                if ins:
                    rec["restored"] = len(ins)
                if ends:
                    rec["end"] = int(sb.t[b - 1])
                if got is None:                          # one by one
                    f = bits[a:b].astype(np.int64)
                    if skip:
                        f = np.delete(f, [x - a for x in skip])
                    for at, bit, _ in ins:
                        f = np.insert(f, at, bit)
                    fv = {fld["name"]: _int_bits(f[fld["at"]:fld["at"] + fld["width"]]) for fld in L["fields"]}
                    q = L.get("unanswered_if_ones")
                    unanswered = bool(q and f[q[0]:q[1] + 1].all())
                    goods = []
                    for chk in L.get("checks", []):
                        if chk["kind"] == "parity":
                            lo, hi = chk["over"]
                            goods.append(int(f[chk["bit"]]) == (_parity(f[lo:hi + 1]) ^ int(chk.get("odd", 0))))
                        elif chk["kind"] == "equal":
                            (a0, a1), (b0, b1) = chk["a"], chk["b"]
                            goods.append(bool(np.array_equal(f[a0:a1 + 1], f[b0:b1 + 1])))
                        else:
                            raise ValueError(f"unknown layout check kind {chk['kind']!r} (parity, equal)")
                    if "repeat" in L:            # words of one width at a fixed pitch (a burst)
                        r = L["repeat"]
                        k = (b - a - len(skip) - int(r["at"]) - int(r.get("tail", 0))) // int(r["every"])
                        rep_vals = [_int_bits(f[r["at"] + r["every"] * j:r["at"] + r["every"] * j + r["width"]])
                                    for j in range(k)]
                else:
                    vals, k, unanswered, goods = got
                    fv = {name: int(v[k]) for name, v in vals.items()}
                for fld in L["fields"]:
                    v = fv[fld["name"]]
                    if "enum" in fld:
                        v = fld["enum"].get(str(v), v)
                    rec[fld["name"]] = v
                if got is None and "repeat" in L:
                    rec[L["repeat"]["name"]] = rep_vals
                if unanswered:                           # the answer's bits all 1: the line left released
                    rec["answered"] = False          # what the answer carries is not there
                    rec["ok"] = False
                    for fld in L["fields"]:
                        if fld["at"] + fld["width"] - 1 >= L["unanswered_if_ones"][0]:
                            rec[fld["name"]] = None
                    recs.append(rec)
                    continue
                if L.get("checks"):
                    checked_frames += 1
                checked += len(goods)
                passed += sum(goods)
                rec["ok"] = bool(all(goods))
                recs.append(rec)
            key = passed
            if best is None or key > best[0]:
                inside = sum(f_[1] - f_[0] for f_ in frames) if isinstance(frames, Delimited) else None
                best = (key, recs, checked, passed, matched, len(frames), checked_frames, explained, inside)
        _, recs, checked, passed, matched, total, checked_frames, explained, inside = best
        if matched < 2:
            return []
        parity = passed / checked if checked else 0.0
        total_bits = inside or int(np.diff(fr.bounds, axis=1).sum()) or 1
        cover = min(1.0, explained / total_bits)
        # the checked frames are the evidence; frames of a known structure only add coverage. Frames its own START and
        # STOP delimit are the same whatever view of the lines reads them, so what it read is counted by them too: a
        # view that drops a fast clock's short highs as glitches cuts the frames it cannot read shorter, and the bits
        # it explains look more of what is inside (the V203's target_info: 311 of 328 read and 0.993 of the bits, where
        # the lines as they are read 318 and 0.979)
        held = min(cover, matched / total) if inside is not None and total else cover
        score = parity ** 2 * (0.5 + 0.5 * held) * (1 - 0.5 ** (checked_frames / 2))
        roles = {sp["roles"]["clock"]: sb.clock, sp["roles"]["data"]: sb.data[0]}
        m = {"frames": total, "matched": matched, "checked_frames": checked_frames, "parity_ok": parity,
             "bit_coverage": cover}
        return [Node(self.name, {"sample_edge": sb.sample_edge, "declared": self.path, **self._ext}, roles,
                     Stream("records", recs), m, layer_score=score, total=score)]

    # ---------------- sequence ----------------
    def _run_sequence(self, c, src, g):
        """src: Frames over SyncBits (clocked) or NrzBits (async, one pin)."""
        sp = self.spec
        seqs = sp["sequence"]
        fs = sp.get("frame", {})
        scan = bool(fs.get("scan"))
        if hasattr(src, "source"):
            sb = src.source
            bits, t, bounds = sb.bits[0], sb.t, src.bounds.tolist()
        else:
            bits, t, bounds = src.bits, src.t, src.bounds.tolist()
        if scan and hasattr(src, "source"):
            # a clock of under 4 samples a period (one changing at every sample: a fast clock aliased) samples any line
            # at every sample, and a line's idles and edges read as fields: a UART's idle as MDIO's 32 ones, its
            # start bits as the start
            ck = c.sv.clocks.get(src.source.clock)
            if ck is not None and (ck.period or 0) < SCAN_MIN_PERIOD:
                return []
        recs, n_ok, n_tried, used, active = [], 0, 0, 0, 0
        tail = int(sp.get("score", {}).get("tail", 0))
        spans, rec_bits = [], []
        info = 0.0
        starts = prefix_positions(seqs, bits) if scan else None
        starts = starts.tolist() if starts is not None else None     # looked up one position at a time: bisect
        active = _active_bits_in(bits, [(a, b) for a, b in bounds if b > a])
        flag, broken, line = None if scan else seqs[0].get("error_flag"), [], bits
        bits = bits.tolist() if isinstance(bits, np.ndarray) else bits    # read bit by bit below: a list is faster
        whole = 0                                # bursts that are frames from their first clock to their last
        for a, b in bounds:
            p, used0 = a, used
            while p < b:
                if starts is not None:           # skip to the next position the fixed leading bits allow
                    i = bisect.bisect_left(starts, p)
                    if i >= len(starts) or starts[i] >= b:
                        break
                    p = int(starts[i])
                got = None
                for seq in seqs:
                    r = parse_sequence(seq, bits, p, b, fail_fast=scan)
                    if r is not None and (r[0]["ok"] or not scan):
                        got = r
                        break
                if not scan:
                    n_tried += 1
                    held = got is not None and (got[0]["ok"] or "error" in got[0])
                    if flag and not held and (z := canbus.flag_end(bits, a, b, flag)) is not None:
                        broken.append((a, b, z))
                    elif got is not None:
                        rec, k, _, _, bits_i = got
                        rec["start"], rec["end"] = int(t[a]), int(t[min(a + k, len(t)) - 1])
                        recs.append(rec)
                        rec_bits.append(bits_i if held else 0)
                        n_ok += held
                        info += bits_i if held else 0
                        used += k if held else 0
                        if held:
                            used += next((z for z in range(tail) if a + k + z >= b or bits[a + k + z] != 1), tail)
                            spans.append((a, k))
                    break
                if got is None:
                    p += 1
                    continue
                rec, k, _, _, bits_i = got
                rec["start"] = int(t[p])
                rec["end"] = int(t[min(p + k, len(t)) - 1])    # its last bit: what it covers (decode's unread)
                recs.append(rec)
                rec_bits.append(bits_i)
                n_ok += 1
                info += bits_i
                used += k
                p += k
            whole += scan and b > a and used - used0 == b - a
        if n_ok < sp.get("score", {}).get("least", 2):
            return []
        # what an error flag ended is no misreading (as many as were read: what no frame bears out is no bus's)
        excused = [(a, b) for a, b, _ in broken[:n_ok]]
        if excused:
            n_tried -= len(excused)
            active -= _active_bits_in(line, excused)
        cover = min(1.0, used / active) if active else 0.0
        # evidence quantity in bits; a scan tries many positions, so each hit
        # pays log2(positions tried per hit) (look-elsewhere correction). A hit
        # is tried right after the previous one, so the positions tried are the
        # hits plus the active bits no hit explains.
        if scan:
            tries = max(0, active - used) + n_ok
            info = max(0.0, info - n_ok * math.log2(max(1.0, tries / n_ok)))
        usual, at_usual = sp.get("score", {}), 0.0
        if "usual_rates" in usual and not hasattr(src, "source"):
            r = _refined_bitrate(src, spans)
            at_usual = usual["usual_bits"] * any(abs(r / u - 1) <= usual["usual_near"] for u in usual["usual_rates"])
        info += at_usual
        evidence = 1 - 0.5 ** (info / float(sp.get("score", {}).get("evidence_bits", 8)))
        if scan:
            score = cover * evidence
        else:
            rate = n_ok / n_tried
            score = rate ** 2 * (0.5 + 0.5 * cover) * evidence
        m = {"frames": len(bounds), "decoded": n_ok, "bit_coverage": cover, "evidence_bits": round(info, 1)}
        if not scan:
            m["ok_rate"] = n_ok / n_tried
        if hasattr(src, "source"):
            # same clock / pairing evidence as the word shape (weakest data pin)
            clk = c.sv.clocks[sb.clock].clock_score
            pair = float(min(c.sv.pairs[(sb.clock, d)].data_score for d in sb.data))
            clk, pair = view_clk_pair(c, sb, clk, pair)
            # (a data line keeping to the clock less than the protocol's data does: no reading - MDIO's, as the Rust
            # core's mdio::DATA_KEEPS: a line mostly idling high meets the preamble's ones by itself)
            # (but where each burst of the clock is a frame, whole, the frames say it: the controller puts its bits out
            # as MDC falls and the PHY as it rises, at a few samples a period at no one phase)
            if sp.get("score", {}).get("whole") and whole >= max(WHOLE_SURE, 0.9 * len(bounds)):
                pair = 1.0
            # (nor where the packets hold nearly every bit of the bus: SWDIO's host changes it at SWCLK's fall, the
            # target at its rise, about as often, and it keeps to no one phase of the clock; nor how even the clock is,
            # at a few samples a period)
            elif (filled := sp.get("score", {}).get("filled")) \
                    and sum(r["ok"] and r.get("data") is not None for r in recs) >= filled["packets"] \
                    and used >= filled["share"] * _active_bits_in(line, bounds, filled["idle"]):
                clk = pair = 1.0
            elif pair < float(sp.get("score", {}).get("data_keeps", 0.0)):
                return []
            score *= (0.5 + 0.5 * clk) * (0.5 + 0.5 * pair)
            m.update(clk=clk, pair=pair)
        if "degenerate" in sp.get("score", {}).get("terms", []):
            # a periodic line read as frames repeats one frame; real traffic varies
            held = [r for r in recs if r["ok"] or "error" in r]
            keys = [tuple(v for k, v in r.items() if k not in ("start", "end", "ok", "error")) for r in held]
            top = max(keys.count(k) for k in set(keys)) / len(keys)
            m["top_share"] = top
            if sp.get("score", {}).get("repeats") == "once" and not scan:
                # frames a check (a CRC) holds are no periodic line's whatever their repeating: a frame sent again
                # tells nothing new, so each distinct frame's bits count once
                first, info_u = set(), at_usual
                for r, b in zip(recs, rec_bits):
                    key = tuple(v for k, v in r.items() if k not in ("start", "end", "ok", "error"))
                    if (r["ok"] or "error" in r) and key not in first:
                        first.add(key)
                        info_u += b
                ev_u = 1 - 0.5 ** (info_u / float(sp.get("score", {}).get("evidence_bits", 8)))
                score *= ev_u / evidence if evidence > 0 else 0.0
                m["evidence_bits"] = round(info_u, 1)
            elif sp.get("score", {}).get("whole") and whole >= max(2, 0.9 * len(bounds)):
                pass                             # (the clock runs for the frames and stops: no periodic line's)
            else:
                score *= 1.0 if top <= 0.5 else max(0.05, 1 - (top - 0.5) / 0.5)
        if "divided" in sp.get("score", {}).get("terms", []) and hasattr(src, "source"):
            # the data line no clock divided (its runs of one length for each level, a bit the median between sampling
            # edges: a counter's bit framed as the same packet again and again, crosstalk breaking the repeats
            # degenerate counts - divclk-116 + xtalk:0.3 read as SWD; scoring.divided, rust plan notes §80)
            view = getattr(sb, "view", c.cap)
            unit = float(np.median(np.diff(np.asarray(sb.t, np.float64)))) if len(sb.t) >= 2 else 0.0
            dv = min((divided(view.channel(d).edges, unit, c.cap.channel(d).edges) for d in sb.data), default=1.0)
            if dv < 1.0:
                score *= dv
                m["divided"] = dv
        if hasattr(src, "source"):
            roles = {sp["roles"]["clock"]: sb.clock, sp["roles"]["data"]: sb.data[0]}
            params = {"sample_edge": sb.sample_edge, "declared": self.path, **self._ext}
        else:
            roles = {sp["roles"]["data"]: src.pin}
            # (the bit rate the hints give, where they do: read at it, as the Rust core tells it)
            rate = src.bitrate() if getattr(src, "given_rate", False) else _refined_bitrate(src, spans)
            params = {"declared": self.path, "idle": src.idle, "bitrate": rate, **self._ext}
        return [Node(self.name, params, roles, Stream("records", recs), m, layer_score=score, total=score,
                     broken=[{"s": int(t[a]), "e": int(t[z]), **canbus.broken_in(bits[a:z])} for a, _, z in broken])]

    def run(self, c, fr, g):
        if "sequence" in self.spec and not hasattr(fr, "source"):
            nodes = self._run_sequence(c, fr, g)
            adapt = ADAPTERS.get(self.name)
            return [adapt(c, fr, n) for n in nodes] if adapt else nodes
        sb = fr.source
        if self.edge and sb.sample_edge != self.edge:
            return []
        if self.data_pins and len(sb.data) != self.data_pins:
            return []
        lim = self.spec.get("plugin", {}).get("clock_hz")
        if lim:
            # a protocol whose clock keeps to a range (PS/2's 10-16.7 kHz): a clock far out of it is not tried at all
            ci = c.sv.clocks.get(sb.clock)
            hz = float(c.cap.rate) / ci.period if ci is not None and ci.period else None
            if hz is not None and not float(lim[0]) <= hz <= float(lim[1]):
                return []
        if "sequence" in self.spec:
            nodes = self._run_sequence(c, fr, g)
        else:
            nodes = self._run_layout(c, fr, g) if "layout" in self.spec else self._run_words(c, fr, g)
        if self.name == "swd":
            # SWDIO just before each rise: what the host latches, wherever the target drives its next bit from the rise
            # itself (its changes on the rise's own sample) and the host its own from the fall. The better reading kept
            ch = getattr(sb, "view", c.cap).channel(sb.data[0])
            early = ((ch.initial + np.searchsorted(ch.edges, sb.t, side="left")) & 1).astype(np.uint8)[None, :]
            if not np.array_equal(early, sb.bits):
                before = replace(fr, source=replace(sb, bits=early))
                if hasattr(sb, "view"):
                    before.source.view = sb.view
                other = self._run_sequence(c, before, g)
                if max((n.total for n in other), default=0.0) > max((n.total for n in nodes), default=0.0):
                    nodes, fr, sb = other, before, before.source
        adapt = ADAPTERS.get(self.name)
        nodes = [adapt(c, fr, n) for n in nodes] if adapt else nodes
        if self.name != "swd":
            return nodes
        for n in nodes:
            # packets a chip select frames are an SPI's bytes, read so by chance (an SD card's commands)
            spans = [(x["start"], x["end"]) for x in n.output.items]
            if len(spans) >= 3 and selected(c.cap, spans, (sb.clock, sb.data[0])):
                n.metrics["selected"] = SWD_SELECTED
                n.layer_score *= SWD_SELECTED
                n.total *= SWD_SELECTED
            # nor does a target answer anything but the DPIDR's read after a line reset
            lost = swd_connect.after_resets(sb.bits[0], sb.t, n.output.items)
            if lost > SWD_LOST:
                n.metrics["after_resets"] = lost
                kept = max(0.05, 1 - (lost - SWD_LOST) / 0.4)
                n.layer_score *= kept
                n.total *= kept
        return self._swd_tries(c, sb, fr.bounds.tolist(), nodes)

    def _swd_tries(self, c, sb, bounds, nodes):
        """A debugger's tries to connect that no target answers (swd_connect): among the packets of those it does, or,
        with none, SWD by themselves."""
        got, switches = swd_connect.tries(sb.bits[0], sb.t)
        met = swd_connect.met(sb.bits[0], sb.t)
        if any(x["start"] not in {m["start"] for m in met} for n in nodes for x in n.output.items):
            met = []                                                    # (more than connections)
        if not got and not met:
            return nodes
        # (how SWDIO keeps to the clock is not asked: a line that rests for most of it has few changes to tell it by)
        score = swd_connect.alone(len(got), switches, _active_bits_in(sb.bits[0], bounds, 8),
                                  met)
        # (a few packets may be read by chance in the switches and the tries)
        if nodes and max(n.total for n in nodes) >= score:
            for n in nodes:
                rows = n.output.items
                rows += [x for x in got if all(x["end"] < r["start"] or x["start"] > r["end"] for r in rows)]
                rows.sort(key=lambda r: r["start"])
            return nodes
        if score <= 0:
            return []
        m = {"tries": len(got), "switches": switches}
        if met:
            got = sorted([*got, *met], key=lambda r: r["start"])
        return [Node(self.name, {"sample_edge": sb.sample_edge, "declared": self.path, **self._ext},
                     {"swclk": sb.clock, "swdio": sb.data[0]}, Stream("swd.packets", got), m, layer_score=score,
                     total=score)]


def load_dir(root: Path) -> list[DeclarativePlugin]:
    """The protocol definitions at the top of a definitions directory added from outside (wireskein.plugins.add_definitions);
    each marked external, its provenance the directory's name and the file's."""
    out = []
    for p in sorted(Path(root).glob("*.toml")):
        plug = DeclarativePlugin(defs.read(p, "protocol"), f"{Path(root).name}/{p.name}")
        plug.external = True
        out.append(plug)
    return out


def load_all(names: list[str] | None = None) -> list[DeclarativePlugin]:
    out = []
    for p in sorted(HERE.glob("*.toml")):
        if names is None or p.stem in names:
            out.append(DeclarativePlugin.load(p))
    return out


# ---- output adapters: shape the generic records like the hand-written plugins' outputs ----

def _adapt_i2c(c, fr, n):
    # the transactions as the checks read them, from all frames (an open last one: complete=False, pending_bits)
    # SCL from the view the bits were read from (a deglitched one, when it was)
    view = getattr(fr.source, "view", c.cap)
    scl = view.channel(fr.source.clock)
    items = typed.i2c_from_words(fr, typed.words(fr, 9), scl)
    for at in view.meta.get("i2c_restored", []):          # a clock restored (timing.i2c_restore): told on its own
        for x in items:
            if x.get("start", 0) <= at <= x.get("end", -1):
                x.setdefault("restored", []).append(int(at))
    n.output = Stream("i2c.transactions", items)
    return n


def _adapt_spi(c, fr, n):
    sb = fr.source
    lines = {pin: [np.frombuffer(bytes.fromhex(r[pin]), dtype=np.uint8).astype(np.int64) for r in n.output.items]
             for pin in sb.data}
    first = np.concatenate(lines[sb.data[0]]) if lines[sb.data[0]] else np.zeros(0, np.int64)
    clk_lv = c.sv.features[sb.clock].idle_level or 0
    want = 1 if sb.sample_edge == "rise" else 0
    n.metrics["mode"] = clk_lv * 2 + (0 if (want == 1) != bool(clk_lv) else 1)
    n.params.update(bit_order="msb", delimiter=fr.delimiter)
    # (the select's active level, where a select frames the transfers: as the Rust core's)
    if sb.select and fr.active is not None:
        n.params["cs_active"] = int(fr.active)
    size = (getattr(sb, "words_given", None) or {}).get("spi")
    if size:
        n.params["word_bits"] = int(size)
        if size == 9 and len(sb.data) == 1:
            n.params["dc"] = "first_bit"         # (a display on three wires: export.first_bit_dc)
    roles = {"clk": sb.clock, **({"cs": sb.select} if sb.select else {})}
    for i, d in enumerate(sb.data):
        roles[f"data{i}"] = d
    n.roles = roles
    if not sb.select:
        n.metrics["cs"] = 1.0
    n.output = Stream("bytes", {"lines": lines, "value": first, "start": np.zeros(len(first), np.int64)}, meta={"framed": True})
    return n


def _adapt_rvswd(c, fr, n):
    tx = []
    for r in n.output.items:
        if "data" not in r:                  # structure-only layouts carry no fields
            continue
        x = {"t": r["start"], **({"e": r["end"]} if "end" in r else {}), "op": r.get("op", "R"), "addr": r.get("addr"), "data": r["data"],
             "status": r.get("status", 0), "ok": r["ok"], "form": r.get("form", "short"),
             **({"answered": False} if r.get("answered") is False else {})}
        if "_span" in r:
            x["_span"] = r["_span"]                  # the frame's details are read when it is exported
        tx.append(x)
    n.output = Stream("dmi", tx)
    return n


def _adapt_swd(c, fr, n):
    n.output = Stream("swd.packets", [r for r in n.output.items if r["ok"]])
    return n


def _adapt_mdio(c, fr, n):
    rows = [r for r in n.output.items if r["ok"]]
    for r in rows:
        if r.pop("none", None) is not None:
            r["answered"] = False                      # a read no PHY answers: the pull-up's ones
    n.output = Stream("mdio.frames", rows)
    return n


def _adapt_can(c, fr, n):
    n.output = Stream("can.frames", n.output.items)
    return n


ADAPTERS = {"i2c": _adapt_i2c, "spi": _adapt_spi, "rvswd": _adapt_rvswd, "swd": _adapt_swd, "mdio": _adapt_mdio, "can": _adapt_can}
