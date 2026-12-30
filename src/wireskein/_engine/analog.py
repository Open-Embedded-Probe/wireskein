"""Analog channels for the checks: levels in volts, and analog read as logic.

to_logic() turns an analog trace into a logic Channel on the capture's ticks,
so every logic check (square, uart, i2c, ...) can run on a line captured by an
ADC. A threshold is one voltage, or (low, high) for hysteresis: the level goes
high when a sample reaches `high`, low when one reaches `low`, and keeps its
level in between (a noisy slow edge then makes one edge, not a burst).

Each edge is placed where the line between the two samples around it crosses
the threshold, rounded up to a tick (an edge at e: tick e is the first of the
new level). The channel's step is one analog sample: an ADC only sees the line
at its samples, so that is the resolution the checks must allow for.
"""

from __future__ import annotations

import math
from fractions import Fraction

import numpy as np

from .model import AnalogTrace, Channel


def thresholds(threshold) -> tuple[float, float]:
    """(low, high) from one value or a pair."""
    if isinstance(threshold, (list, tuple)):
        low, high = (float(v) for v in threshold)
    else:
        low = high = float(threshold)
    if low > high:
        raise ValueError(f"threshold {threshold}: low must be <= high")
    return low, high


def schmitt(v: np.ndarray, low: float, high: float) -> np.ndarray:
    """Level (0/1) of each sample with hysteresis; NaN samples keep the level."""
    state = np.full(len(v), np.nan)
    with np.errstate(invalid="ignore"):
        state[v >= high] = 1
        state[v <= low] = 0
    known = ~np.isnan(state)
    if not known.any():                    # never reached either threshold: the side of the middle it is on
        mid = np.nanmean(v) if np.isfinite(v).any() else 0.0
        return np.full(len(v), 1 if mid >= (low + high) / 2 else 0, np.uint8)
    idx = np.where(known, np.arange(len(v)), 0)
    np.maximum.accumulate(idx, out=idx)    # forward fill: each sample takes the last decided level
    first = int(np.argmax(known))
    out = state[idx]
    out[:first] = state[first]             # before the first decision: the level it settles to
    return out.astype(np.uint8)


def crossings(a: AnalogTrace, tick_hz, threshold) -> tuple[np.ndarray, np.ndarray, np.ndarray]:
    """(levels per sample, crossing times in ticks as floats, new level at each):
    where the line between the two samples around each change crosses the
    threshold (hysteresis: `high` going up, `low` going down). Needs volts."""
    v = a.volts()
    if v is None:
        raise ValueError(f"{a.name}: no conversion to volts, so no threshold in volts applies")
    low, high = thresholds(threshold)
    clip = clipped(a)
    if clip is not None and not clip[2] < low <= high < clip[3]:
        raise ValueError(f"{a.name}: threshold {low:g}..{high:g} V is not inside the frontend's range "
                         f"{clip[2]:.3f}..{clip[3]:.3f} V (the ends clip, so they say only 'at or beyond')")
    lv = schmitt(v, low, high)
    per = float(Fraction(tick_hz) / a.rate_hz)
    k = np.flatnonzero(lv[1:] != lv[:-1]) + 1          # first sample of each new level
    th = np.where(lv[k] == 1, high, low)
    before, after = v[k - 1], v[k]
    with np.errstate(invalid="ignore", divide="ignore"):
        frac = np.clip((th - before) / (after - before), 0.0, 1.0)
    frac = np.where(np.isfinite(frac), frac, 1.0)
    return lv, float(a.t0_ticks) + (k - 1 + frac) * per, lv[k]


def to_logic(a: AnalogTrace, tick_hz, threshold) -> Channel:
    """The analog trace as a logic channel (see the module docstring). Needs volts."""
    lv, times, new = crossings(a, tick_hz, threshold)
    low, high = thresholds(threshold)
    per = float(Fraction(tick_hz) / a.rate_hz)
    t0 = float(a.t0_ticks)
    edges = np.ceil(times - 1e-9).astype(np.int64)
    if len(edges) > 1:                                  # an ADC faster than the ticks: the last level at each tick
        keep = np.concatenate([np.diff(edges) > 0, [True]])
        if not keep.all():
            edges, lv_k = edges[keep], new[keep]
            flip = np.concatenate([[lv_k[0] != lv[0]], lv_k[1:] != lv_k[:-1]])
            edges = edges[flip]
    return Channel(a.name, int(lv[0]) if len(lv) else 0, edges, max(1, round(per)), max(0, math.floor(t0)),
                   {**a.acquisition, "threshold_v": [low, high]})


def clipped(a: AnalogTrace):
    """Where a raw channel sat at an end of its converter (OEP capture §1.2): the code 0 means the input was at or
    below the frontend's low end, the top code (2^value_bits - 1) at or above its high end, so neither is a
    voltage. -> (low mask, high mask, low end V, high end V), or None when the file cannot tell (volts only,
    no value_bits, or no conversion to volts)."""
    if a.encoding != "analog" or not a.value_bits or a.zero is None or a.scale_nv is None:
        return None
    top = (1 << a.value_bits) - 1
    raw = np.asarray(a.values)
    to_v = lambda code: (code - a.zero) * a.scale_nv * 1e-9    # noqa: E731
    if a.scale_nv < 0:                    # an inverting frontend: code 0 is the high end
        return raw >= top, raw <= 0, float(to_v(top)), float(to_v(0))
    return raw <= 0, raw >= top, float(to_v(0)), float(to_v(top))


def levels(a: AnalogTrace) -> dict | None:
    """Mean, min, max and peak-to-peak in volts over the samples inside the converter's range (None: no conversion
    to volts); with the counts of samples clipped at either end and that range, when the file can tell."""
    v = a.volts()
    if v is None:
        return None
    ok = np.isfinite(v)
    out = {}
    clip = clipped(a)
    if clip is not None:
        low, high, lo_v, hi_v = clip
        out.update(clipped_low=int(np.count_nonzero(low & ok)), clipped_high=int(np.count_nonzero(high & ok)),
                   range_v=[lo_v, hi_v])
        ok &= ~low & ~high
    v = v[ok]
    if not len(v):
        return {"samples": 0, **out}
    return {"samples": int(len(v)), "mean_v": float(v.mean()), "min_v": float(v.min()), "max_v": float(v.max()),
            "p2p_v": float(v.max() - v.min()), "std_v": float(v.std()), **out}


# ---------------- the threshold found from the samples (wireskein-analysis's analog.rs, the same numbers) ----------------

_BINS = 256
LEAST_SWING_V = 0.25           # a smaller swing in volts is no digital signal (a supply's ripple)
_TWO_LEVELS = 0.87             # the share of the values' spread between the two levels, from which they are two levels
_TWO_LEVELS_RESTING = 0.78     # ... or from which they are, resting at one of them for _REST of the time (open drain)
_REST = 0.4
# ... or, resting there for _REST_ROUNDED: a busy clock whose slow rises never level off (a sine: 0.81 and 0.10; four
# levels: 0.80; a clock through a weak pull-up: 0.84-0.86 and 0.29-0.38)
_TWO_LEVELS_ROUNDED = 0.83
_REST_ROUNDED = 0.25
_LEAST_CHANGES = 4
_FEW_CHANGES = 2               # fewer are enough (a select's one window) for a line of two levels this plainly ...
_FEW_LEVELS = 0.95
_FEW_LOW = 1.0 / 3             # ... the low one this share of the high one or less (no supply that dips), in volts
# a line seldom at one of its levels, the other wandering (its supply sags): the split the most alike within is through
# the one that wanders. Two levels all the same where next to nothing is between them:
_APART = (77, 179)             # the bins under the first and from the second on are the two (0.3 and 0.7 of the range)
_APART_WANDERS = 0.1           # ... each this share of the way between them about its middle at most (its deviation),
_APART_BETWEEN = 2             # ... and this many samples a change between them at most
_APART_SWING = 0.6             # looked for where that split tells no two levels plainly, or two under this share of the range


def _apart(v, bins, mid, lo: float, hi: float) -> tuple[float, float] | None:
    """The two levels of a line seldom at one of them, the other wandering (_APART), in volts; else None."""
    a, z = _APART
    sides = []
    for of in (slice(None, a), slice(z, None)):
        n = float(bins[of].sum())
        if not n:
            return None
        m = float((bins[of] * mid[of]).sum()) / n
        sides.append((m, math.sqrt(max(float((bins[of] * mid[of] * mid[of]).sum()) / n - m * m, 0.0))))
    (base, d0), (top, d1) = sides
    if base > _FEW_LOW * top or max(d0, d1) > _APART_WANDERS * (top - base):
        return None
    x0, x1 = lo + (hi - lo) * a / _BINS, lo + (hi - lo) * z / _BINS
    known = v[(v >= x1) | (v <= x0)] >= x1
    changes = int(np.count_nonzero(known[1:] != known[:-1]))
    return (base, top) if float(bins[a:z].sum()) <= _APART_BETWEEN * changes else None


def auto_threshold(v: np.ndarray, least_swing: float = LEAST_SWING_V) -> tuple[float, float] | None:
    """The threshold (low, high) an analog channel's samples ask for when they are a digital signal's, else None (a
    sine, a sound, noise, a supply, more than two levels): the split into two sides the most alike within (Otsu's),
    the middle of their two levels with a hysteresis of four times the noise around it, a tenth of the swing at
    least."""
    v = np.asarray(v, np.float64)
    v = v[np.isfinite(v)]
    n = len(v)
    if n < 8:
        return None
    lo, hi = float(v.min()), float(v.max())
    if hi - lo < least_swing or hi <= lo:
        return None
    width = (hi - lo) / _BINS
    bins = np.bincount(np.minimum(((v - lo) / width).astype(np.int64), _BINS - 1), minlength=_BINS).astype(np.float64)
    mid = lo + (np.arange(_BINS) + 0.5) * width
    s, square = np.cumsum(bins * mid), float(np.cumsum(bins * mid * mid)[-1])
    total = float(s[-1])
    spread = square / n - (total / n) ** 2
    n0, s0 = np.cumsum(bins)[:-1], s[:-1]
    n1 = n - n0
    both = (n0 > 0) & (n1 > 0)
    if not both.any() or spread <= 0:
        return None
    n0, s0, n1 = n0[both], s0[both], n1[both]
    m0, m1 = s0 / n0, (total - s0) / n1
    between = n0 * n1 * (m1 - m0) ** 2 / (float(n) * n)
    k = int(np.argmax(between))
    base, top = float(m0[k]), float(m1[k])
    share = float(between[k]) / spread
    swing = top - base
    plain = swing >= least_swing and swing > 0
    if plain and share < _TWO_LEVELS:
        w = min(max(math.ceil(0.05 * swing / width), 1), _BINS)
        c = np.concatenate([[0.0], np.cumsum(bins)])
        rest = float((c[w:] - c[:-w]).max()) / n
        plain = (share >= _TWO_LEVELS_RESTING and rest >= _REST
                 or share >= _TWO_LEVELS_ROUNDED and rest >= _REST_ROUNDED)
    split = plain and swing >= _APART_SWING * (hi - lo)
    if not split or share < _FEW_LEVELS:
        two = _apart(v, bins, mid, lo, hi) if least_swing > 0 else None
        if two:
            (base, top), share = (base, top) if split else two, 1.0
            swing = top - base
        elif not plain:
            return None
    steps = np.bincount(np.minimum((np.abs(np.diff(v)) / swing * 2000.0).astype(np.int64), 2000), minlength=2001)
    median = int(np.argmax(2 * np.cumsum(steps) >= n - 1)) / 2000.0
    half = min(max(4.0 * (1.4826 * median / math.sqrt(2)), 0.1), 0.3) * swing
    step = 10.0 ** (math.floor(math.log10(swing)) - 2)

    def rounded(x: float) -> float:                      # (half away from zero, as Rust's)
        return float(f"{math.copysign(math.floor(abs(x / step) + 0.5), x) * step:.9f}")

    low, high = rounded((base + top) / 2 - half), rounded((base + top) / 2 + half)
    known = v[(v >= high) | (v <= low)] >= high
    few = least_swing > 0 and share >= _FEW_LEVELS and base <= _FEW_LOW * top
    least = _FEW_CHANGES if few else _LEAST_CHANGES
    return (low, high) if np.count_nonzero(known[1:] != known[:-1]) >= least else None


# the share of the time two channels are at a level together from which they are one signal (_together)
TOGETHER = 0.9


def _together(x: Channel, y: Channel) -> float:
    """Of the time either channel is at a level, the share both are, from the first change of the two to the last: the
    lower of the two levels' (0: a channel that does not change)."""
    a, b = np.asarray(x.edges, np.int64), np.asarray(y.edges, np.int64)
    if len(a) < 2 or len(b) < 2:
        return 0.0
    t = np.union1d(a, b)
    p, q = (c.initial ^ (np.searchsorted(e, t[:-1], "right") & 1) for c, e in ((x, a), (y, b)))
    w = np.diff(t)
    low, high, apart = (int(w[m].sum()) for m in ((p == q) & (p == 0), (p == q) & (p == 1), p != q))
    return min(n / max(n + apart, 1) for n in (low, high))


def same_signal(made: Channel, own: Channel, sample: float) -> bool:
    """Whether `made` (an analog channel read as logic) is the signal a logic channel of the recording already has:
    about as many changes, and nearly each at one of its, the same way; or at the same level nearly all the time (a
    signal that rings or bounces at its thresholds: how many changes that makes hangs on where they are). sample: the
    ticks of an analog sample."""
    if _together(made, own) >= TOGETHER:
        return True
    a, b = np.asarray(made.edges, np.int64), np.asarray(own.edges, np.int64)
    if len(a) < 2 or abs(len(a) - len(b)) > max(len(a), len(b)) // 10 + 2:
        return False
    usual = int(np.sort(np.diff(a))[(len(a) - 1) // 2])
    near = math.ceil(max(usual / 4, 4 * sample))
    to, had = made.initial ^ (np.arange(len(a)) & 1), own.initial ^ (np.arange(len(b)) & 1)
    found = 0
    for level in (0, 1):                                 # (the level before the change)
        x, y = a[to == level], b[had == level]
        found += int(np.count_nonzero(np.searchsorted(y, x + near, "right") > np.searchsorted(y, x - near, "left")))
    return found * 10 >= len(a) * 9


def least_swing(unit: str) -> float:
    """The least swing of a digital signal in this unit: a current's is none (a board that sleeps and wakes draws two
    levels of it, and says nothing by them); a unit that says nothing: any."""
    return {"V": LEAST_SWING_V, "A": math.inf}.get(unit, 0.0)


def auto_logic(a: AnalogTrace, tick_hz, own) -> Channel | None:
    """An analog channel as a logic channel at the threshold found from its samples, or None: not a digital signal, no
    conversion to volts, or the signal of one of the recording's logic channels (`own`), which is read already."""
    v = a.volts()
    th = None if v is None else auto_threshold(v, least_swing(a.unit))
    if th is None:
        return None
    try:
        made = to_logic(a, tick_hz, th)
    except ValueError:
        return None
    sample = float(Fraction(tick_hz) / a.rate_hz)
    if any(same_signal(made, o, sample) for o in own):
        return None
    made.acquisition["threshold_found"] = True
    return made


def found(channels) -> dict:
    """The thresholds found for channels (auto_logic): {name: [low, high]}, as `thresholds` of analyze_file takes."""
    return {c.name: list(c.acquisition["threshold_v"]) for c in channels if c.acquisition.get("threshold_found")}
