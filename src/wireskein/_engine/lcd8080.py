"""A display wired on eight data lines (the 8080's bus: WR, D/C, D0 to D7, often CS), as the Rust core's lcd8080.rs.
Each rise of WR takes a byte, D/C telling a command from what goes with it. Which line is D/C, and whether D0 is the
first of the eight in the recording or the last, no line tells: each is tried, and the one whose bytes are what a
display is sent (display.py) is taken."""
from __future__ import annotations

from itertools import combinations

import numpy as np

from . import display
from .oled import Run
from .stack import Node, Stream

PULSES = 16               # of WR, at least
STEPS = 2                 # a line is put to its next level once from one rise of WR to the next, twice at most
HELD = 0.98               # the share of them that is so of
FEW = 1.25                # a line changes this many times for each rise of WR, at most
LINES = (9, 10)           # so many lines beside WR, at most (more: no telling which are the display's)
LOOKED = 4000             # the bytes the orders are compared on, where commands enough are among them
ENOUGH = 16               # (else all: a screen filled is three commands and its pixels, which are to be counted)
COMMAND_BITS = 2.5        # what a known command tells
DISPLAY_BITS = 12.0       # and what the settings (display.SURE of them) given as many bytes as they take do
EVIDENCE_BITS = 8.0
COMMANDS = 64             # more commands than data are a display's settings, so many at most
AGAIN = 16                # one command over and over with nothing between: so many times at most
SERIAL = ("PCD8544",)     # what has no such bus
UNSURE = 0.8              # the score's part left where another order says as much
DATA = tuple(f"d{k}" for k in range(8))


def _cut(command: np.ndarray, value: np.ndarray) -> list[tuple[bool, int, int]]:
    """The bytes in rows (data, the first, past the last): each command by itself, what follows it together."""
    k = np.flatnonzero(np.r_[True, command[1:] | command[:-1]])
    return [(not c, a, z) for c, a, z in zip(command[k].tolist(), k.tolist(), [*k[1:].tolist(), len(value)])]


def rows(fall, rise, command, value) -> list[dict]:
    """What is written: a command, or the bytes that go with it."""
    out = []
    for data, a, z in _cut(command, value):
        out.append({"s": int(fall[a]), "e": int(rise[z - 1]),
                    "data" if data else "command": value[a:z].astype(np.uint8).tobytes().hex()})
    return out


def words(fall, rise, command, value) -> list[dict]:
    """Each byte by itself: from WR's fall to the next one, in its row."""
    end = np.r_[np.where(command[1:] | command[:-1], rise[:-1], fall[1:] - 1), rise[-1]]
    return [{"s": a, "e": z, "value": f"{v:02x}", **({"command": True} if c else {})}
            for a, z, v, c in zip(fall.tolist(), end.tolist(), value.tolist(), command.tolist())]


def read(writes: list[dict]) -> tuple[str, str, dict, list[dict]] | None:
    """(name, level, evidence, messages) of what is written, where it works a display."""
    got = display.said([Run("data" in w, list(bytes.fromhex(w.get("data") or w.get("command") or "")),
                             lambda i, w=w: w["s"], lambda i, w=w: w["e"]) for w in writes])
    return None if got and got[0] in SERIAL else got


def _orders(n: int) -> list[tuple[int, ...]]:
    """D/C and the eight data lines among `n`: the eight as they come in the recording, or the other way round."""
    out = []
    for dc in range(n):
        for of in combinations([i for i in range(n) if i != dc], 8):
            out += [(dc, *of), (dc, *of[::-1])]
    return out


def _again(o: tuple[int, ...], level: list) -> int:
    """How many times over the same command is written, at most, with nothing between."""
    v = np.where(level[o[0]] == 0, sum(level[i].astype(np.int64) << k for k, i in enumerate(o[1:])), -1)
    k = np.flatnonzero(np.r_[True, np.diff(v) != 0, True])
    return int(np.max(np.diff(k)[v[k[:-1]] >= 0], initial=0))


def _reading(wr, others: list, given: list[list[str]]):
    """(score, evidence, rows, roles) of the lines beside WR, where they are a display's; `given`: orders the hints
    name."""
    x = np.asarray(wr.edges, np.int64)[1 - int(wr.initial):]          # (from its first fall on)
    m = len(x) // 2
    if m < PULSES:
        return None
    fall, rise = x[0:2 * m:2], x[1:2 * m:2]
    lines, level, select = [], [], None
    for ch in others:
        e = np.asarray(ch.edges, np.int64)
        if len(e) > FEW * m + STEPS:
            continue
        at = np.searchsorted(e, rise, "left")                         # (a line that changes with WR's rise: after it)
        if np.count_nonzero(np.diff(at) <= STEPS) < HELD * (m - 1):
            continue
        v = (at + int(ch.initial)) & 1
        if v.any() and not v.all():
            lines.append(ch.name)
            level.append(v)
        elif not v.any() and select is None:
            select = ch.name                                          # (low through every byte, and not always)
    if not LINES[0] <= len(lines) <= LINES[1]:
        return None
    orders = [tuple(lines.index(n) for n in g) for g in given if all(n in lines for n in g)] or _orders(len(lines))

    def writes(o, n=None, of=rows):
        value = sum(level[i][:n].astype(np.int64) << k for k, i in enumerate(o[1:]))
        return of(fall, rise, level[o[0]][:n] == 0, value)
    best, alike = None, 0
    for o in orders:
        some = np.count_nonzero(level[o[0]][:LOOKED] == 0) >= ENOUGH
        got = read(writes(o, LOOKED if some else None))
        if got is None or got[1] != "identified":
            continue                                # (a few words again and again are some commands in some order)
        ev = got[2]
        key = (ev["known_commands"], -ev["unknown_commands"])
        alike = alike + 1 if best and key == best[0] else 1 if best is None or key > best[0] else alike
        if best is None or key > best[0]:
            best = key, o
    if best is None:
        return None
    o = best[1]
    w = writes(o)
    got = read(w)
    if got is None or got[1] != "identified":
        return None
    n = int(np.count_nonzero(level[o[0]] == 0))
    # (words with a bit taken for D/C, a camera's)
    if not given and (n > max(COMMANDS, m - n) or _again(o, level) > AGAIN):
        return None
    known, unknown = got[2]["known_commands"], got[2]["unknown_commands"]
    score = known / (known + unknown) * (1 - 0.5 ** ((known * COMMAND_BITS + DISPLAY_BITS) / EVIDENCE_BITS))
    score *= UNSURE if alike > 1 else 1.0
    roles = {"wr": wr.name, **dict(zip(("dc", *DATA), (lines[i] for i in o)))}
    if select:
        roles["cs"] = select
    ev = {"bytes": m, "known_commands": known, "unknown_commands": unknown, "orders": alike}
    return score, ev, w, roles, writes(o, of=words)


def nodes(cap, hints: dict | None = None) -> list[Node]:
    """The displays of a part: each line with pulses enough as WR."""
    chs = [c for c in cap.channels if len(c.edges)]
    named = [b["pins"] for b in (hints or {}).get("buses") or [] if b.get("protocol") == "lcd8080" and b.get("pins")]
    out = []
    for wr in chs if len(chs) > LINES[0] else ():
        if len(wr.edges) < 2 * PULSES:
            continue
        need = ("dc", *DATA)
        given = [[p[r] for r in need] for p in named if p.get("wr") == wr.name and all(r in p for r in need)]
        got = _reading(wr, [c for c in chs if c is not wr], given)
        if got is not None:
            score, ev, w, roles, each = got
            out.append(Node("lcd8080", {"data_bits": 8}, dict(sorted(roles.items())), 
                            Stream("lcd8080.writes", w, meta={"words": each}), ev, layer_score=score, total=score))
    return out
