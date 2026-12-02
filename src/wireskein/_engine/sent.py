"""SENT (SAE J2716, a sensor's single edge nibble transmission): the time between falling edges carries the values. A
message: a sync pulse of 56 clock ticks (the tick, 3 to 90 us, from it), a status nibble, 1 to 6 data nibbles and a
CRC nibble, each 12 + its value ticks, then maybe a pause pulse. CRC4: x^4 + x^3 + x^2 + 1, seed 5, over the data
nibbles; the 2010 recommendation runs a zero nibble in after them (both accepted, the kind kept)."""
from __future__ import annotations

import numpy as np

from .stack import Node, Stream

SYNC_TICKS = 56
TICK_S = (2.5e-6, 100e-6)
NIBBLE = (11.5, 27.5)          # a nibble's ticks (12 to 27)
EVIDENCE_BITS = 8
SENT_TICK_TOL = 0.05       # a message's tick within this share of the median: the same sensor's
SENT_MIN = 6               # messages checking, at least (a sensor sends on and on)
SENT_GOOD = 0.8            # messages of one tick and length whose CRC holds, this share of all at least
PAUSE = (11.5, 768.5)      # a pause pulse's ticks (12 to 768) between a message and the next one's sync


def _table():
    t = []
    for i in range(16):
        v = i << 4
        for b in (7, 6, 5, 4):
            if v & (1 << b):
                v ^= 0x1D << (b - 4)
        t.append(v & 0xF)
    return t


TABLE = _table()


def crc4(data: list[int], recommended: bool) -> int:
    c = 5
    for x in data:
        c = TABLE[c] ^ x
    return TABLE[c] if recommended else c


def messages(ch, n: int, rate: float) -> list[dict]:
    e = np.asarray(ch.edges, np.int64)
    if len(e) < 20:
        return []
    lv = ch.level_at(e)
    f = e[lv == 0]
    d = np.diff(f).astype(float)
    # where a sync may be: 56 ticks of SENT's range followed by three nibbles (found at once; the loop below walks
    # from them only)
    if len(d) < 4:
        return []
    tick_all = d / SYNC_TICKS
    ok_tick = (tick_all >= TICK_S[0] * rate) & (tick_all <= TICK_S[1] * rate)
    nib_ok = np.ones(len(d) - 3, bool)
    for k in (1, 2, 3):
        r = d[k:len(d) - 3 + k] / tick_all[:len(d) - 3]
        nib_ok &= (r >= NIBBLE[0]) & (r <= NIBBLE[1])
    syncs = np.flatnonzero(ok_tick[:len(d) - 3] & nib_ok)
    if not len(syncs):
        return []
    out, i = [], int(syncs[0])
    while i + 3 < len(d):
        tick = d[i] / SYNC_TICKS
        nxt = d[i + 1:i + 4] / tick
        if not (TICK_S[0] * rate <= tick <= TICK_S[1] * rate) or not np.all((nxt >= NIBBLE[0]) & (nxt <= NIBBLE[1])):
            k = int(np.searchsorted(syncs, i + 1))
            if k >= len(syncs):
                break
            i = int(syncs[k])
            continue
        j, nib = i + 1, []
        while j < len(d) and NIBBLE[0] <= d[j] / tick <= NIBBLE[1] and len(nib) < 9:
            nib.append(int(round(d[j] / tick)) - 12)
            j += 1
        # the next sync (or a pause before it) ends the message
        if len(nib) < 3:
            i = j
            continue
        status, data, crc = nib[0], nib[1:-1], nib[-1]
        kind = "2010" if crc4(data, True) == crc else ("legacy" if crc4(data, False) == crc else None)
        out.append({"s": int(f[i]), "e": int(f[j]), "tick_s": tick / rate, "status": status, "data": data,
                    "crc": crc, "ok": kind is not None, **({"crc_kind": kind} if kind else {}),
                    "_i": i, "_j": j, "_pause": j < len(d) and PAUSE[0] <= d[j] / tick <= PAUSE[1]})
        i = j
    return out


def explained(msgs: list[dict], n_falls: int) -> float:
    """The share of the line's falling edges the messages `msgs` explain: each message's (its sync's start to its CRC's
    end) and the end of the pause pulse after it (12 to 768 ticks, or the next message's sync). A sensor sends on and
    on, every falling edge a message's; a line of other pulses (a UART's characters) holds a message here and there,
    where some 56 ticks happen, its other edges none."""
    if n_falls < 1:
        return 0.0
    covered, last = 0, -1
    for m in msgs:
        i, j = m["_i"], m["_j"]
        covered += j - max(i, last + 1) + 1
        last = j
        if m["_pause"]:
            covered += 1
            last = j + 1
    return min(1.0, covered / n_falls)


class SentPlugin:
    """SENT on one line."""
    name = "sent"
    consumes = ("line",)

    def run(self, c, ch, g):
        rate = float(c.cap.rate)
        if rate < 1e6:
            return []
        msgs = messages(ch, c.cap.n_samples, rate)
        if len(msgs) < 3:
            return []
        # a sensor's messages share its tick and its count of data nibbles: those that do are its, the rest (a line
        # of other pulses read where some 56 ticks happen) are not; a CRC4 holds by chance one time in 16
        tick = float(np.median([m["tick_s"] for m in msgs]))
        lens = [len(m["data"]) for m in msgs]
        mode = max(set(lens), key=lens.count)
        same = [m for m in msgs if abs(m["tick_s"] / tick - 1) < SENT_TICK_TOL and len(m["data"]) == mode]
        good = [m for m in same if m["ok"]]
        if len(good) < SENT_MIN or len(good) < SENT_GOOD * len(msgs):
            return []
        # evidence in bits: each message's CRC (4) and its sync of 56 ticks with nibbles in range (2); times the share
        # of the line's falling edges its good messages explain, as a UART's characters the line's changes (a UART of
        # short numeric answers held 6 messages whose CRC held by chance, the same answers sent again and again, 0.07
        # of its falling edges: 2026-12-02, the GUI's terminal test, rust plan notes §66). A message noise cuts counts
        # once, there: its edges and the noise's explained by no good message (times the share of good messages too,
        # it counted twice: a sensor's line with a bounce now and then fell from confirmed to likely, §67)
        cover = explained(good, int(np.sum(ch.level_at(np.asarray(ch.edges, np.int64)) == 0)))
        msgs = [{k: v for k, v in m.items() if k[0] != "_"} for m in msgs]
        info = 6 * len(good)
        lens = [len(m["data"]) for m in good]
        score = (1 - 0.5 ** (info / EVIDENCE_BITS)) * cover
        return [Node("sent", {"tick_s": float(np.median([m["tick_s"] for m in good])),
                              "data_nibbles": max(set(lens), key=lens.count)}, {"data": ch.name},
                     Stream("sent.messages", msgs), {"messages": len(msgs), "ok": len(good), "explained": cover},
                     layer_score=score, total=score)]
