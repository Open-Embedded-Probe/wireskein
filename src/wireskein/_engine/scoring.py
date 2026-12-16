"""Scorer for the upper layers on byte streams (lines, NMEA, Modbus RTU,
markers): raw metrics -> layer score -> combined total with the support of
the layers above. The line-level plugins score themselves (staged.py).
"""

from __future__ import annotations

import numpy as np

from .stack import Node


def degenerate(values: np.ndarray) -> float:
    """1 when no value is over half of them, down to 0.05 when one value is all of them (a line read as one value
    again and again: a clock, a stuck line)."""
    if len(values) < 4:
        return 1.0
    top = np.bincount(values.astype(np.int64)).max() / len(values)
    return 1.0 if top <= 0.5 else max(0.05, 1 - (top - 0.5) / 0.5)


def divided(edges, unit: float) -> float:
    """1 unless a line's runs (between its changes, `edges` as the reading sees the line) are nearly all of one length
    for each level, within half a bit (`unit`, the reading's bit time in ticks) of that level's median: then down to
    0.05 as that share goes from 0.9 to 1 (the form of I2S's _square_words). Such a line is a square wave or a pulse
    train, the clock divided (a counter's bit: rust plan notes §79, the demo device's demo:counter read as SWD, I2S
    and SPI), the same bits again and again whatever it is read as; data runs in the lengths its values give. In
    time, not in the bits read: a clock that gains or loses an edge (a spike) shifts the bits a divided line reads as
    by half a period (0 1 1 again and again, then 1 0 0), its runs as they were. The two levels alternate; fewer than
    8 runs, 1 (the Rust core's kernels::divided)."""
    e = np.asarray(edges, np.int64)
    if len(e) < 9 or not unit or not np.isfinite(unit) or unit <= 0:
        return 1.0
    runs = np.diff(e) / float(unit)
    at_one = 0
    for level in (0, 1):
        r = runs[level::2]
        at_one += int(np.count_nonzero(np.abs(r - np.median(r)) < 0.5))
    share = at_one / len(runs)
    return 1.0 if share <= 0.9 else max(0.05, 1 - (share - 0.9) / 0.1)


TWO_VALUES = 0.6    # characters this share or less in their two commonest values: no penalty


def two_values(values: np.ndarray) -> float:
    """1 when the two commonest values are TWO_VALUES of them or less, down to 0.05 when they are all of them: a
    line of two kinds of pulse read as characters (a 1-Wire's write-0 and write-1 slots, each a character). Real
    UART traffic on the bench keeps them at 0.30 at most; a 1-Wire read so, at 0.84 and up."""
    if len(values) < 4:
        return 1.0
    c = np.sort(np.bincount(values.astype(np.int64)))[::-1]
    top = float(c[:2].sum()) / len(values)
    return 1.0 if top <= TWO_VALUES else max(0.05, 1 - (top - TWO_VALUES) / (1 - TWO_VALUES))


class DefaultScorer:
    name = "default-v1"
    upper_weight = 0.5

    def layer(self, n: Node) -> float:
        m = n.metrics
        f = getattr(self, "_" + n.analyzer, None)
        return float(f(m)) if f else 0.0

    def combine(self, n: Node) -> float:
        support = max((c.total for c in n.children), default=0.0)
        n.metrics["_support"] = support
        # Missing upper support is not a penalty (most payloads have no known
        # grammar); present support closes part of the remaining gap.
        return n.layer_score + self.upper_weight * (1 - n.layer_score) * support * n.layer_score

    # --- per upper layer ----------------------------------------------------
    def _lines(self, m):
        if not m.get("bytes"):
            return 0.0
        return (m["printable"] ** 4) * min(1.0, m["newlines"] / 2) * (0.5 + 0.5 * min(1.0, 3 * m["word_share"]))

    def _checked(self, m):
        ok, bad = m.get("checks_passed", 0), m.get("checks_failed", 0)
        if ok == 0:
            return 0.0
        return (1 - 0.5 ** ok) * ok / (ok + bad)

    _nmea = _checked
    _modbus_rtu = _checked

    def _markers(self, m):
        return m["match_rate"] * (0.5 + 0.5 * m["balanced"]) if m.get("matched") else 0.0

