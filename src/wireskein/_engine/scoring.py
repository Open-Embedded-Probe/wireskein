"""Scorer for the upper layers on byte streams (lines, NMEA, Modbus RTU,
markers): raw metrics -> layer score -> combined total with the support of
the layers above. The line-level plugins score themselves (staged.py).
"""

from __future__ import annotations

import numpy as np

from .kernels import debounce
from .stack import Node


def degenerate(values: np.ndarray) -> float:
    """1 when no value is over half of them, down to 0.05 when one value is all of them (a line read as one value
    again and again: a clock, a stuck line)."""
    if len(values) < 4:
        return 1.0
    top = np.bincount(values.astype(np.int64)).max() / len(values)
    return 1.0 if top <= 0.5 else max(0.05, 1 - (top - 0.5) / 0.5)


def one_pulse(values: np.ndarray, bits: int) -> float:
    """1, or down to 0.3 as over 0.9 up to all of a UART's characters (six and more, of three values and more) are one
    pulse each: the start bit and zeros, then ones to the end (FE, F0, 80). Nine bytes of the 256 are so; a line whose
    every character is has pulses of several lengths (a chip select captured alone, each transfer of its own length)."""
    v = np.asarray(values, np.int64)
    if len(v) < 6 or len(np.unique(v)) < 3:
        return 1.0
    low = ~v & ((1 << bits) - 1)
    return 1.0 - 0.7 * float(np.clip((np.mean(low & (low + 1) == 0) - 0.9) / 0.1, 0, 1))


DIVIDED_DEBOUNCE = 5    # ticks: a divided line is looked at with its bounces and crosstalk pulses merged, up to this


def _one_length(e: np.ndarray, unit: float) -> float:
    """The share of a line's runs within half a unit of their level's median (the two levels alternate)."""
    runs = np.diff(e) / float(unit)
    at_one = 0
    for level in (0, 1):
        r = runs[level::2]
        at_one += int(np.count_nonzero(np.abs(r - np.median(r)) < 0.5))
    return at_one / len(runs)


def selected(cap, spans, pins) -> bool:
    """Another line changes between the frames (`spans`: their (start, end) in ticks) and in none of them: a chip
    select, the frames an SPI's."""
    for ch in cap.channels:
        if ch.name in pins:
            continue
        e = np.asarray(ch.edges, np.int64)
        s, z = (np.searchsorted(e, x) for x in zip(*spans))
        if (s == z).all() and np.count_nonzero(s[1:] > z[:-1]) * 2 >= len(spans) - 1:
            return True
    return False


def divided(edges, unit: float, raw=None) -> float:
    """1 unless a line's runs (between its changes, `edges` as the reading sees the line) are nearly all of one length
    for each level, within half a bit (`unit`, the reading's bit time in ticks) of that level's median: then down to
    0.05 as that share goes from 0.9 to 1 (the form of I2S's _square_words). Such a line is a square wave or a pulse
    train, the clock divided (a counter's bit: rust plan notes §79, the demo device's demo:counter read as SWD, I2S
    and SPI), the same bits again and again whatever it is read as; data runs in the lengths its values give. In
    time, not in the bits read: a clock that gains or loses an edge (a spike) shifts the bits a divided line reads as
    by half a period (0 1 1 again and again, then 1 0 0), its runs as they were. The two levels alternate; fewer than
    8 runs, 1 (the Rust core's kernels::divided).

    The share is the best of the line as the reading sees it and of it and the line as captured (`raw`, where the
    reading's view is another) with their changes within w ticks of each other merged (`debounce`, w 2 to
    DIVIDED_DEBOUNCE, no wider than either level's median run in the reading's view, so that the line's own runs
    stay): a bounce at an edge or a crosstalk pulse of a tick splits a divided line's runs, a tenth of its edges
    bounced taking the share under 0.9, and a view's cleaning moves its edges by as much (rust plan notes §80:
    divclk + bounce read as an LED string, a UART, SD's CMD). Never the line as captured as it is: another line's
    crosstalk, pulses of a tick at its clock's edges, makes a pulse train of a real data line (mixed-396 + xtalk:0.3,
    an I2C's SDA). None of these takes anything from data, whose runs are a bit or more."""
    if not unit or not np.isfinite(unit) or unit <= 0:
        return 1.0
    e = np.asarray(edges, np.int64)
    if len(e) < 9:
        return 1.0
    share = _one_length(e, unit)
    d = np.diff(e)
    widest = min(DIVIDED_DEBOUNCE, int(min(np.median(d[0::2]), np.median(d[1::2]))))
    for line in (e, raw):
        if line is None:
            continue
        for w in range(2, widest + 1):
            m = debounce(np.asarray(line, np.int64), w)
            if len(m) >= 9:
                share = max(share, _one_length(m, unit))
    return 1.0 if share <= 0.9 else max(0.05, 1 - (share - 0.9) / 0.1)


def tones(edges) -> float:
    """1 unless nearly every run of a line is as long as the one before it, within a tick or 3 %, whatever its level:
    then down to 0.05 as that share goes from 0.75 to 0.9. Such a line is square waves one after another, a buzzer's
    tones (each `divided`, the line as a whole not); a UART's text has two runs in five so."""
    d = np.diff(np.asarray(edges, np.int64)).astype(np.float64)
    if len(d) < 16:
        return 1.0
    share = float(np.mean(np.abs(np.diff(d)) <= np.maximum(0.03 * d[:-1], 1)))
    return float(np.clip(1 - (share - 0.75) / 0.15, 0.05, 1))


def pulse_train(widths, unit: float, chars: int) -> float:
    """1 but for a line of single pulses read as characters, by its pulses from rest (`widths`; a character of any
    value has its start and most often more of them): every one of one width, a bit (`unit`) or so, 0.3 (a radio
    receiver's channels, told by the time between pulses); hardly more pulses than the few characters they are read as
    (`chars`), 0.5 (an interrupt's line, low for any time). Pulses longer than any character (NO_CHAR: a remote's
    leader, NEC's of other timings) are looked past for the one width."""
    w = np.asarray(widths, np.float64)
    w = w[w <= NO_CHAR * unit]
    if len(w) >= 16:
        m = float(np.median(w))
        if m < 1.5 * unit and np.mean(np.abs(w - m) <= max(0.1 * m, 1)) >= 0.95:
            return 0.3
    return 0.5 if 4 <= chars < 30 and len(widths) <= 1.2 * chars else 1.0


NO_CHAR = 12.0          # bits: a pulse longer is no character's
STEADY_LEADS = 8        # a select's windows, this many at least, for their margins to be told alike
ONE_BY_ONE = 0.7        # half periods of a clock with one line changing, this share or more: a counter's
ONE_BY_ONE_MIN = 16     # ... of this many half periods at least


def steady(leads) -> bool:
    """Whether the margins before the transfers of a select's windows (`leads`) are all of one length, within a tenth
    of it (two ticks at least): the time a program takes from its select to its clock, however long beside a transfer
    of a byte. A line changing at a pace of its own has them of any length. The Rust core's kernels::steady."""
    v = np.asarray(leads, np.float64)
    if len(v) < STEADY_LEADS:
        return False
    m = float(np.median(v))
    return bool(np.count_nonzero(np.abs(v - m) <= max(0.1 * m, 2.0)) >= 0.9 * len(v))


def one_by_one(clock, others) -> bool:
    """Whether a line is one of a Gray code's (an encoder's, a counter's), no clock: in nearly every half period of it
    (`clock`, its changes) one of the others that change no more often does, and never two of them (`others`). A bus's
    data lines change in the one half of its clock's period, or together. The Rust core's kernels::one_by_one."""
    clock = np.asarray(clock, np.int64)
    if len(clock) <= ONE_BY_ONE_MIN:
        return False
    changed, lines = np.zeros(len(clock) - 1, np.int64), 0
    for e in others:
        if 0 < len(e) <= len(clock):
            i = np.unique(np.searchsorted(clock, np.asarray(e, np.int64), side="right"))
            changed[i[(i > 0) & (i < len(clock))] - 1] += 1
            lines += 1
    return bool(lines >= 2 and np.mean(changed == 1) >= ONE_BY_ONE and np.mean(changed > 1) <= 0.02)


CODED_PULSES = 16       # fewer pulses tell no code


def pulse_coded(active, rest, unit: float) -> float:
    """0.3 for a line whose bits are pulses, not levels, read as characters of bits of `unit`: by its pulses from rest
    (`active`) and the times between them (`rest`). A remote's code: the times between all one bit long, the pulses
    one or two (Sony's); or every run of the line one or two bits long (Manchester: RC-5, an RFID tag's). Else 1.
    Characters of any values have longer runs, of both levels."""
    a, b = (np.asarray(x, np.float64) / unit for x in (active, rest))
    b = b[b <= 8]                       # (the longer: between the characters, or the codes)
    if min(len(a), len(b)) < CODED_PULSES:
        return 1.0
    m = float(np.median(b))
    alike = float(np.mean(np.abs(b - m) <= max(0.1 * m, 1 / unit)))
    two = float(np.mean(a <= 2.4))
    if m <= 1.5 and alike >= 0.95 and two >= 0.9 and float(np.mean(a >= 1.6)) >= 0.1:
        return 0.3
    return 0.3 if two >= 0.97 and float(np.mean(b <= 2.4)) >= 0.97 else 1.0


TWO_VALUES = 0.6    # characters this share or less in their two commonest values: no penalty


TEXT_CHARS, TEXT_LINES, TEXT_VALUES = 16, 2, 4   # characters that are lines of text: so many, line feeds, values


def lines_of_text(values: np.ndarray) -> bool:
    """Characters that are lines of text: two lines and more, each to its line feed, of nothing but letters, digits and
    signs - whatever a meter's zeros are repeated in them."""
    v = np.asarray(values)
    return bool(len(v) >= TEXT_CHARS and np.count_nonzero(v == 0x0A) >= TEXT_LINES
                and np.all((v >= 0x20) & (v <= 0x7E) | (v == 0x09) | (v == 0x0A) | (v == 0x0D))
                and len(np.unique(v)) >= TEXT_VALUES)


def two_values(values: np.ndarray) -> float:
    """1 when the two commonest values are TWO_VALUES of them or less, down to 0.05 when they are all of them: a
    line of two kinds of pulse read as characters (a 1-Wire's write-0 and write-1 slots, each a character). Real
    UART traffic on the bench keeps them at 0.30 at most; a 1-Wire read so, at 0.84 and up."""
    if len(values) < 4:
        return 1.0
    c = np.sort(np.bincount(values.astype(np.int64)))[::-1]
    top = float(c[:2].sum()) / len(values)
    return 1.0 if top <= TWO_VALUES else max(0.05, 1 - (top - TWO_VALUES) / (1 - TWO_VALUES))


def value_bits(values: np.ndarray) -> float:
    """The information of a character, in bits, by how often each value comes (0 for none or one value)."""
    if not len(values):
        return 0.0
    p = np.bincount(values.astype(np.int64)) / len(values)
    p = p[p > 0]
    return float(-(p * np.log2(p)).sum())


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
        s = (m["printable"] ** 4) * min(1.0, m["newlines"] / 2) * (0.5 + 0.5 * min(1.0, 3 * m["word_share"]))
        # (an answer and its line end, "OK" or "ok 42", with no word of three letters: shown, _upper.SHOWN)
        return max(s, 0.3) if m["printable"] == 1.0 and m["bytes"] >= 3 and m.get("ended") else s

    def _checked(self, m):
        ok, bad = m.get("checks_passed", 0), m.get("checks_failed", 0)
        if ok == 0:
            return 0.0
        return (1 - 0.5 ** ok) * ok / (ok + bad)

    _nmea = _checked
    _modbus_rtu = _checked
    _midi = _checked
    _rc = _checked

    def _markers(self, m):
        return m["match_rate"] * (0.5 + 0.5 * m["balanced"]) if m.get("matched") else 0.0

