"""The bits of a microphone (PDM) on a clock beside them: one bit after another whose share of ones is the sound, with
no frame and no word in them (the Rust core's `pdm.rs`). No bus that is claimed; a claim of its lines that is not sure
(an LED string's, an SWD's) is none."""
from __future__ import annotations

import math

import numpy as np

MOST = 100_000               # the changes of a line looked at, from its first
HZ = (3e5, 5e6)              # the clock: so often, ...
HIGH = (0.4, 0.6)            # ... high this share of the time, ...
ODD = 50                     # ... all but one period in so many within a quarter of the middle one
CHANGES = 500                # so many changes, ...
ON_EDGES = (0.98, 0.4)       # ... this share of them so soon after the clock's edges (in periods) of one way, ...
OF_EACH = 0.1                # ... or of both (two microphones), each with this share of them at least
BITS = (1024, 0.2)           # so many bits and more, a change for each five and more
ALIKE = (19, 2.5)            # the ones among so many in a row are nearly as many as among the next: the square of the
                             # difference (9.5 where they are any bits)
WORDS = (8, 16, 24, 32, 64)  # not the same again and again, as words are: so many bits on, ...
SAME = 0.9                   # ... this share of them
SOUND = 64                   # the sound: the ones among so many


def clock(edges, rate: float) -> float | None:
    """The frequency of a line that is a microphone's clock by itself: steady, high half the time, as fast as theirs."""
    e = np.asarray(edges[:MOST], np.int64)
    if len(e) < 2 * BITS[0]:
        return None
    n = (len(e) - 1) // 2
    f = rate * n / float(e[2 * n] - e[0])
    if not HZ[0] <= f <= HZ[1]:
        return None
    per = e[2::2] - e[:-2:2]
    first = e[1::2][:len(per)] - e[:-2:2]
    m = int(np.partition(per, len(per) // 2)[len(per) // 2])
    odd = int(np.count_nonzero(4 * np.abs(per - m) > m))
    return f if odd * ODD <= len(per) and HIGH[0] <= int(first.sum()) / int(per.sum()) <= HIGH[1] else None


def read(clock_edges, data_edges, initial: int, rate: float) -> tuple[float, list[float]] | None:
    """The bits after the clock's edges of one way, or of both ways (two microphones): the clock's frequency, and how
    loud each is (dB of the loudest there can be)."""
    if len(data_edges) < CHANGES or (f := clock(clock_edges, rate)) is None:
        return None
    ce, every = np.asarray(clock_edges[:MOST], np.int64), np.asarray(data_edges, np.int64)
    a, b = np.searchsorted(every, (ce[0], ce[-1]), "left")
    de = every[a:b]
    if len(de) < CHANGES:
        return None
    at = np.searchsorted(ce, de, "right") - 1
    if np.count_nonzero(de - ce[at] <= ON_EDGES[1] * rate / f) < ON_EDGES[0] * len(de):
        return None
    odd = int(np.count_nonzero(at & 1))
    if odd >= ON_EDGES[0] * len(de):
        ways = [0]                                       # (read at the edge it does not change after)
    elif odd <= (1 - ON_EDGES[0]) * len(de):
        ways = [1]
    elif min(odd, len(de) - odd) >= OF_EACH * len(de):
        ways = [0, 1]
    else:
        return None
    levels = [_loud((int(initial) + int(a) + np.searchsorted(de, ce[w::2], "left")) & 1) for w in ways]
    return None if None in levels else (f, levels)


def _loud(bits) -> float | None:
    """How loud the sound of a microphone's bits is, in dB of the loudest there can be; None: they are none."""
    n = len(bits)
    if n < BITS[0] or np.count_nonzero(bits[1:] != bits[:-1]) < BITS[1] * n:
        return None
    if any(np.count_nonzero(bits[w:] == bits[:-w]) >= SAME * (n - w) for w in WORDS):
        return None

    def ones(of: int):
        return bits[:n // of * of].reshape(-1, of).sum(axis=1).astype(np.int64)
    few = ones(ALIKE[0])
    if int((np.diff(few) ** 2).sum()) > ALIKE[1] * (len(few) - 1):
        return None
    sound = ones(SOUND)
    m, total = len(sound), int(sound.sum())
    power = (int((sound ** 2).sum()) * m - total * total) / (m * m) / (SOUND / 2) ** 2
    return math.floor(10 * math.log10(max(2 * power, 1e-10)) * 10 + 0.5) / 10


def no_claims(view, hints: dict | None, claims: list) -> list:
    """The claims without those that are not sure and have a microphone's line among theirs, but where the hints name
    it."""
    if all(c.verdict != "ambiguous" for c in claims):
        return claims
    clocks = [c for c in view.channels if clock(c.edges, view.rate) is not None]
    named = (hints or {}).get("pins") or {}
    mics = {d.name for d in view.channels if clocks and d.name not in named and any(
        c.name != d.name and read(c.edges, d.edges, d.initial, view.rate) for c in clocks)}
    return [c for c in claims if c.verdict != "ambiguous" or not mics & set(c.roles.values())]
