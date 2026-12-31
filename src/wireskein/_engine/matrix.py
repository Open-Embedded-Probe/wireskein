"""Lines told one after another and the lines beside them that go with each (docs/analysis-format.md §4.3; Rust's
`matrix.rs`): a keypad's rows and columns, a display's digits and segments."""
from __future__ import annotations

import itertools
import math
import re

import numpy as np

MOST = 100_000                   # the changes of a line looked at, from its first
ROWS = (3, 8, 0.1)               # the rows of a key matrix, told one after another: so many lines and more, so many times
                                 # and more, as long as each other this near (overlapping less)
ALIKE = 0.02                     # ... those as long as each other so near before others
COLUMN = (0.3, 0.8, 3.0)         # a column changes this near (of a row's time) a row's ends, this share of its changes;
                                 # more keys at once, on the average, are a display's segments
BREAK_S = 20e-3                  # a key let go for less is held on (it bounces)
SEGMENTS = 5                     # a display has so many segments and more that change
SEGMENT = re.compile(r"(?i)^(?:seg(?:ment)?[_ -]?)?(a|b|c|d|e|f|g|dp|h)$")      # ... by their names
SHOWN = {0x3F: "0", 0x06: "1", 0x5B: "2", 0x4F: "3", 0x66: "4", 0x6D: "5", 0x7D: "6", 0x7C: "6", 0x07: "7", 0x27: "7",
         0x7F: "8", 0x6F: "9", 0x67: "9", 0x77: "A", 0x39: "C", 0x5E: "d", 0x79: "E", 0x71: "F", 0x76: "H", 0x38: "L",
         0x73: "P", 0x50: "r", 0x54: "n", 0x5C: "o", 0x58: "c", 0x3E: "U",
         0x1C: "u", 0x78: "t", 0x74: "h", 0x6E: "y", 0x1E: "J", 0x40: "-", 0x00: " "}
READ = 0.95                      # ... this share of what is lit are such figures
HELD = 3                         # a text is shown for so many rounds and more
TEXTS = 16                       # ... those told at most
FIGURES = 3                      # a digit alone: so many different figures and more


def _secs(ticks, rate: float) -> float:
    return math.floor(ticks / rate * 1e7 + 0.5) / 1e7


def _pulses_at(c, level: int) -> list[tuple[int, int]]:
    """Its pulses at a level, whole ones: from and to."""
    e = [int(x) for x in c.edges[int(c.initial == level):MOST]]
    return list(zip(e[::2], e[1::2]))


def _apart(a: list[tuple[int, int]], b: list[tuple[int, int]], most: float) -> bool:
    """Whether the pulses of two lines overlap by no more than so much, but one in twenty."""
    t = sorted(a + b)
    return 20 * sum(x[1] - y[0] > most for x, y in itertools.pairwise(t)) <= len(t)


def find(lines: list, rate: float) -> list[dict]:
    """A key matrix: lines told one after another, again and again (its rows), and lines that are at the same level while
    one of them is (its columns, a key held); none where no key was. Or a display whose digits are lit so (its segments
    beside them). An entry for each of its lines; `lines`: those that never change too."""
    for level in (0, 1):
        told = []
        for c in lines:
            p = _pulses_at(c, level)
            if len(p) >= ROWS[1]:
                w = sorted(b - a for a, b in p)
                m = w[len(w) // 2]
                odd = sum(abs(x - m) > max(ROWS[2] * m, 2 * c.step) for x in w)
                if m >= 3 * max(int(c.step), 1) and 10 * odd <= len(w):
                    told.append((p[0][0], c.name[:1] in "Cc" or bool(SEGMENT.match(c.name)), c, p, m))
        # (a row is told, then its column answers)
        told.sort(key=lambda t: t[:2])
        for first in told:
            rows, near = [first], max(ALIKE * first[4], 1.5 * first[2].step)
            for t in sorted(told, key=lambda t: int(abs(t[4] - first[4]) / near)):
                if t is not first and t[0] >= first[0] and abs(t[4] - first[4]) <= ROWS[2] * first[4] \
                        and abs(len(t[3]) - len(first[3])) <= 1 \
                        and all(_apart(t[3], x[3], ROWS[2] * first[4]) for x in rows):
                    rows.append(t)
            if len(rows) >= ROWS[0] and (d := _columns(lines, rows, level, first[4], rate)):
                return d
    return _one_digit(lines, rate)


def _figure(lit: int, six: bool) -> str | None:
    """The figure of the segments lit; `six`: a 6 with its top is shown too, so one without it is a b."""
    return "b" if six and lit & 0x7F == 0x7C else SHOWN.get(lit & 0x7F)


def _one_digit(lines: list, rate: float) -> list[dict]:
    """A digit alone, its segments' lines held as they are (named A to G, DP): each figure it shows for a while."""
    named = {m[1].lower().replace("h", "dp"): c for c in lines if (m := SEGMENT.match(c.name))}
    if not set("abcdefg") <= set(named):
        return []
    seven = [named[k] for k in [*"abcdefg", "dp"] if k in named]
    t = np.unique(np.concatenate([[0], *(np.asarray(c.edges[:MOST], np.int64) for c in seven)])).astype(np.int64)
    t = t[np.append(np.diff(t) >= BREAK_S * rate, True)]
    lit = [int(x) for x in sum((((np.searchsorted(np.asarray(c.edges[:MOST], np.int64), t, "right") + int(c.initial)) & 1)
                                << k) for k, c in enumerate(seven))]
    best = None
    for off in (0, (1 << len(seven)) - 1):
        six = any((x ^ off) & 0x7F == 0x7D for x in lit)
        told = [f + ("." if (x ^ off) & 0x80 else "") for x in lit if (f := _figure(x ^ off, six))]
        read, told = len(told), [x for x in told if x != " "]
        digits = sum(x[0].isdigit() for x in told)
        if best is None or (read, digits) > best[:2]:
            best = read, digits, told
    names = {c.name for c in seven} if best[0] >= READ * len(lit) and len(set(best[2])) >= FIGURES else ()
    return [{"line": c.name, "does": "digits", "part": "segment", "shows": best[2][:TEXTS]} for c in lines if c.name in names]


def _columns(lines: list, rows: list, level: int, width: float, rate: float) -> list[dict]:
    names = [t[2].name for t in rows]
    ends = np.array(sorted(x for t in rows for p in t[3] for x in p), np.int64)
    n = min(len(t[3]) for t in rows)
    mid = np.array([[(a + b) // 2 for a, b in t[3][:n]] for t in rows], np.int64)
    period = float(mid[0][-1] - mid[0][0]) / (n - 1)
    # (each row once in a round)
    if any(10 * np.count_nonzero(np.abs(np.diff(m) - period) > 0.5 * period) > n for m in mid):
        return []
    out, held, near_ends = [], 0.0, set()
    for c in lines:
        e = np.asarray(c.edges[:MOST], np.int64)
        if c.name in names or not len(e):
            continue
        k = np.clip(np.searchsorted(ends, e), 1, len(ends) - 1)
        near = np.minimum(np.abs(ends[k] - e), np.abs(e - ends[k - 1])) <= max(COLUMN[0] * width, 2 * c.step)
        if np.count_nonzero(near) < COLUMN[1] * len(e):
            continue
        near_ends.add(c.name)
        keys = []
        for name, m in zip(names, mid):
            down = ((np.searchsorted(e, m, "right") + int(c.initial)) & 1) == level
            held += np.count_nonzero(down) / n
            spans: list[list[int]] = []
            for t in m[down].tolist():
                if spans and t - spans[-1][1] <= max(1.5 * period, BREAK_S * rate + period):
                    spans[-1][1] = t
                else:
                    spans.append([t, t])
            if spans:
                long = [b - a + period for a, b in spans]
                keys.append({"row": name, "presses": len(spans),
                             "held_s": [_secs(min(long), rate), _secs(max(long), rate)]})
        if keys:
            out.append({"line": c.name, "does": "keys", "part": "column", "freq_hz": rate / period, "keys": keys})
    if held > COLUMN[2]:
        return _digits(lines, rows, near_ends, mid, rate / period)
    if not out:
        return []
    return [{"line": x, "does": "keys", "part": "row", "freq_hz": rate / period, "rows": names} for x in names] + out


def _digits(lines: list, rows: list, near_ends: set, mid, hz: float) -> list[dict]:
    """A display's digits, lit one after another, and its segments: what it shows, where the seven segments' lines are
    named (A to G, DP) or beside each other in that order."""
    segments = [c for c in lines if c.name in near_ends]
    if len(segments) < SEGMENTS:
        return []
    of = [t[2].name for t in rows]
    digits = [c for c in lines if c.name in of]              # (from left to right as they were captured)
    named = {m[1].lower().replace("h", "dp"): c for c in lines if c.name not in of and (m := SEGMENT.match(c.name))}
    first, last = lines.index(segments[0]), lines.index(segments[-1])
    seven = [named[k] for k in "abcdefg"] + [named[k] for k in ["dp"] if k in named] if set("abcdefg") <= set(named) \
        else [c for c in lines[first:last + 1] if c.name not in of]
    d = {"does": "digits", "freq_hz": hz, "digits": [c.name for c in digits]}
    if len(seven) in (7, 8):
        at = np.array([mid[of.index(c.name)] for c in digits])
        lit = sum((((np.searchsorted(np.asarray(c.edges[:MOST], np.int64), at, "right") + int(c.initial)) & 1) << k)
                  for k, c in enumerate(seven))
        shows = [x for off in (0, 0xFF) if (x := _shown(lit ^ (off & (1 << len(seven)) - 1)))]
        if shows:
            d["shows"] = max(shows)[1]
    parts = {c.name: "segment" for c in [*segments, *(seven if "shows" in d else [])]} | dict.fromkeys(of, "digit")
    return [{"line": c.name, **d, "part": parts[c.name]} for c in lines if c.name in parts]


def _shown(lit) -> tuple[int, list[str]] | None:
    """The texts of a display from the segments lit (a row a digit, a column a round), and how many figures they have; None
    where they are no figures."""
    six = bool(np.any(lit & 0x7F == 0x7D))
    figures = np.vectorize(lambda x: _figure(int(x), six), otypes=[object])(lit)
    if np.count_nonzero(figures != None) < READ * lit.size or not np.any((figures != " ") & (figures != None)):  # noqa: E711
        return None
    told, some = [], 0
    rounds = ["".join((x or "?") + ("." if int(v) & 0x80 else "") for x, v in zip(f, b)) for f, b in zip(figures.T, lit.T)]
    for text, same in itertools.groupby(rounds):
        if len(list(same)) >= HELD and (not told or told[-1] != text):
            told.append(text)
    some = sum(x.isdigit() for t in told for x in t)
    return (some, told[:TEXTS]) if told and some else None
