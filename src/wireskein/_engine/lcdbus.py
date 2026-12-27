"""A character display (an HD44780: 16 x 2, 20 x 4) wired by itself, on four data lines: RS, E and D4 to D7 (as the Rust
core's lcdbus.rs). Each fall of E latches what the five others are, and they hold while it is high. Which of them is
which no line tells: every order is tried, and the one whose bytes are a display's commands and text is taken."""
from __future__ import annotations

from itertools import combinations, permutations

import numpy as np

from . import lcd
from .stack import Node, Stream

PULSES = 16               # of E, at least
HELD = 0.98               # the share of them the other lines hold through
LINES = (5, 7)            # so many lines that hold, at most (more: no telling which are the display's)
LOOKED = 200              # the latches the orders are compared on
MAKES_SENSE = 0.85        # the bytes' marks (`_mark`), at least
CLOSE = 0.03              # another order's marks this near: which it is, is not sure
UNSURE = 0.8              # the score's part left then
MANY = 24                 # so many orders as near: the lines say too little to be a display's
BOTH = 0.04               # the share of the falls each data line is high at, and low at, at least
SOON = 4.0                # a line is put to its level just before E rises, by about as long each time: so many times it
STEPS = 2                 # a line is put to its next level once from one fall of E to the next, twice at most
NEW = 0.25                # the share of the bytes that are not the one before again, and that are characters, at least
SETTING_UP = 16           # (so many bytes may be commands alone)
COMMANDS = 8              # ... or, of a setting up seen from its start, so many commands say enough
BYTE_BITS = 3.0           # what a byte tells
EVIDENCE_BITS = 8.0
# the commands a display is usually sent (the cursor's and the drawing's apart)
USUAL = {1, 2, 4, 5, 6, 7, 8, 10, 12, 13, 14, 15, 0x10, 0x14, 0x18, 0x1C, 0x20, 0x24, 0x28, 0x2C, 0x30}


def _mark(said: list[tuple]) -> float:
    """How much the bytes are what a display is sent, each 0 to 1, together."""
    got, drawing = 0.0, False
    for _, _, char, v in said:
        if char:
            if drawing:
                got += v < 0x20
            elif v == 0x20 or v < 0x80 and chr(v).isalnum():
                got += 1
            elif 0x20 < v < 0x7E or v == 0xDF or v < 8:
                got += 0.8
            else:
                got -= 0.5                    # (no letter of most displays)
            continue
        drawing = 0x40 <= v < 0x80
        at = v & 0x7F
        got += (at < 0x28 or 0x40 <= at < 0x68) if v >= 0x80 else 0.5 if drawing else v in USUAL
    return got


def _marks(got: list[tuple]) -> float:
    best = 0.0
    for way in (got, got[1:]):
        said, odd = lcd._bytes(way)
        # (a command given again says nothing more)
        said = [x for k, x in enumerate(said) if k == 0 or x[2] or x[2:] != said[k - 1][2:]]
        if said:
            best = max(best, _mark(said) / (len(said) + odd))
    return best


def _set_up(got: list[tuple]) -> float | None:
    """What is latched, where it begins with a display's setting up onto four lines, all its commands usual ones: what
    it is then shown may be any characters (a font's whole table). The share of them one more than the one before, the
    order the likelier for it."""
    said, _ = lcd._bytes(got)
    commands = [x for x in said if not x[2]]
    if (len(commands) < COMMANDS or [v for _, _, _, v in said[:4]] != [0x30, 0x30, 0x30, 0x20]
            or not all(v in USUAL or 0x40 <= v < 0xA8 or 0xC0 <= v < 0xE8 for _, _, _, v in commands)):
        return None
    shown = [v for _, _, char, v in said if char]
    return sum(b == a + 1 for a, b in zip(shown, shown[1:])) / max(len(shown), 1)


def _latches(rise, fall, level) -> list[tuple]:
    """What E latches, as an expander's port has it (lcd.py): `level` of RS, D4 to D7 at each of its falls."""
    port = level[0] * lcd.RS
    for k in range(4):
        port = port | level[1 + k] << 4 + k
    return list(zip(rise.tolist(), fall.tolist(), port.tolist()))


def _just_before(lines: list, rise, fall, begun: bool) -> bool:
    """Whether the lines change shortly before E rises, alike each time, however long E rests in between. Seen set up
    from its start (`begun`), shortly after E falls as well: put back to rest there (an SPI's data changes there too)."""
    ahead, after = [], []
    for x in lines:
        k = np.searchsorted(rise, x)                    # (the rise after each change)
        x, k = x[(k > 0) & (k < len(rise))], k[(k > 0) & (k < len(rise))]
        ahead.append(rise[k] - x)
        after.append(np.abs(x - fall[k - 1]))
    ahead, after = np.concatenate(ahead), np.concatenate(after)
    if not len(ahead):
        return False
    usual = np.median(ahead) + np.median(fall - rise)
    near = np.minimum(ahead, after) if begun else ahead
    return np.count_nonzero(near <= SOON * usual) >= HELD * len(ahead)


def _reading(e, others: list, given: list[list[str]]):
    """The best order of `others` for E, as (score, evidence, messages, the order); `given`: orders the hints name."""
    edges = np.asarray(e.edges, np.int64)[int(e.initial):]
    m = len(edges) // 2
    if m < PULSES:
        return None
    rise, fall = edges[0:2 * m:2], edges[1:2 * m:2]
    lines, level, changes = [], [], []
    for ch in others:
        x = np.asarray(ch.edges, np.int64)
        before, at = np.searchsorted(x, rise, "right"), np.searchsorted(x, fall, "right")
        # (another bus's line moves many times between two falls, or as E is high)
        if np.count_nonzero(before == at) >= HELD * m and np.count_nonzero(np.diff(at) <= STEPS) >= HELD * (m - 1):
            lines.append(ch.name)
            changes.append(x)
            level.append((at + int(ch.initial)) & 1)
            if len(lines) > LINES[1]:
                return None
    if len(lines) < LINES[0]:
        return None
    index = range(len(lines))
    orders = [tuple(lines.index(n) for n in g) for g in given if all(n in lines for n in g)]
    if not orders:
        both = [BOTH * m <= np.count_nonzero(x) <= (1 - BOTH) * m for x in level]
        orders = [p for of in combinations(index, 5) for p in permutations(of) if all(both[i] for i in p[1:])]
        if not orders:
            return None
    r, f = rise[:LOOKED], fall[:LOOKED]
    marks = [(_marks(_latches(r, f, [level[i][:LOOKED] for i in o])), o) for o in orders]
    best = max(x for x, _ in marks)
    if best < MAKES_SENSE:
        marks = [(x, o) for _, o in marks
                 if (x := _set_up(_latches(rise, fall, [level[i] for i in o]))) is not None]
        if not marks:
            return None
        best = max(x for x, _ in marks)
    near = [o for x, o in marks if x > best - CLOSE]
    if len(near) > MANY:
        return None
    # (as sure as each other: the data lines in the recording's order, as they are usually wired)
    order = min((o for x, o in marks if x == best), key=lambda o: (o[1:] != tuple(sorted(o[1:])), o))
    latched = _latches(rise, fall, [level[i] for i in order])
    begun = _set_up(latched) is not None
    if not _just_before([changes[i] for i in order], rise, fall, begun):
        return None
    said = lcd.told(latched)
    if said is None:
        return None
    n, new, odd, messages = said
    shown = sum(len(m.get("bytes", "")) // 2 for m in messages)
    # (seen set up from its start, a display may be sent the same again and again: a text that moves)
    if not begun and (new < NEW * n or n > SETTING_UP and shown < NEW * n):
        return None
    score = max(best, MAKES_SENSE) * (1 - 0.5 ** (new * BYTE_BITS / EVIDENCE_BITS)) * (UNSURE if len(near) > 1 else 1.0)
    return score, {"bytes": n, "odd": odd, "orders": len(near)}, messages, [lines[i] for i in order]


ROLES = ("rs", "d4", "d5", "d6", "d7")


def nodes(cap, hints: dict | None = None) -> list[Node]:
    """The displays of a part: each line with pulses enough as E, with the lines that hold while it is high."""
    chs = [c for c in cap.channels if len(c.edges)]
    named = [b["pins"] for b in (hints or {}).get("buses") or [] if b.get("protocol") == "hd44780" and b.get("pins")]
    out = []
    for e in chs:
        if len(e.edges) < 2 * PULSES:
            continue
        given = [[p[r] for r in ROLES] for p in named if p.get("e") == e.name and all(r in p for r in ROLES)]
        got = _reading(e, [c for c in chs if c is not e], given)
        if got is not None:
            score, ev, messages, order = got
            out.append(Node("hd44780", {"data_bits": 4}, {"e": e.name, **dict(zip(ROLES, order))},
                            Stream("hd44780.messages", messages), ev, layer_score=score, total=score))
    return out
