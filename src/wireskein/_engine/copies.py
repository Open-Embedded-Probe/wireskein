"""Lines recorded twice (the Rust core's `copies.rs`): one signal at two places, before and after a level shifter or a
buffer, or handed back (JTAG's RTCK). A bus read on either is the same bus, so neither reading is surer than the other
and both came out ambiguous. Where a claim holds one line of such a pair and not the other, the part is read again
without the second; the seconds that make a whole bus of their own are that bus again, a claim of theirs."""
from __future__ import annotations

from dataclasses import replace

import numpy as np

FEWEST = 16        # changes of a line, at least, to be told a copy by itself
NEAR = 0.25        # of the line's median run: a copy's changes come no later than this ...
NEAR_TICKS = 2     # ... or this many ticks, the longer
APART = 0.01       # the share of changes with none of the other's beside them, at most (a spike on one side)
RANK = {"ambiguous": 0, "likely": 1, "confirmed": 2}


def lag(a, b) -> int | None:
    """How far b's changes come after a's (the median, in ticks), where the two are one signal: the same levels, each
    change of one beside the other's."""
    x, y = np.asarray(a.edges, np.int64), np.asarray(b.edges, np.int64)
    if len(x) < 2 or abs(len(x) - len(y)) > 2 + max(len(x), len(y)) // 50:
        return None
    near = max(NEAR_TICKS, int(NEAR * float(np.median(np.diff(x)))))
    most = max(APART * len(x), 2.0 if len(x) >= FEWEST else 0.0)
    if len(x) == len(y) and a.initial == b.initial and np.abs(y - x).max() <= near:
        lags = np.sort(y - x)                    # (each change beside its own: the usual pair)
        return int(lags[len(lags) // 2])
    lags, i, j, alone = [], 0, 0, 0
    x, y = x.tolist(), y.tolist()
    while i < len(x) and j < len(y) and alone <= most:
        if (a.initial ^ (i & 1)) == (b.initial ^ (j & 1)) and abs(y[j] - x[i]) <= near:
            lags.append(y[j] - x[i])
            i += 1
            j += 1
        else:
            alone += 1
            if x[i] <= y[j]:
                i += 1
            else:
                j += 1
    if alone + (len(x) - i) + (len(y) - j) > most or not lags:
        return None
    return sorted(lags)[len(lags) // 2]


def _sets(view, asked) -> list[list[str]]:
    """The lines that are one signal, in sets (each in the part's order, its first the one kept): those of FEWEST
    changes or more, and, where there are such, those of fewer."""
    out: list[list] = []
    for c in view.channels:
        if c.name in asked:
            continue
        s = next((s for s in out if lag(s[0], c) is not None), None)
        if s is None:
            out.append([c])
        else:
            s.append(c)
    out = [s for s in out if len(s) > 1]
    if all(len(s[0].edges) < FEWEST for s in out):
        return []
    if len(out) == 1:
        # (one line alone recorded twice: the one it leaves from first, a clock before its return)
        first = out[0][0]
        out[0].sort(key=lambda c: lag(first, c) or 0)
    return [[c.name for c in s] for s in out]


def settle(view, hints: dict | None, res, read):
    """The part's result, or what is read without the lines recorded twice (`read`: the result of a view), where that is
    surer: no claim less sure for it, and one more sure, a second bus found, or the two sides told apart."""
    several = [c for c in res.claims if len(c.roles) > 1 and c.verdict in RANK]
    if not several:
        return res
    h = hints or {}
    # (a line the hints name is the one asked for)
    asked = {*(h.get("pins") or {}), *(p for b in h.get("buses") or [] for p in (b.get("pins") or {}).values())}
    sets = _sets(view, asked)

    def held(c, s):
        return sum(n in c.roles.values() for n in s)

    torn = [c for c in several if any(0 < held(c, s) < len(s) for s in sets)]
    if not torn:
        return res
    of, found = [], torn
    while more := [s for s in sets if s not in of and any(held(c, s) for c in found)]:
        # (again with those a claim held none of before: more lines than a reader looks at)
        of += more
        left = {n for s in of for n in s[1:]}
        out = read(replace(view, channels=[c for c in view.channels if c.name not in left]))
        found = [c for c in out.claims if len(c.roles) > 1 and any(c.protocol == t.protocol for t in torn)]
    for k in range(1, max(map(len, of))):
        first = {s[k]: s[0] for s in of if len(s) > k}
        if len(first) < 2:
            break
        again = read(replace(view, channels=[c for c in view.channels if c.name in first]))
        for c in again.claims:
            # the same bus on its other lines, no reading of what is left of them
            names = {first[n] for n in c.roles.values()}
            if len(c.roles) > 1 and RANK.get(c.verdict, 0) and any(
                    o.protocol == c.protocol and names <= set(o.roles.values()) for o in out.claims):
                out.claims.append(c)
        out.roots.extend(again.roots)

    def worth(claims):
        return sum(RANK.get(c.verdict, 0) for c in claims)

    kept = all(any(c.protocol == t.protocol and RANK.get(c.verdict, 0) >= RANK[t.verdict] for c in out.claims)
               for t in torn)
    mixed = any(held(c, s) > 1 for c in torn for s in of)
    return out if kept and (worth(out.claims) > worth(res.claims)
                            or mixed and worth(out.claims) == worth(res.claims)) else res
