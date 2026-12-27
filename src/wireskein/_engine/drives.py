"""Motors by the lines that drive them or come back from them (docs/analysis-format.md §4.3; Rust's `drives.rs`): the two
halves of a bridge, the three Hall sensors of a brushless motor, a stepper driver's STEP and DIR."""
from __future__ import annotations

import itertools
import math
import re

import numpy as np

MOST = 100_000                   # the changes of a line looked at, from its first
BRIDGE = (20, 0.1, 0.9)         # the two halves of a bridge: so many periods and more; both are off between them for this
                                 # share of a period at most; this share of the times one goes off the other comes on next
PHASES = 1.01                    # the three bridges of a motor's three phases: their frequencies this near
HALLS = (18, 0.95, 0.2)          # three Hall sensors: so many steps and more, this share of them to the next or the one
                                 # before; changes this near (of a step) are of one step
RING = (1, 3, 2, 6, 4, 5)        # ... where in an electrical turn they are, a bit each
STEP = re.compile(r"(?i)^(.*?)(step|stp|pulse?|pul)(.*)$")       # a stepper driver's lines by their names
DIR = re.compile(r"(?i)^(.*?)(dir(?:ection)?)(.*)$")
MAINS = ((100.0, 120.0), 0.015)  # the mains' half waves (50 and 60 Hz) this near; so many of them at least, this share
FIRED = (12, 0.9, 0.02)          # ... with one start of the gate, the starts apart by this share of a half wave
STEPS = 8                        # ... so many steps and more


def _edges(c) -> np.ndarray:
    return np.asarray(c.edges[:MOST], np.int64)


def _s(ticks: float, rate: float) -> float:
    return float(np.floor(ticks / rate * 1e9 + 0.5) / 1e9)


def bridge(a, b, rate: float) -> dict | None:
    """The two halves of a bridge: one on while the other is off, both off for a while between (the dead time). On is
    high, or low where they are never both high. How often, how long the one is on (of a period), the least and the most
    dead time, and how often both were on."""
    ea, eb = _edges(a), _edges(b)
    n = min(len(ea), len(eb))
    if n < 2 * BRIDGE[0] or abs(len(ea) - len(eb)) > 0.1 * n:
        return None
    end = min(ea[-1], eb[-1])
    t = np.concatenate((ea, eb))
    of = np.concatenate((np.zeros(len(ea), np.int8), np.ones(len(eb), np.int8)))
    order = np.lexsort((of, t))
    t, of = t[order], of[order]
    keep = t <= end
    t, of = t[keep], of[keep]
    la = (int(a.initial) + np.cumsum(of == 0)) & 1
    lb = (int(b.initial) + np.cumsum(of == 1)) & 1
    long = np.diff(t)
    turns = (len(ea) - 1) // 2
    period = float(ea[2 * turns] - ea[0]) / turns
    for on in (1, 0):
        off = (la[:-1] != on) & (lb[:-1] != on)          # (from each change to the next: both off, both on)
        both = (la[:-1] == on) & (lb[:-1] == on) & (long > 0)
        dead = off & (long > 0)
        # (from one to the other: the changes about it are of two lines)
        over = dead[1:] & (of[1:-1] != of[2:])
        gaps = long[1:][over]
        if len(gaps) < BRIDGE[2] * n or len(gaps) < BRIDGE[2] * np.count_nonzero(dead[1:]) \
                or np.median(gaps) > BRIDGE[1] * period or 20 * np.count_nonzero(both) > len(gaps):
            continue
        ends = np.sort(gaps)
        cut = len(ends) // 50                            # (a pulse left out leaves a longer one)
        return {"does": "bridge", "freq_hz": rate / period, "on": on, "dead_s": [_s(int(ends[0]), rate), _s(
            int(ends[-1 - cut]), rate)], "both_on": int(np.count_nonzero(both))}
    return None


def halls(lines, rate: float) -> dict | None:
    """The three Hall sensors of a brushless motor: a third of an electrical turn apart, one of them changing at each
    step. The steps the way of most and back, the lines in the order they turn, the electrical turns a second."""
    t = sorted((int(e), k) for k, c in enumerate(lines) for e in _edges(c))
    if len(t) < HALLS[0]:
        return None
    gaps = sorted(b[0] - a[0] for a, b in itertools.pairwise(t))
    near = HALLS[2] * gaps[len(gaps) // 2]
    state = sum((int(c.initial) & 1) << k for k, c in enumerate(lines))
    states, at, last = [state], [], None
    for x, k in t:
        state ^= 1 << k
        if last is not None and x - last <= near:
            states[-1] = state
        else:
            states.append(state)
            at.append(x)
        last = x
    place = {s: k for k, s in enumerate(RING)}
    p = [place.get(s) for s in states]
    by = [None if a is None or b is None else (b - a) % 6 for a, b in itertools.pairwise(p)]
    on, back = by.count(1), by.count(5)
    if on + back < HALLS[1] * len(by) or len({x for x in p if x is not None}) < 6 or len(at) < HALLS[0]:
        return None
    names = [c.name for c in lines]
    apart = sorted(b - a for a, b in itertools.pairwise(at))
    return {"does": "halls", "order": names if on >= back else [names[0], names[2], names[1]],
            "steps": [max(on, back), min(on, back)],
            "freq_hz": [rate / (6 * apart[-1 - len(apart) // 50]), rate / (6 * max(apart[len(apart) // 50], 1))]}


def step_and_dir(step, way, rate: float) -> dict | None:
    """A stepper driver's STEP and DIR, by their names: the steps while DIR is high and while it is low, how fast the
    fastest come."""
    a, b = STEP.match(step.name), DIR.match(way.name)
    if not a or not b or (a[1].lower(), a[3].lower()) != (b[1].lower(), b[3].lower()):
        return None
    e = _edges(step)[int(step.initial) & 1:][::2]
    if len(e) < STEPS or len(way.edges) > len(e):
        return None
    high = (int(way.initial) + np.searchsorted(_edges(way), e, "right")) & 1
    d = np.sort(np.diff(e))
    return {"does": "steps", "steps": [int(high.sum()), int(len(e) - high.sum())],
            "most_hz": rate / float(max(d[len(d) // 50], 1))}


def a_tacho(name: str) -> bool:
    """Whether a line's name is a fan's tacho."""
    name = name.lower()
    return "tach" in name or "rpm" in name or name == "fg"


def dimmer(zero, gate, rate: float) -> dict | None:
    """A dimmer: the mains' zero crossings, and a triac's gate fired some time after each."""
    z, g = (np.asarray(c.edges[:MOST], np.int64)[::2] for c in (zero, gate))
    if len(z) < FIRED[0] or len(g) < FIRED[0] // 2:
        return None
    per = np.sort(np.diff(z))
    half = float(per[len(per) // 2])
    mains = next((m for m in MAINS[0] if abs(rate / half / m - 1) <= MAINS[1]), None)
    if mains is None or per[0] < 0.95 * half or per[-1] > 1.05 * half:
        return None
    late, none = [], 0
    for a, b in zip(z, z[1:]):
        x = g[np.searchsorted(g, a):np.searchsorted(g, b)]
        if len(x) > 1:
            return None
        if len(x):
            late.append(float(x[0] - a) / half)
        else:
            none += 1
    if not late or none > (1 - FIRED[1]) * (len(z) - 1) or max(late) - min(late) < FIRED[2]:
        return None

    def power(x: float) -> float:
        p = 1 - x + math.sin(math.tau * x) / math.tau
        return math.floor(min(max(p, 0.0), 1.0) * 100 + 0.5) / 100
    first, last = min(late), max(late)
    return {"does": "dimmer", "mains_hz": int(mains / 2),
            "delay_s": [_s(math.floor(x * half + 0.5), rate) for x in (first, last)], "power": [power(last), power(first)]}


def find(lines: list, rate: float) -> list[dict]:
    """An entry for each of the lines that are such a set together."""
    out, used = [], set()

    def told(d: dict, parts) -> None:
        for c, more in parts:
            used.add(c.name)
            out.append({"line": c.name, **d, **more})
    free = [c for c in lines if len(c.edges)]
    for a, b in itertools.permutations(free, 2):
        if used.isdisjoint((a.name, b.name)) and (d := step_and_dir(a, b, rate)):
            told(d, ((a, {"part": "step", "with": b.name}), (b, {"part": "dir", "with": a.name})))
        if used.isdisjoint((a.name, b.name)) and (d := dimmer(a, b, rate)):
            told(d, ((a, {"part": "zero", "with": b.name}), (b, {"part": "gate", "with": a.name})))
    for three in itertools.combinations(free, 3):
        n = [len(c.edges) for c in three]
        if used.isdisjoint(c.name for c in three) and max(n) - min(n) <= max(2, 0.1 * max(n)) and (
                d := halls(three, rate)):
            told(d, ((c, {}) for c in three))
    for a, b in itertools.combinations(free, 2):
        if used.isdisjoint((a.name, b.name)) and (d := bridge(a, b, rate)):
            told(d, ((a, {"with": b.name}), (b, {"with": a.name})))
    # three bridges at one frequency, no more and no fewer: a three-phase motor's, each told which of them it is
    bridges = [d for d in out if d["does"] == "bridge"]
    hz = [d["freq_hz"] for d in bridges]
    if len(bridges) == 6 and max(hz) <= PHASES * min(hz):
        for k, d in enumerate(bridges):
            d["phase"] = k // 2 + 1
    return out
