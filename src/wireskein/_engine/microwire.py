"""Microwire EEPROMs (93C46 to 93C86 and those like them; the Rust core's microwire.rs): CS high around each command, DI
taken at CLK's rises, DO set after them. A command: zeros (or none), a start 1, two bits of what to do, the address
(6 to 11 bits), then the data (16 bits or 8): written on DI, or read on DO after a 0 of its own, word after word as
long as the clock goes on. How wide address and data are, the commands' lengths tell. After a write, with CS high
again, DO is low until the chip is done."""
from __future__ import annotations

import numpy as np

from .stack import Node, Stream

WIDTHS = [(6, 16), (8, 16), (10, 16), (7, 8), (9, 8), (11, 8)]     # (address, data) of the 93C46, C56/C66 and C76/C86
OPS = {(1, 0): "READ", (0, 1): "WRITE", (1, 1): "ERASE"}
OPS_ALL = {(1, 1): "EWEN", (0, 0): "EWDS", (1, 0): "ERAL", (0, 1): "WRAL"}     # after 00, by the address's first bits
HEAD = 3                  # the start bit and the two after it
LEAST = 9                 # the clocks of the shortest command
FIT = 0.9                 # the share of the commands that are one, at least
STEADY = 0.9              # the share of DI's changes that come while CLK is low, at least
LOOKED = 200              # the commands the widths are told by
QUIET = 8                 # so many bits of DI all alike after a read's address say something
READ_BITS, SENT_BITS = 2.0, 3.0         # what a read tells, and another command
QUIET_BITS, ANSWER_BITS = 2.0, 1.0      # ... and those bits all alike, and DO's 0
EVIDENCE_BITS = 8.0


def _parsed(b: list[int], a: int, d: int) -> tuple[str, int, int] | None:
    """A command's bits from its start on, of these widths: (what it does, the words with it, the clocks past them)."""
    left = len(b) - HEAD - a
    if left < 0:
        return None
    op = OPS.get((b[1], b[2])) or OPS_ALL[b[3], b[4]]
    if op == "READ":
        # (a clock more: a host that takes DO at the rise after)
        return (op, left // d, left % d) if left >= d and left % d <= 1 else None
    n = 1 if op in ("WRITE", "WRAL") else 0
    return (op, n, 0) if left == n * d else None


def _reading(cap, clk, cs, di, others: list):
    """The commands on these lines: (score, params, evidence, rows, DO's line or None)."""
    ce, se = np.asarray(clk.edges, np.int64), np.asarray(cs.edges, np.int64)
    rise, fall = ce[int(clk.initial)::2], ce[1 - int(clk.initial)::2]
    up, down = se[int(cs.initial)::2], se[1 - int(cs.initial)::2]
    if cs.initial:
        down = down[1:]
    up = up[:len(down)]                                     # (CS's whole pulses)
    first, last = np.searchsorted(rise, up), np.searchsorted(rise, down)
    # (whole bytes alone: an SPI's to read)
    if np.all((last - first) % 8 == 0):
        return None
    level = di.level_at(rise).astype(int)

    def cut(of) -> tuple[list, list]:
        """The windows that have a command, from its start bit on, and those that have none."""
        commands, polls = [], []
        for u, z, i, j in zip(up[of].tolist(), down[of].tolist(), first[of].tolist(), last[of].tolist()):
            b = level[i:j]
            k = int(np.argmax(b)) if b.any() else len(b)
            (commands if len(b) - k >= HEAD else polls).append((u, z, i + k, j))
        return commands, polls
    looked, _ = cut(np.flatnonzero(last - first >= HEAD)[:LOOKED])
    if len(looked) < 2:
        return None

    def after(ch, i, z):
        """The level a line came to after the i-th rise (before the next one, or CS's fall at z)."""
        return int(ch.level_at(min(int(rise[i + 1]) if i + 1 < len(rise) else z, z) - 1))

    def zero(ch, a, of) -> int:
        """How many reads a line answers with a 0 after the address (all but a few, its data not all alike; 0: none)."""
        reads = [(z, i, i + HEAD + a, i + HEAD + a + n * d) for (_, z, i, _), (op, n, _), d in of if op == "READ"]
        good = sum(after(ch, s - 1, z) == 0 for z, _, s, _ in reads)
        told = {after(ch, k, z) for z, _, s, e in reads for k in range(s, e)}
        return good if len(told) == 2 and good >= FIT * len(reads) else 0
    best = None
    for a, d in WIDTHS:
        of = [(c, p, d) for c in looked if (p := _parsed(level[c[2]:c[3]].tolist(), a, d))]
        if len(of) < FIT * len(looked):
            continue
        answers = [(zero(ch, a, of), -n) for n, ch in enumerate([*others, di])]
        n, who = max(answers)
        key = (len(of), n, -sum(p[1] > 1 for _, p, _ in of), -sum(p[2] for _, p, _ in of))
        if best is None or key > best[0]:
            best = key, a, d, [*others, di][-who] if n else None
    if best is None:
        return None
    _, a, d, do = best
    commands, polls = cut(slice(None))
    rows, seen, heads, info, wrong = [], set(), set(), 0.0, 0
    x, low, changes = np.asarray(di.edges, np.int64), 0, 0
    for u, z, i, j in commands:
        b = level[i:j].tolist()
        p = _parsed(b, a, d)
        said = b[HEAD + a:]
        bits = said
        if p is not None and p[0] == "READ" and do is not None:
            bits = [after(do, i + HEAD + a + k, z) for k in range(p[1] * d)]
        # (a host says nothing while it reads; where one line is both, or a resistor joins them, the chip does)
        quiet = len(set(said)) < 2
        if p is None or p[0] == "READ" and not quiet \
                and bits != [after(di, i + HEAD + a + k, z) for k in range(p[1] * d)]:
            wrong += 1
            rows.append({"s": int(rise[i]), "e": int(rise[j - 1]), "ok": False})
            continue
        op, n, _ = p
        c = x[np.searchsorted(x, u, "right"):np.searchsorted(x, rise[i + HEAD + a - 1 if op == "READ" else j - 1])]
        changes += len(c)
        low += int(np.count_nonzero((np.searchsorted(ce, c, side="right") + int(clk.initial)) % 2 == 0))
        r = {"s": int(rise[i]), "e": z, "op": op}
        if op in ("READ", "WRITE", "ERASE"):
            r["addr"] = int("".join(map(str, b[HEAD:HEAD + a])), 2)
        if n and (op != "READ" or do is not None):
            r["data"] = "".join(f"{int(''.join(map(str, bits[k:k + d])), 2):0{d // 4}x}" for k in range(0, n * d, d))
        if n:
            r["words"] = n
        r["ok"] = True
        rows.append(r)
        heads.add(tuple(b[:HEAD + a]))
        if (tuple(b[:HEAD + a]), r.get("data")) in seen:
            continue
        seen.add((tuple(b[:HEAD + a]), r.get("data")))
        info += SENT_BITS if op != "READ" else READ_BITS + QUIET_BITS * (quiet and len(said) >= QUIET) \
            + ANSWER_BITS * (do is not None and after(do, i + HEAD + a - 1, z) == 0)
    fit = 1 - wrong / len(commands)
    if len(seen) < 2 or fit < FIT or low < STEADY * changes:
        return None
    if do is not None:
        rows += _waits(rows, up, down, polls, do)
        rows.sort(key=lambda r: r["s"])
    score = fit * (1 - 0.5 ** (info / EVIDENCE_BITS))
    ev = {"commands": len(commands), "odd": wrong, "heads": len(heads)}
    return score, {"address_bits": a, "data_bits": d}, ev, rows, None if do is di else do


def _waits(rows: list, up, down, polls: list, do) -> list:
    """The chip busy after a write: CS high again, DO low until it is done."""
    out = []
    ends = [r["e"] for r in rows if r.get("op") in ("WRITE", "ERASE", "ERAL", "WRAL")]
    starts = [r["s"] for r in rows]
    at = np.array([p[0] for p in polls], np.int64)
    e = np.asarray(do.edges, np.int64)
    for end in ends:
        nxt = next((s for s in starts[np.searchsorted(starts, end):]), None)
        for i in range(int(np.searchsorted(at, end)), len(polls)):
            u, z = polls[i][:2]
            if nxt is not None and u > nxt:
                break
            # (DO is put low a moment after CS rises)
            k = int(np.searchsorted(e, u, side="right"))
            lows = [int(x) for x in e[k:np.searchsorted(e, z)]]
            level = int(do.level_at(u))
            busy = u if level == 0 else next((x for x in lows), None)
            if busy is None:
                break
            if not out or out[-1]["s"] < end:
                out.append({"s": busy, "e": z, "op": "BUSY", "ok": True})
            rises = [x for n, x in enumerate(lows) if level ^ (n + 1) & 1 and x > busy]
            out[-1]["e"] = rises[0] if rises else z
            if rises:
                break
    return out


def nodes(cap) -> list[Node]:
    """The EEPROMs of a part: a clock with its select, high around it, and the line that says the commands."""
    chs = [c for c in cap.channels if len(c.edges) >= 2]
    out = []
    for clk in chs:
        if len(clk.edges) < 4 * 9:
            continue
        rise = np.asarray(clk.edges, np.int64)[int(clk.initial)::2]
        for cs in chs:
            if cs is clk or len(cs.edges) < 4:
                continue
            n = np.searchsorted(rise, np.asarray(cs.edges, np.int64))
            n = np.concatenate(([0], n, [len(rise)]))
            high = np.diff(n)[1 - int(cs.initial)::2]
            if np.count_nonzero(high >= LEAST) < 2:
                continue
            got = []
            for di in chs:
                if di is clk or di is cs:
                    continue
                r = _reading(cap, clk, cs, di, [c for c in chs if c not in (clk, cs, di)])
                if r is not None:
                    got.append((r, di))
            if got:
                # (of two lines a resistor joins, the host's: the chip's 0 hides an address bit on its own)
                (score, params, ev, rows, do), di = max(got, key=lambda g: (round(g[0][0], 2), g[0][2]["heads"], g[0][0]))
                out.append(Node("microwire", params, {"clk": clk.name, "cs": cs.name, "di": di.name,
                                                      **({"do": do.name} if do is not None else {})},
                                Stream("microwire.transactions", rows), ev, layer_score=score, total=score))
    return out
