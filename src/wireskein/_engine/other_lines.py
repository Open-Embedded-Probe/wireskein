"""What each line in no bus does (docs/analysis-format.md §4.3; Rust's `other_lines.rs`): a wire that never moves
beside a bus, a clock, an interrupt; and where no bus is read at all, why (nothing moves, a line changes faster than it
was sampled)."""
from __future__ import annotations

import math

import numpy as np

from .analog import LEAST_SWING_V

MOST = 100_000   # the changes of a line looked at, from its first
PERIODS = 5      # a clock: this many periods at least, ...
ODD = 50         # ... and all but one in so many of them alike
STEADY = 0.02    # a clock's high told as one share: its least and its most this near
SERVO_HZ = (40.0, 60.0)          # pulses so often, ...
SERVO_S = (0.4e-3, 2.6e-3)       # ... each so long: a servo's
PPM_CHANNELS = (4, 12)           # a radio receiver's channels, one after another on a line: so many, ...
PPM_S = (0.7e-3, 2.3e-3)         # ... each told by the time from its pulse to the next, ...
PPM_REST_S = 2.7e-3              # ... then a rest
PPM_PULSE_S = (0.1e-3, 0.6e-3)   # the pulses, of one length
FAST = 16        # of so many changes and more, half within two samples of the one before: too fast for the rate


def _s(ticks, rate: float) -> float:
    """A time in s, to 0.1 us."""
    return math.floor(ticks / rate * 1e7 + 0.5) / 1e7


def _ppm(lead, trail, rate: float) -> dict | None:
    """The channels of a radio receiver's line (PPM): frames of as many pulses of one length each, a rest between them;
    each channel's median time."""
    n = min(len(lead), len(trail))
    w = trail[:n] - lead[:n]
    m = float(np.median(w)) if len(w) else 0.0
    if not PPM_PULSE_S[0] * rate <= m <= PPM_PULSE_S[1] * rate or np.any(10 * np.abs(w - m) > max(m, 20)):
        return None
    per = np.diff(lead)
    rests = np.flatnonzero(per > PPM_REST_S * rate)
    frames = [per[a + 1:b] for a, b in zip(rests[:-1], rests[1:])]
    if len(frames) < 2 or not PPM_CHANNELS[0] <= len(frames[0]) <= PPM_CHANNELS[1]:
        return None
    if any(len(f) != len(frames[0]) for f in frames):
        return None
    f = np.stack(frames)
    if f.min() < PPM_S[0] * rate or f.max() > PPM_S[1] * rate:
        return None
    return {"freq_hz": rate * (len(rests) - 1) / float(lead[rests[-1]] - lead[rests[0]]),
            "channels_s": [_s(float(np.median(f[:, k])), rate) for k in range(f.shape[1])]}


def _logic(c, rate: float) -> dict:
    """A logic line: `still` at a level, a `clock` or a `servo`'s pulses, a radio receiver's channels (`ppm`), `fast`
    for its rate, or `moves` (so many times)."""
    n = len(c.edges)
    if n == 0:
        return {"line": c.name, "does": "still", "level": int(c.initial)}
    step, seen = max(int(c.step), 1), np.asarray(c.edges[:MOST], np.int64)
    rises, falls = seen[int(c.initial)::2], seen[int(c.initial) + 1::2]
    per = np.sort(np.diff(rises))
    if len(per) >= PERIODS:
        m = int(per[len(per) // 2])
        odd = int(np.count_nonzero(10 * np.abs(per - m) > max(m, 10 * step)))
        if m >= 4 * step and odd * ODD <= len(per):
            span = float(rises[-1] - rises[0])
            highs = falls - rises[:len(falls)]
            high, least, most = int(highs[:len(per)].sum()), int(highs.min()), int(highs.max())
            d = {"line": c.name, "does": "clock", "freq_hz": rate * len(per) / span,
                 "duty": math.floor(high / span * 1e6 + 0.5) / 1e6}
            if (SERVO_HZ[0] <= d["freq_hz"] <= SERVO_HZ[1] and SERVO_S[0] * rate <= least
                    and most <= SERVO_S[1] * rate):
                return {**d, "does": "servo", "high_s": [_s(least, rate), _s(most, rate)]}
            if most - least > max(STEADY * m, 2 * step):
                d["duty_range"] = [math.floor(min(x / m, 1.0) * 1e4 + 0.5) / 1e4 for x in (least, most)]
            return d
    for k in (int(c.initial), 1 - int(c.initial)):      # (its pulses high, or low)
        if (d := _ppm(seen[k::2], seen[k + 1::2], rate)) is not None:
            return {"line": c.name, "does": "ppm", **d}
    gaps = np.sort(np.diff(seen))
    fast = n >= FAST and int(gaps[len(gaps) // 2]) <= 2 * step
    return {"line": c.name, "does": "fast" if fast else "moves", "changes": n}


def _voltage(name: str, unit: str, low: float, high: float) -> dict:
    """What a voltage no digital line was made of does: `still` at a level, or a `voltage` between two."""
    def r(v):
        return math.floor(v * 100 + 0.5) / 100
    if unit == "V" and high - low < LEAST_SWING_V:
        return {"line": name, "does": "still", "volts": r((low + high) / 2)}
    return {"line": name, "does": "voltage", "low": r(low), "high": r(high), "unit": unit}


def of(cap, claims: list = ()) -> list[dict]:
    """What the lines of a part that no claim has do, one entry a line, its voltages too (those a logic line was made of
    are told by it)."""
    used = {line for c in claims for line in c["roles"].values()}
    out = [_logic(c, float(cap.rate)) for c in cap.channels if c.name not in used]
    names = {c.name for c in cap.channels}
    for a in cap.analog:
        if a.name not in names and (v := a.volts()) is not None and len(v):
            out.append(_voltage(a.name, a.unit, float(v.min()), float(v.max())))
    return out
