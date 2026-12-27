"""Lines that are the bits of a number counted up or down (docs/analysis-format.md §4.3; Rust's `counter.rs`): what
picks a channel of a switch, a row of a display, a word of a memory."""
from __future__ import annotations

import numpy as np

MOST = 100_000          # the changes of a line looked at, from its first
BITS = 3                # so many lines and more
STEPS = 8               # ... so many steps and more, once around at least
NEAR = 0.05             # a bit changes with the lowest one this near, of the shortest step


def _bits(low, lines: list, falling: int):
    """The lines that change only where the lowest bit falls (or rises), the more often the lower."""
    e = np.asarray(low.edges[:MOST], np.int64)
    ends = e[int((low.initial & 1) != falling)::2]
    if not len(ends):
        return []
    near = max(2 * int(low.step), NEAR * int(np.diff(e).min()))
    out = []
    for c in lines:
        x = np.asarray(c.edges[:MOST], np.int64)
        x = x[x <= e[-1] + near]
        if c is low or len(x) < 2 or 2 * len(x) > len(e) + 2:
            continue
        k = np.clip(np.searchsorted(ends, x), 1, max(len(ends) - 1, 1))
        off = np.minimum(np.abs(ends[np.minimum(k, len(ends) - 1)] - x), np.abs(ends[k - 1] - x))
        if off.max() <= near:
            out.append((-len(x), c.name, c))
    return [c for _, _, c in sorted(out, key=lambda t: t[:2])]


def find(lines: list, rate: float) -> list[dict]:
    """The bits of a counter, the lowest first, an entry for each; `lines`: those that change and are nothing else."""
    out: list[dict] = []
    for low in sorted(lines, key=lambda c: (-len(c.edges), c.name)):
        e = np.asarray(low.edges[:MOST], np.int64)
        if len(e) <= STEPS or any(d["line"] == low.name for d in out):
            continue
        rest = [c for c in lines if all(d["line"] != c.name for d in out)]
        mid = (e[1:] + e[:-1]) // 2
        for down in (False, True):
            bits = [low, *_bits(low, rest, 0 if down else 1)]
            for n in range(len(bits), BITS - 1, -1):
                v = sum(((np.searchsorted(np.asarray(c.edges[:MOST], np.int64), mid, "right") + int(c.initial)) & 1)
                        << k for k, c in enumerate(bits[:n]))
                a, b = (v[1:], v[:-1]) if down else (v[:-1], v[1:])
                top = int(v.max())
                on = b == a + 1
                around = (b == 0) & (a == top)
                if top >> (n - 1) and around.any() and (on | around).all():
                    step = float(np.median(np.diff(e)))
                    names = [c.name for c in bits[:n]]
                    out += [{"line": x, "does": "counter", "bit": k, "of": names, "top": top, "down": down,
                             "freq_hz": rate / step} for k, x in enumerate(names)]
                    break
            else:
                continue
            break
    return out
