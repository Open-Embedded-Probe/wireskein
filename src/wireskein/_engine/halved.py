"""Lines that are one clock halved again and again, and nothing beside them: the bits of a free-running counter (a
timer's outputs, a 74HC4040, the demo device's demo:counter). No bus is made of them, and the search for one is at its
slowest there: every line changes all the time, and fits as the clock of every slower one (the Rust core's
`halved.rs`)."""
from __future__ import annotations

import numpy as np

LINES = 3               # so many lines and more, each half the one before ...
CHANGES = 8             # ... and of so many changes and more (one more line where they are divided further: an I2S's
#                         MCLK, BCLK and LRCK are three)


def _steady(e) -> bool:
    periods = e[2:] - e[:-2]
    return bool(periods.max() <= 2 * periods.min())


def _halves(a, b, end: int) -> int:
    """2^m where `b` changes at every 2^m-th change of `a` to the level `end`, from the first to the last
    (a quarter of `a`'s shortest level off at most: a Gray code's bits change half way between), else 0."""
    e, x = np.asarray(a.edges, np.int64), np.asarray(b.edges, np.int64)
    ends = e[int((int(a.initial) & 1 ^ 1) != end)::2]
    near = int(np.diff(e).min()) // 4 if len(e) > 1 else 0
    at = np.searchsorted(ends, x - near)
    if at[-1] >= len(ends) or (np.abs(ends[at] - x) > near).any():
        return 0
    if len(x) == 1:
        return 1
    every = int(at[1] - at[0])
    whole = (every > 0 and every & (every - 1) == 0 and int(at[0]) < every and bool((np.diff(at) == every).all())
             and len(ends) <= int(at[0]) + len(x) * every)
    return every if whole else 0


def one_counter(channels) -> bool:
    """Whether every line that changes is a bit of one counter: the fastest a clock with no gaps, each next one
    changing at every 2nd, 4th, 8th.. of the falls (counting down: of the rises) of the one before."""
    moving = [c for c in channels if len(c.edges)]
    count = sum(len(c.edges) >= CHANGES for c in moving)
    if count < LINES:
        return False
    for end in (0, 1):
        # (of two that change once, the one that goes to the level the next one changes at is the lower)
        of = sorted(moving, key=lambda c: (-len(c.edges), (int(c.initial) ^ len(c.edges) ^ end) & 1, c.name))
        if _steady(np.asarray(of[0].edges, np.int64)):
            by = [_halves(a, b, end) for a, b in zip(of, of[1:])]
            if all(k == 1 or k and count > LINES for k in by):
                return True
    return False


def upper_bits(channels) -> list[str]:
    """The bits of a counter beside other lines, all but its lowest: where the line that changes the most is a clock
    with no gaps, and three lines and more are each half the one before. (Not a display's row lines, whose clock is
    faster; not an I2S's, divided further. The lowest may be the clock of what is beside them.)"""
    low = min(channels, key=lambda c: (-len(c.edges), c.name), default=None)
    if low is None or len(low.edges) < CHANGES << LINES or not _steady(np.asarray(low.edges, np.int64)):
        return []
    found: list[str] = []
    for end in (0, 1):
        of = [low]
        while True:
            last = of[-1]
            of += [c for c in channels if len(c.edges) >= CHANGES
                   and abs(2 * len(c.edges) - len(last.edges)) <= 2 and all(o.name != c.name for o in of)
                   and _halves(last, c, end) == 1][:1]
            if of[-1] is last:
                break
        found = max(found, [c.name for c in of[1:]], key=len)
    return found if len(found) >= LINES else []
