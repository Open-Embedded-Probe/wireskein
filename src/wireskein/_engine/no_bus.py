"""Where no bus is read: what each line does (docs/analysis-format.md §4.3; Rust's `no_bus.rs`), so that "no bus found"
says why: nothing moves (a wire, a supply, a pull-up), a line changes faster than it was sampled, a clock alone."""
from __future__ import annotations

import math

import numpy as np

from .analog import LEAST_SWING_V

MOST = 100_000   # the changes of a line looked at, from its first
PERIODS = 5      # a clock: this many periods at least, ...
ODD = 50         # ... and all but one in so many of them alike
FAST = 16        # of so many changes and more, half within two samples of the one before: too fast for the rate


def _logic(c, rate: float) -> dict:
    """A logic line: `still` at a level, a `clock`, `fast` for its rate, or `moves` (so many times)."""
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
            high = int((falls[:len(per)] - rises[:-1]).sum())
            return {"line": c.name, "does": "clock", "freq_hz": rate * len(per) / span,
                    "duty": math.floor(high / span * 1e3 + 0.5) / 1e3}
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


def of(cap) -> list[dict]:
    """What the lines of a part no bus was read in do, one entry a line, its voltages too (those a logic line was made
    of are told by it)."""
    out = [_logic(c, float(cap.rate)) for c in cap.channels]
    names = {c.name for c in cap.channels}
    for a in cap.analog:
        if a.name not in names and (v := a.volts()) is not None and len(v):
            out.append(_voltage(a.name, a.unit, float(v.min()), float(v.max())))
    return out
