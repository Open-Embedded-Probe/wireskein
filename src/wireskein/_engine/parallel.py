"""A parallel bus (as the Rust core's parallel.rs): eight lines or more that a clock or a strobe takes together, a word
at each of its edges. Nothing in it is checked, so what tells one is that all of them keep clear of that edge, change
for change; `likely` at most. A line that says when the words are good (a camera's HREF) is no bit of them: each time
it does is a transfer. A bus the hints name is read of any number of lines."""
from __future__ import annotations

import re

import numpy as np

from .stack import Node, Stream

PULSES = 16               # of the clock, at least
FEW = 1.25                # a line changes this many times a clock at most
CHANGES = 3               # and so many times in all, at least
LINES = (8, 32)           # so many lines
# So many of them change once in so many clocks or more while the clock runs (an SPI's selects and resets do not, nor
# the lines of other buses, which move in its rests).
BUSY = (5, 16.0)
SHOWN = (3, 64.0)         # and where a line named so says when the words are good (a picture hardly changes)
ODD = 0.02                # the share of a line's changes that may be anywhere
FREE = 0.25               # the part of the clock's period, about its edge, that they all keep clear of, at least
EVIDENCE_BITS = 8.0
SURE = 0.79               # the score, at most (no margin makes that `confirmed`)
GAP = 8.0                 # a rest of this many clocks parts two transfers
# The line that says when the words are good, by its name or as the others rest while it does not:
ENABLES = re.compile(r"(^|[^a-z])(href|h_?sync|hs|hact|de|den|dval|d?valid|lval|lv|v_?sync|vs|fval|fv)$")
HELD = 8                  # so many clocks at a time, the middle one, at least
STILL = 0.02              # the share of the others' changes that may be while it does not ...
MISSED = 16.0             # ... where so many would be, went they on


def _margins(x: np.ndarray, t: np.ndarray) -> tuple[int, int] | None:
    """How long before the clock's edges `t` a line's changes are, and how long after, at least."""
    j = np.searchsorted(t, x, "right")                 # (one with the edge: after it)
    x, j = x[(j > 0) & (j < len(t))], j[(j > 0) & (j < len(t))]
    if not len(x):
        return None
    k = int(ODD * len(x))
    return int(np.sort(t[j] - x)[k]), int(np.sort(x - t[j - 1])[k])


def _running(x: np.ndarray, t: np.ndarray, period: float) -> int:
    """How many of a line's changes are where the clock runs: between two of its edges `t` no rest is between."""
    j = np.searchsorted(t, x, "right")
    j = j[(j > 0) & (j < len(t))]
    return int(np.count_nonzero(t[j] - t[j - 1] <= GAP * period))


def _in_order(names: list[str]) -> list[int]:
    """The lines from the lowest bit up: by the numbers their names end in where they are named alike (D0, D1, ...),
    else as they come in the recording."""
    n = [re.fullmatch(r"(.*?)(\d+)", x) for x in names]
    if all(n) and len({m[1] for m in n}) == 1 and len({int(m[2]) for m in n}) == len(n):
        return sorted(range(len(n)), key=lambda i: int(n[i][2]))
    return list(range(len(names)))


def _of(name: str) -> tuple[str, int] | None:
    m = re.fullmatch(r"(.*?)(\d+)", name)
    return (m[1], int(m[2])) if m else None


def _named(clk, lines: list) -> str | None:
    """What the names of the bus's lines begin with (the D of D0 to D7), of as many lines the first; none where the
    clock is named so too (a device's own names)."""
    heads = [n[0] for c in lines if (n := _of(c.name))]
    head = max(heads, key=heads.count, default=None)
    return None if heads.count(head) < SHOWN[0] or (_of(clk.name) or ("", 0))[0] == head else head


def _quiet(clk, lines: list, others: list) -> list:
    """The lines that change too seldom to tell, or never, and by their names are of the bus: of the numbers up to the
    next eight (D6 and D7, where D0 to D5 are of it)."""
    head = _named(clk, lines)
    if head is None:
        return []
    of = {c.name: n[1] for c in others if (n := _of(c.name)) and n[0] == head}
    first, last = min(of.values()), max(of[c.name] for c in lines if c.name in of)
    end = first + -(-(last - first + 1) // LINES[0]) * LINES[0]
    return [c for c in others if len(c.edges) < CHANGES and of.get(c.name, end) < end]


def _sampled(ch, t: np.ndarray) -> np.ndarray:
    return (np.searchsorted(np.asarray(ch.edges, np.int64), t, "left") + int(ch.initial)) & 1


def _enable(clk, kept: list, others: list, t: np.ndarray) -> tuple[object, int, list, bool] | None:
    """The line that says when the words are good, the level it does it at, the lines of the words, and whether it is
    named so."""
    level = [(c, _sampled(c, t)) for c in kept]
    fits = []
    for c in others:
        v = _sampled(c, t)
        ends = np.flatnonzero(np.diff(v)) + 1
        if not len(ends):
            continue
        named = bool(ENABLES.search(c.name.lower()))
        moves = sum((np.diff(x) != 0).astype(np.int64) for o, x in level if o is not c)
        rate = []
        for on in (0, 1):                              # (how often the others change while it is low, high)
            both = (v[1:] == on) & (v[:-1] == on)
            rate.append((int(np.sum(moves[both])), int(np.count_nonzero(both))))
        for on in (1, 0):
            (m, n), (m_off, n_off) = rate[on], rate[1 - on]
            runs = np.sort(np.diff([0, *ends.tolist(), len(v)])[(v[[0, *ends.tolist()]] == on)])
            if not n or runs[len(runs) // 2] < HELD:
                continue
            rests = len(runs) > 1 and m / n * n_off >= MISSED and m_off <= STILL * m
            if rests or named and (2 * m * max(n_off, 1) >= m_off * n or on == 0):
                fits.append((len(runs), -len(fits), c, on, named))
                break
    if not fits:
        return None
    # (a bit of the words may go as that line does: one named so is taken first, then one not named as they are)
    head = _named(clk, kept)
    fits = ([f for f in fits if f[4]] or [f for f in fits if head is None or (_of(f[2].name) or ("", 0))[0] != head]
            or fits)
    _, _, best, on, named = max(fits, key=lambda f: f[:2])
    return best, on, [c for c in kept if not any(c is f[2] for f in fits)], named


def _node(clk, lines: list, rise: bool, select, score: float, ev: dict, enable=None) -> Node | None:
    e = np.asarray(clk.edges, np.int64)
    t = e[(np.arange(len(e)) + int(clk.initial)) % 2 == (0 if rise else 1)]
    period = float(np.median(np.diff(t))) if len(t) > 1 else 0.0
    on = np.flatnonzero(_sampled(enable[0], t) == enable[1]) if enable is not None else np.arange(len(t))
    t = t[on]
    if not len(t):
        return None
    level = [_sampled(c, t) for c in lines]
    word = sum(v << k for k, v in enumerate(level))
    cut = (np.diff(t) > GAP * period) | (np.diff(on) > 1)
    if select is not None:                             # (a transfer to each select)
        cut |= np.diff(np.searchsorted(np.asarray(select.edges, np.int64), t)) > 0
    at = [0, *(np.flatnonzero(cut) + 1).tolist(), len(t)]
    size = (len(lines) + 7) // 8
    raw = word.astype(">u4").view(np.uint8).reshape(-1, 4)[:, 4 - size:]
    names = [c.name for c in lines]
    roles = {"clk": clk.name, **{f"data{k}": n for k, n in enumerate(names)}}
    if select is not None:
        roles["cs"] = select.name
    if enable is not None:
        roles["en"] = enable[0].name
    # (each word from the clock's edge before the one that takes it to the one after, a period at most)
    i, most = np.searchsorted(e, t), max(2, int(period))
    s = np.maximum(np.where(i > 0, e[np.maximum(i - 1, 0)], 0), t - most // 2)
    end = np.where(i + 1 < len(e), e[np.minimum(i + 1, len(e) - 1)], t + most)
    end = np.maximum(t, np.minimum(end, s + most) - 1)
    items = [{"s": int(s[a]), "e": int(end[z - 1]), "words": z - a, "data": raw[a:z].tobytes().hex()}
             for a, z in zip(at, at[1:])]
    out = Stream("parallel.transfers", items, meta={
        "bits": {"clock": clk.name, "data": names, "sample_edge": "rise" if rise else "fall", "t": t.tolist(),
                 "values": [v.tolist() for v in level]},
        "words": [{"s": a, "e": z, "value": f"{v:0{(len(lines) + 3) // 4}x}"}
                  for a, z, v in zip(s.tolist(), end.tolist(), word.tolist())]})
    return Node("parallel", {"data_bits": len(lines), "sample_edge": "rise" if rise else "fall",
                             **({"en_active": enable[1]} if enable is not None else {})},
                dict(sorted(roles.items())), out, ev, layer_score=score, total=score)


def _found(clk, others: list) -> Node | None:
    """The bus of a clock, where eight lines or more keep to it."""
    e = np.asarray(clk.edges, np.int64)
    if len(e) < 2 * PULSES:
        return None
    lines = [c for c in others if CHANGES <= len(c.edges) <= FEW * len(e) / 2 + 2]
    more = _quiet(clk, lines, others)
    rest = [c for c in others if not any(c is q for q in more)]
    need = max(LINES[0] - len(more), SHOWN[0])
    if len(lines) < need:
        return None
    best = None
    for rise in (True, False):
        t = e[(np.arange(len(e)) + int(clk.initial)) % 2 == (0 if rise else 1)]
        level = [_sampled(c, t) for c in lines]
        vary = [(c, m) for c, v in zip(lines, level) if v.any() and not v.all()
                and (m := _margins(np.asarray(c.edges, np.int64), t))]
        if len(vary) < need:
            continue
        a, b = (float(np.median([m[k] for _, m in vary])) for k in (0, 1))
        kept = [(c, m) for c, m in vary if m[0] >= a / 2 and m[1] >= b / 2]
        if not need <= len(kept) <= LINES[1] - len(more):
            continue
        a, b = (min(m[k] for _, m in kept) for k in (0, 1))
        select = next((c for c, v in zip(lines, level) if not v.any()), None)
        if best is None or min(a, b) > best[0]:
            best = min(a, b), rise, [c for c, _ in kept], (a + b) / float(np.median(np.diff(t))), select, len(t)
    if best is None:
        return None
    _, rise, kept, free, select, n = best
    t = e[(np.arange(len(e)) + int(clk.initial)) % 2 == (0 if rise else 1)]
    period = float(np.median(np.diff(t)))
    enable = _enable(clk, kept, [c for c in rest if len(c.edges) <= len(e) / 2 / HELD + 2], t)
    if enable is not None and len(enable[2]) < need:
        enable = None
    lively, often = SHOWN if enable is not None and enable[3] else BUSY
    moves = [_running(np.asarray(c.edges, np.int64), t, period) for c in kept]
    if free < FREE or sum(m * often >= n for m in moves) < lively:
        return None
    changes = sum(len(c.edges) for c in kept)
    score = SURE * (1 - 0.5 ** (-np.log2(1 - min(free, 0.9)) * changes / EVIDENCE_BITS / len(kept)))
    if select is None:                                 # (a select may change twice a recording)
        select = next((c for c in rest if 0 < len(c.edges) < CHANGES and not _sampled(c, t).any()), None)
    kept = [*(kept if enable is None else enable[2]), *more]
    order = _in_order([c.name for c in kept])
    return _node(clk, [kept[i] for i in order], rise, select, float(score),
                 {"words": n, "changes": changes, "clear": round(float(min(free, 1.0)), 3)}, enable)


def _given(b: dict, chs: dict) -> Node | None:
    """A bus the hints name, on the edge they say (else a strobe's or a clock's rise), however little it says."""
    pins = b.get("pins") or {}
    data = sorted((r for r in pins if re.fullmatch(r"data\d*", r)), key=lambda r: int(r[4:] or 0))
    clk, lines = chs.get(pins.get("clk")), [chs.get(pins[r]) for r in data]
    if clk is None or not lines or None in lines or len(lines) > LINES[1]:
        return None
    params = b.get("params") or {}
    enable = chs.get(pins.get("en"))
    return _node(clk, lines, params.get("sample_edge") != "fall", chs.get(pins.get("cs")), SURE, {"given": True},
                 (enable, 0 if params.get("en_active") == 0 else 1) if enable is not None else None)


def nodes(cap, hints: dict | None = None, taken: set | None = None) -> list[Node]:
    """The parallel buses of a part; `taken`: the clocks another reader read."""
    chs = {c.name: c for c in cap.channels}
    out = []
    for b in (hints or {}).get("buses") or []:
        if b.get("protocol") == "parallel" and (n := _given(b, chs)) is not None:
            out.append(n)
    done = {n.roles["clk"] for n in out} | (taken or set())
    moving = [c for c in cap.channels if len(c.edges)]
    for clk in moving if len(cap.channels) > LINES[0] and len(moving) > SHOWN[0] else ():
        if clk.name not in done and (n := _found(clk, [c for c in cap.channels if c is not clk])) is not None:
            out.append(n)
    return out
