"""Kernel API: the batch numeric primitives analyzers are built from.

Analyzers and plugins call them with whole arrays, never per edge: the
per-edge work stays in numpy (docs/design.ja.md §2), and these are the named
primitives a native engine would provide.
"""

from __future__ import annotations

import hashlib

import numpy as np


def unique_ints(x: np.ndarray) -> np.ndarray:
    """np.unique of integers, by a sort: numpy 2's np.unique hashes, a hundred times slower on 500k sorted runs of
    sample positions (2026-11-21: 3 s of a 64 KiB read's analysis)."""
    y = np.sort(np.asarray(x), kind="stable")
    if len(y) < 2:
        return y
    return y[np.concatenate(([True], y[1:] != y[:-1]))]


def in_sorted(x: np.ndarray, table: np.ndarray) -> np.ndarray:
    """np.isin(x, table) for a sorted table, by binary search (np.isin sorts or hashes both)."""
    table = np.asarray(table)
    if not len(table):
        return np.zeros(len(x), bool)
    j = np.minimum(np.searchsorted(table, x), len(table) - 1)
    return table[j] == x


def level_at(edges: np.ndarray, initial: int, pos: np.ndarray) -> np.ndarray:
    n = np.searchsorted(edges, pos, side="right")
    return (initial ^ (n & 1)).astype(np.int8)


def runs(edges: np.ndarray, initial: int, n_samples: int):
    bounds = np.concatenate(([0], edges, [n_samples]))
    start = bounds[:-1]
    length = np.diff(bounds)
    level = (initial ^ (np.arange(len(start)) & 1)).astype(np.int8)
    return start, length, level


def edge_levels(edges: np.ndarray, initial: int) -> np.ndarray:
    """Level after each edge."""
    return (initial ^ ((np.arange(len(edges)) + 1) & 1)).astype(np.int8)


def sample_grid(edges: np.ndarray, initial: int, starts: np.ndarray, offsets: np.ndarray, n_samples: int) -> np.ndarray:
    """Levels at starts[i] + offsets[j] -> matrix (len(starts), len(offsets))."""
    pos = np.minimum(np.floor(starts[:, None] + offsets[None, :]).astype(np.int64), n_samples - 1)
    n = np.searchsorted(edges, pos.ravel(), side="right")
    return (initial ^ (n & 1)).astype(np.int8).reshape(pos.shape)


def chain(starts: np.ndarray, busy_until: np.ndarray) -> np.ndarray:
    """Greedy non-overlapping chain: take start i, then the first start >= busy_until[i]."""
    nxt = np.searchsorted(starts, busy_until, side="left").tolist()
    out, i, n = [], 0, len(starts)
    while i < n:
        out.append(i)
        i = nxt[i]
    return np.asarray(out, dtype=np.int64)


def in_windows(win: np.ndarray, x: np.ndarray):
    """For each x: inside some [start, end) window, and the window index."""
    k = np.searchsorted(win[:, 0], x, side="right") - 1
    if len(win) == 0:                      # no window (a select line that never went active): nothing is inside
        return np.zeros(len(x), dtype=bool), k
    return (k >= 0) & (x < win[np.maximum(k, 0), 1]), k


def nearest_distance(x: np.ndarray, ref: np.ndarray):
    j = np.searchsorted(ref, x)
    a = np.abs(x - ref[np.clip(j, 0, len(ref) - 1)])
    b = np.abs(x - ref[np.clip(j - 1, 0, len(ref) - 1)])
    return np.minimum(a, b), j


def burst_split(t: np.ndarray, ratio: float = 3.0) -> np.ndarray:
    """Indices where a new burst starts in a sorted edge list, decided only from
    neighbouring intervals (no global period): an interval longer than `ratio`
    times both the previous and the next interval is a gap."""
    if len(t) < 3:
        return np.zeros(1, np.int64)
    iv = np.diff(t).astype(np.float64)
    prev = np.concatenate(([np.inf], iv[:-1]))
    nxt = np.concatenate((iv[1:], [np.inf]))
    ref = np.minimum(prev, nxt)
    gap = iv > ratio * ref
    return np.concatenate(([0], np.flatnonzero(gap) + 1)).astype(np.int64)


def relative_phase_concentration(x: np.ndarray, ref: np.ndarray, gap_ratio: float = 3.0) -> float:
    """Phase of each x inside its surrounding ref interval, 0..1 = from the
    previous ref edge to the next one. Frequency independent: the interval
    itself is the unit. x inside gap intervals is ignored."""
    if len(ref) < 3 or len(x) < 2:
        return 0.0
    j = np.searchsorted(ref, x, side="right")
    sel = (j > 0) & (j < len(ref))
    if sel.sum() < 2:
        return 0.0
    iv = np.diff(ref).astype(np.float64)
    prev = np.concatenate(([np.inf], iv[:-1]))
    nxt = np.concatenate((iv[1:], [np.inf]))
    gap = iv > gap_ratio * np.minimum(prev, nxt)
    k = j[sel] - 1
    ok = ~gap[k]
    if ok.sum() < 2:
        return 0.0
    ph = 2 * np.pi * (x[sel][ok] - ref[k[ok]]) / iv[k[ok]]
    c, s = np.cos(ph), np.sin(ph)
    r1 = float(np.hypot(c.mean(), s.mean()))
    # Bidirectional lines (RVSWD/SWD DIO: host and target drive at different
    # phases) give two clusters; the doubled angle captures two opposite ones
    # (its cosine and sine from the angle's: no second pass of trigonometry).
    r2 = float(np.hypot((c * c - s * s).mean(), (2 * c * s).mean()))
    return max(r1, r2)


def deglitch(edges: np.ndarray, k: int, allow: np.ndarray | None = None) -> np.ndarray:
    """Drop pulses shorter than k samples: an edge within k samples of the
    previous kept edge cancels it (both edges of the short pulse go).
    allow: per edge, whether it may cancel (None: every edge)."""
    edges = np.asarray(edges, np.int64)
    if len(edges) < 2:
        return edges.copy()
    near = np.diff(edges) < k
    if not near.any():
        return edges.copy()
    # an edge k or more after the one before it is always kept, and nothing after it reaches back past it: only the
    # runs of edges closer than k are read one by one, each on its own (the same as one pass over all)
    keep = np.ones(len(edges), bool)
    starts = np.concatenate(([0], np.flatnonzero(~near) + 1))
    ends = np.concatenate((starts[1:], [len(edges)]))
    multi = np.flatnonzero(ends - starts > 1)
    if not len(multi):
        return edges.copy()
    a_, b_ = starts[multi], ends[multi]
    if allow is not None:
        # a run in which no edge after its first may cancel keeps all its edges
        c = np.concatenate(([0], np.cumsum(np.asarray(allow, bool))))
        some = c[b_] - c[a_ + 1] > 0
        a_, b_ = a_[some], b_[some]
    # a run of two (a single short pulse): its second edge cancels the first where it may
    two = b_ - a_ == 2
    if two.any():
        a2 = a_[two]
        gone = np.asarray(allow, bool)[a2 + 1] if allow is not None else np.ones(len(a2), bool)
        keep[a2[gone]] = False
        keep[a2[gone] + 1] = False
        a_, b_ = a_[~two], b_[~two]
    if not len(a_):
        return edges[keep]
    el = edges.tolist()
    ok = allow.tolist() if allow is not None else None
    for a, b in zip(a_.tolist(), b_.tolist()):
        stack: list[int] = []
        for i in range(a, b):
            if stack and el[i] - el[stack[-1]] < k and (ok is None or ok[i]):
                keep[stack.pop()] = False
                keep[i] = False
            else:
                stack.append(i)
    return edges[keep]


def segment_medians(v: np.ndarray, starts: np.ndarray, ends: np.ndarray) -> np.ndarray:
    """np.median(v[s:e]) for each segment (e > s), all at once: the values sorted within their segments, the middle
    one or the mean of the middle two (the same float as np.median's)."""
    v = np.asarray(v, np.float64)
    starts, ends = np.asarray(starts, np.int64), np.asarray(ends, np.int64)
    n = ends - starts
    if len(n) == 0:
        return np.zeros(0)
    off = np.concatenate(([0], np.cumsum(n)))
    idx = np.repeat(starts - off[:-1], n) + np.arange(off[-1])
    seg = np.repeat(np.arange(len(n)), n)
    x = v[idx]
    x = x[np.lexsort((x, seg))]
    lo, hi = x[off[:-1] + (n - 1) // 2], x[off[:-1] + n // 2]
    return np.where(n % 2 == 1, lo, (lo + hi) / 2)


def debounce(edges: np.ndarray, w: int) -> np.ndarray:
    """Changes each within w ticks of the one before are one edge with its bounces: an odd number of them a change at
    the first (where the line first crossed), an even number none (a pulse). views.gated keeps the last."""
    e = np.asarray(edges, np.int64)
    if len(e) < 2 or w < 2:
        return e
    first = np.concatenate(([True], np.diff(e) >= w))
    cid = np.cumsum(first) - 1
    return e[np.flatnonzero(first)[np.bincount(cid) % 2 == 1]]


def settled(edges: np.ndarray, w: int, allow: np.ndarray | None = None) -> np.ndarray:
    """A change and the changes within w ticks of it (not of each other) are one edge with its bounces: an odd number
    a change at the first, an even number none. Where bounces ring on close to the next change (a clock of a few
    samples more than its bounces a half), debounce's chain runs into it; a window from the first change does not.
    allow: per change, whether it may be taken in with the change before it (a window ends at the first that may
    not). (The Rust core's kernels::settled_allow.)"""
    e = np.asarray(edges, np.int64)
    if len(e) < 2:
        return e
    a = np.ones(len(e), bool) if allow is None else np.asarray(allow, bool)
    # a window never reaches past a change more than w after the one before, nor past one that may not join: the
    # changes alone between those are kept as they are, the clusters walked
    alone = np.concatenate(([True], (np.diff(e) > w) | ~a[1:]))
    starts = np.flatnonzero(alone)
    ends = np.concatenate((starts[1:], [len(e)]))
    keep = np.zeros(len(e), bool)
    keep[starts[ends - starts == 1]] = True
    for s0, s1 in zip(starts[ends - starts > 1].tolist(), ends[ends - starts > 1].tolist()):
        i = s0
        while i < s1:
            j = min(int(np.searchsorted(e, e[i] + w, side="right")), s1)
            if (j - i) % 2 == 1:
                keep[i] = True
            i = j
    return e[keep]


def shortest_first(edges: np.ndarray, k: int, middle: bool = False) -> np.ndarray:
    """The runs shorter than k taken out, the shortest first: each pass removes the two changes around every run of
    the width (one of two that touch), so a pulse is removed with its own two edges, never paired with a real edge a
    few ticks off (deglitch pairs a change with the one before it, and a pulse just after an edge takes the edge).
    middle: of three touching runs of the width, the middle one (a clock whose runs are about 3 samples: a pulse
    inside a run splits it in three of a sample, and the two at the ends hold the run's own edges); else every
    other from the first (a train of crosstalk pulses on a quiet line)."""
    e = np.asarray(edges, np.int64)
    # the widths in turn from the shortest, skipping those no run has (a removal joins runs into a longer one, never
    # a shorter: the same as every width from 1, and a k of hundreds of samples costs only the widths there are)
    w = 0
    while len(e) > 1:
        d = np.diff(e)
        short = d[(d > w) & (d < k)]
        if not len(short):
            break
        w = int(short.min())
        while len(e) > 1:
            i = np.flatnonzero(np.diff(e) == w)
            if not len(i):
                break
            # of touching runs (i, i + 1), every other: a run's removal joins its neighbours
            start = np.concatenate(([True], np.diff(i) != 1))
            grp = np.cumsum(start) - 1
            first = np.flatnonzero(start)
            pos = np.arange(len(i)) - first[grp]
            keep_i = pos % 2 == 0
            if middle:
                three = np.diff(np.concatenate((first, [len(i)])))[grp] == 3
                keep_i = np.where(three, pos == 1, keep_i)
            drop = np.zeros(len(e), bool)
            drop[i[keep_i]] = True
            drop[i[keep_i] + 1] = True
            e = e[~drop]
    return e


ROLLING_KINDS = 64     # rolling_median by counting when the values are this few kinds or fewer


def rolling_median(x: np.ndarray, w: int) -> np.ndarray:
    """np.median over each window of w (odd) values of x (len(x) - w + 1 of them): the same floats. With few kinds of
    value (intervals in samples), by counting each kind's running total (the middle value is the least whose count
    reaches w // 2 + 1); else by numpy over a sliding view."""
    from numpy.lib.stride_tricks import sliding_window_view
    x = np.asarray(x, np.float64)
    u = np.unique(x)
    if w % 2 == 0 or len(u) > ROLLING_KINDS or len(x) < w:
        return np.median(sliding_window_view(x, w), axis=1)
    k = np.searchsorted(u, x)
    out = np.full(len(x) - w + 1, len(u) - 1, np.int64)
    found = np.zeros(len(out), bool)
    need = w // 2 + 1
    for v in range(len(u) - 1):
        c = np.concatenate(([0], np.cumsum(k <= v)))
        hit = (c[w:] - c[:-w] >= need) & ~found
        out[hit] = v
        found |= hit
        if found.all():
            break
    return u[out]


def local_period(ticks: np.ndarray, at: np.ndarray, w: int = 8, q: float = 25) -> np.ndarray:
    """The clock's period around each tick of `at`, the shorter of the lower quartiles of the `w` intervals of `ticks` (a
    clock's sampling edges) before the one it falls in and the `w` after: a capture whose clock changes speed (slow while connecting,
    fast reading) is fast at a fast frame's ends too, where what follows is slower or idle."""
    ticks, at = np.asarray(ticks, np.int64), np.asarray(at, np.int64)
    if len(ticks) < 2 or not len(at):
        return np.zeros(len(at))
    n = len(ticks) - 1                                       # intervals; interval j is ticks[j] .. ticks[j + 1]
    m = min(w, n)
    j = np.searchsorted(ticks, at, side="right") - 1         # the interval each falls in (-1: before the first)
    if len(at) >= LOCAL_PERIOD_ALL * n:
        # most intervals asked for (a long line of short pulses): every interval's once a clock, kept for the next
        # line asked about on that clock
        key = (len(ticks), w, q, hashlib.blake2b(ticks.tobytes(), digest_size=16).digest())
        allp = _LOCAL_PERIOD.get(key)
        if allp is None:
            allp = _local_period_of(ticks, np.arange(-1, n + 1), m, q)
            _LOCAL_PERIOD.clear()
            _LOCAL_PERIOD[key] = allp
        return allp[j + 1]
    return _local_period_of(ticks, j, m, q)


LOCAL_PERIOD_ALL = 0.25     # local_period asked at this share of a clock's intervals: every interval's at once, kept
_LOCAL_PERIOD: dict = {}


def _local_period_of(ticks: np.ndarray, j: np.ndarray, m: int, q: float) -> np.ndarray:
    n = len(ticks) - 1
    j, back = np.unique(j, return_inverse=True)              # each interval once (many ticks of `at` share one)
    out = []
    # the w before the interval it falls in and the w after it (that one left out: a hold at a turnaround or a STOP)
    for j0 in (np.clip(j - m, 0, n - m), np.clip(j + 1, 0, n - m)):
        idx = j0[:, None] + np.arange(m)[None, :]
        # q: the lower quartile by default - a frame's last bits may come slower than its clock (a LinkE at its
        # fastest)
        out.append(_percentile_rows((ticks[idx + 1] - ticks[idx]).astype(np.float64), q))
    return np.minimum(out[0], out[1])[back.reshape(-1)]


def _percentile_rows(x: np.ndarray, q: float) -> np.ndarray:
    """np.percentile(x, q, axis=1) (its default, linear), by a sort of each short row and numpy's own interpolation
    (numpy's _lerp, to the bit): np.percentile's general path took most of a long capture's I2C input view."""
    m = x.shape[1]
    s = np.sort(x, axis=1)
    pos = q / 100 * (m - 1)
    lo = int(np.floor(pos))
    hi = min(lo + 1, m - 1)
    t = pos - lo
    a, b = s[:, lo], s[:, hi]
    d = b - a
    return b - d * (1 - t) if t >= 0.5 else a + d * t


def deglitch_slow(edges: np.ndarray, k: int, clock: np.ndarray) -> np.ndarray:
    """deglitch where the clock is slow enough that no bit is that short (its period around an edge 3 * k samples or
    more); where it is fast, a pulse of a sample or two is a bit and stays."""
    edges = np.asarray(edges, np.int64)
    if len(edges) < 2:
        return edges
    allow = np.zeros(len(edges), bool)
    near = np.flatnonzero(np.diff(edges) < k) + 1               # an edge that could cancel the one before it
    allow[near] = local_period(clock, edges[near]) >= 3 * k
    return deglitch(edges, k, allow)
