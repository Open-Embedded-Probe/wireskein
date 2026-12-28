"""The HX711's two lines (a load cell's converter; the HX710, the ADS1232 and others are read alike): the clock rests
low, the data line falls when a reading is ready, 24 clocks bring it, its highest bit first, each bit set after a
clock's rise; one to three clocks more ask for the next reading's input and gain, and put the data line high until that
one is ready. A clock high for 60 us and more turns the chip off: what follows of that reading is not one."""
from __future__ import annotations

import numpy as np

from .stack import Node, Stream

CLOCKS = {25: "A128", 26: "B32", 27: "A64"}     # a reading's clocks: the input and the gain of the one after it
OFF_S = 60e-6             # a clock high this long turns the chip off
GAP_S = 200e-6            # a clock low this long, and GAP_PERIODS of its periods, ends a reading
GAP_PERIODS = 10
BYTE_PERIODS = 3          # a clock this many periods after the one before it comes late
PERIOD_S = 1e-3           # a clock's usual period at most
KEEPS = 0.9               # the data's changes that come while the clock is high, at least
READING_BITS = 11.0       # what a reading tells: its clocks' number, the data low before it, high after it
BROKEN_BITS = 4.0         # one the chip was turned off within: as many clocks as a reading takes, and no more
EVIDENCE_BITS = 8.0
SURE = 0.6                # (as staged.OWN_TIMING_SURE)


def _bytes(rise) -> bool:
    """Whether a group's clocks come in eights, a pause after each eight and nowhere else: bytes of an SPI, three and
    a bit of them."""
    d = np.diff(rise)
    late = set(np.flatnonzero(d > BYTE_PERIODS * np.median(d)).tolist())
    return {7, 15} <= late <= {7, 15, 23}


def _groups(clk, rate: float):
    """The clock's whole pulses (rise, fall) in groups, a pause between, and the pause; None: it is no such clock."""
    e = np.asarray(clk.edges, np.int64)
    if clk.initial:
        e = e[1:]
    m = len(e) // 2
    if m < 25:
        return None
    rise, fall = e[0:2 * m:2], e[1:2 * m:2]
    period = float(np.median(np.diff(rise)))
    # (a clock usually high for so long would keep the chip off)
    if period > PERIOD_S * rate or float(np.median(fall - rise)) >= OFF_S * rate:
        return None
    gap = max(GAP_PERIODS * period, GAP_S * rate)
    cut = np.flatnonzero(rise[1:] - fall[:-1] > gap) + 1
    return [(rise[a:z], fall[a:z]) for a, z in zip([0, *cut], [*cut, m])], gap


def clocks_so(clk, rate: float) -> bool:
    """Whether a line has a group of as many clocks as a reading takes."""
    got = _groups(clk, rate)
    return got is not None and any(len(r) in CLOCKS or len(r) - 1 in CLOCKS for r, _ in got[0])


def readings(clk, dat, n: int, rate: float) -> tuple[list[dict], int, float] | None:
    """(the readings, how many groups of clocks there were, the share of the data's changes that keep to the clock)."""
    got = _groups(clk, rate)
    if got is None:
        return None
    groups, gap = got
    out, seen, kept, changes, before = [], 0, 0, 0, None
    d = np.asarray(dat.edges, np.int64)
    for rise, fall in groups:
        off = fall - rise >= OFF_S * rate
        # (the chip turned off on purpose, after a reading or by itself)
        if len(rise) > 25 and off[-1]:
            rise, fall, off = rise[:-1], fall[:-1], off[:-1]
            turned_off = True
        else:
            turned_off = False
        if len(rise) == 1 and off[0]:
            before = "A128"
            continue
        whole = rise[0] > gap and n - fall[-1] > gap
        level = [int(dat.level_at(int(x))) for x in fall]
        if len(rise) not in CLOCKS or dat.level_at(int(rise[0]) - 1) != 0 or not all(level[24:]) \
                or _bytes(rise):
            seen += whole
            before = None
            continue
        seen += 1
        x = d[np.searchsorted(d, rise[0]):np.searchsorted(d, fall[-1], side="right")]
        changes += len(x)
        kept += int(np.sum(x < fall[np.searchsorted(rise, x, side="right") - 1]))
        raw = int("".join(map(str, level[:24])), 2)
        cut = np.flatnonzero(off[:24])
        r = {"s": int(rise[0]), "e": int(fall[-1]), "value": raw - (raw >> 23 << 24), "raw": f"{raw:06x}",
             "clocks": len(rise)}
        if before:
            r["input"] = before
        r["next"] = CLOCKS[len(rise)]
        r["ok"] = not len(cut)
        if len(cut):
            r["off_at"] = int(cut[0])
        before = "A128" if len(cut) or turned_off else r["next"]
        out.append(r)
    return (out, seen, kept / changes if changes else 1.0) if out else None


def together(nodes: list) -> list:
    """Several chips on one clock (a scale of four corners): the readings of each data line surely read, in one, each
    with the line it is of (`pin`). One line: its own reading."""
    sure = [n for n in nodes if n.total >= SURE]
    if len(sure) < 2:
        return nodes
    rows = [{**r, "pin": n.roles["data"]} for n in sure for r in n.output.items]
    rows.sort(key=lambda r: r["s"])                 # (stable: a reading's lines in the recording's order)
    best = max(sure, key=lambda n: n.total)
    roles = {"clk": best.roles["clk"], **{f"data{i}": n.roles["data"] for i, n in enumerate(sure)}}
    return [Node("hx711", best.params, roles, Stream("hx711.readings", rows), best.metrics,
                 layer_score=best.layer_score, total=best.total)]


class Hx711Plugin:
    """The HX711 on a clock resting low and its data line."""
    name = "hx711"

    def run(self, c, clk: str, dat: str):
        cap = c.cap
        got = readings(cap.channel(clk), cap.channel(dat), cap.n_samples, float(cap.rate))
        if got is None or got[2] < KEEPS:
            return []
        rows, seen, keeps = got
        told = sum(READING_BITS if r["ok"] else BROKEN_BITS for r in rows)
        score = len(rows) / seen * keeps * (1 - 0.5 ** (told / EVIDENCE_BITS))
        return [Node("hx711", {"clocks": max(r["clocks"] for r in rows)}, {"clk": clk, "data": dat},
                     Stream("hx711.readings", rows), {"readings": len(rows), "bursts": seen, "keeps": keeps},
                     layer_score=score, total=score)]
