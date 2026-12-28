"""Lines that go with a bus and are none of its own: a pulse at each of its transfers (a shift register's latch or
load), a level held while it is busy (an RS-485 driver's enable) or while it waits (RTS / CTS). As `crates/wireskein-analysis/src/beside.rs`."""

import numpy as np

TRANSFERS = 4       # transfers at least
CHANGES = 16        # changes of the clock in each (a byte's)
REST = 4            # a rest this many times the clock's middle run ends a transfer
PULSE = 0.5         # the pulse takes this share of the rest at most
HELD = 3            # times it is held at least ...
HELD_NAMED = 8      # ... once is enough of a line named an enable, over so many changes of a data line each time
BUSY = 0.5          # ... the other line busy this share of them (the middle one)
CHAR = 12           # a character is so many of the data's shortest runs
LATE = 3            # so many characters more may come when told to wait, or before it goes on
STOPS = 3           # times it is stopped at least, half of them in the middle of a character


def _within(e, a, b):
    return e[np.searchsorted(e, a):np.searchsorted(e, b)]


def _middle(v) -> float:
    return float(sorted(v)[len(v) // 2])


def _transfers(clock) -> list[tuple[int, int]] | None:
    """A clock's transfers (its first and last change), of as many changes each."""
    e = np.asarray(clock.edges, dtype=np.int64)
    if len(e) < TRANSFERS * CHANGES:
        return None
    runs = np.diff(e)
    parts = np.split(e, np.flatnonzero(runs > REST * int(np.sort(runs)[len(runs) // 2])) + 1)
    n = len(parts[0])
    if len(parts) < TRANSFERS or n < CHANGES or any(len(p) != n for p in parts):
        return None
    return [(int(p[0]), int(p[-1])) for p in parts]


def latched(c, clock) -> list[tuple[int, int, int, int]] | None:
    """The pulses of a line, one between every two of a clock's transfers and none in them: [(the transfer's end, the
    pulse, the next one's start)]."""
    e = np.asarray(c.edges, dtype=np.int64)
    if not 2 * (TRANSFERS - 1) <= len(e) <= len(clock.edges) // 4 or (t := _transfers(clock)) is None:
        return None
    if any(len(_within(e, a, b)) for a, b in t):
        return None
    pulses = []
    for (_, end), (start, _) in zip(t, t[1:]):
        p = _within(e, end, start)
        if len(p) != 2 or p[1] - p[0] > PULSE * (start - end):
            return None
        pulses.append((end, int(p[0]), int(p[1]), start))
    return pulses


def _latch(c, clock, rate: float) -> dict | None:
    """Such pulses: how many, how long, low or high, which transfer they are by."""
    if (pulses := latched(c, clock)) is None:
        return None
    e = np.asarray(c.edges, dtype=np.int64)
    low = (int(c.initial) + int(np.searchsorted(e, pulses[0][1], side="right"))) % 2 == 0
    before = _middle([p[3] - p[2] for p in pulses]) < _middle([p[1] - p[0] for p in pulses])
    return {"line": c.name, "does": "latch", "with": clock.name, "pulses": len(e) // 2, "low": low,
            "width_s": _middle([p[2] - p[1] for p in pulses]) / rate, "when": "before" if before else "after"}


def _shortest(busy) -> int | None:
    """The data's shortest runs (its bit, a twentieth of them left out); None where nearly all of its runs are that
    short: a clock's."""
    runs = np.sort(np.diff(np.asarray(busy.edges, dtype=np.int64)))
    if not len(runs) > len(busy.edges) // 20:
        return None
    short = int(runs[len(busy.edges) // 20])
    return short if 10 * int(np.searchsorted(2 * runs, 3 * short, side="right")) < 9 * len(runs) else None


def _named_an_enable(name: str) -> bool:
    """DE, /RE, DIR, TX_EN, RS485_DE."""
    return "".join(x for x in name.upper() if x.isascii() and x.isalpha()).endswith(("DE", "RE", "DIR", "EN"))


def let_go(c, busy, low: bool) -> list[tuple[int, int]]:
    """Where a line that is to be held while another is busy is let go while it still is: from there to the other's
    last change, no more than a character after. The sender's last character does not go out whole."""
    e, other = np.asarray(c.edges, dtype=np.int64), np.asarray(busy.edges, dtype=np.int64)
    if (short := _shortest(busy)) is None:
        return []
    out = []
    for i in range(int((int(c.initial) == 1) == low), len(e), 2):
        a = int(e[i])
        end = a + CHAR * short
        rest = _within(other, a, min(end, int(e[i + 1])) if i + 1 < len(e) else end)
        if len(rest) and int(rest[-1]) - a > short // 4:
            out.append((a, int(rest[-1])))
    return out


def _enable(c, busy) -> dict | None:
    """A line at one level whenever another is busy, and only then: how many times, which level, and how often it is let
    go before the other is done (`let_go`)."""
    e, other = np.asarray(c.edges, dtype=np.int64), np.asarray(busy.edges, dtype=np.int64)
    if not 2 <= len(e) <= len(other) // 2:
        return None
    short = _shortest(busy)
    few = short is not None and _named_an_enable(c.name)
    for k in (0, 1):
        w = [(int(a), int(b)) for a, b in zip(e[k::2], e[k + 1::2])]
        inside = [_within(other, a, b) for a, b in w]
        if not w or any(len(x) < 2 for x in inside):
            continue
        if len(w) < HELD and not (few and all(len(x) >= HELD_NAMED for x in inside)):
            continue
        start = 0 if k == 0 else min(w[0][0], int(e[0]) + CHAR * (short or 0))
        # (after the last change it is let go, or held on to the capture's end)
        end = w[-1][1] if (len(e) - k) % 2 else int(other[-1]) + 1
        # (what comes within a character after it is let go)
        after, ends = 0, [a for a, _ in w[1:]] + ([None] if (len(e) - k) % 2 == 0 else [])
        for (_, b), nxt in zip(w, ends) if short else ():
            after += len(_within(other, b, b + CHAR * short if nxt is None else min(nxt, b + CHAR * short)))
        shares = [(int(x[-1]) - int(x[0])) / (b - a) for x, (a, b) in zip(inside, w)]
        # (between the times it rests longer than it does while busy: no clock's own beat)
        rests = [int(y[0]) - int(x[-1]) for x, y in zip(inside, inside[1:])]
        if (sum(map(len, inside)) + after == len(_within(other, start, end)) and _middle(shares) >= BUSY
                and (not rests or _middle(rests) > _middle([int(np.diff(x).max()) for x in inside]))):
            low = (int(c.initial) == 1) == (k == 0)
            early = len(let_go(c, busy, low))
            return {"line": c.name, "does": "enable", "with": busy.name, "count": len(w), "low": low,
                    **({"early": early} if early else {})}
    return None


def _waits(c, data) -> dict | None:
    """A line that makes a bus's data wait at one level (RTS / CTS): it stops soon after, and goes on soon after."""
    e, other = np.asarray(c.edges, dtype=np.int64), np.asarray(data.edges, dtype=np.int64)
    if len(e) < 2 * STOPS or len(other) < 2 * STOPS * CHANGES:
        return None
    late = LATE * CHAR * int(np.sort(np.diff(other))[len(other) // 20])
    for k in (0, 1):
        stops = cut = 0
        for a, b in zip(e[k::2].tolist(), e[k + 1::2].tolist()):
            if len(_within(other, a + late, b)):
                break
            busy = len(_within(other, a - late, a)) and len(_within(other, b, b + late))
            if busy and b - a > 2 * late:
                stops, cut = stops + 1, cut + bool(len(_within(other, a, a + late)))
        else:
            # (it goes on for more than a few characters: no line that is let go at each transfer)
            goes = [int(b - a) for a, b in zip(e[k + 1::2], e[k + 2::2])]
            if stops >= STOPS and 2 * cut >= stops and _middle(goes) > 2 * late:
                return {"line": c.name, "does": "flow", "with": data.name, "count": stops,
                        "low": (int(c.initial) == 1) == (k == 0)}
    return None


def find(free, buses, rate: float) -> list[dict]:
    """What the `free` lines do beside those of the buses."""
    out = []
    for c in free:
        d = next((d for b in buses if (d := _latch(c, b, rate))), None)
        if d is None:
            # (of the sender's line and the bus's, the one that tells it is let go too soon)
            held = [x for b in buses if (x := _enable(c, b))]
            d = next((x for x in held if "early" in x), held[0] if held else None)
        # (a line that makes it wait lets a character end as well: what the line is called tells the two apart)
        if d is None or "early" in d and not _named_an_enable(c.name):
            d = next((x for b in buses if (x := _waits(c, b))), None) or d
        if d:
            out.append(d)
    return out
