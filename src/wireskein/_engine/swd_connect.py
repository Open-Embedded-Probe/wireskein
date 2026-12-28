"""SWD with nobody on the other side: a debugger's tries to connect (ADIv5 / ADIv6). Each is a line reset (50 ones or
more, then zeros), the first read a target takes after it (DPIDR), and an ACK of three ones, the line's pull-up: no
target drove it. Before the first there may be the switch from JTAG (16 bits, 0xE79E LSB first) between two line
resets. A request alone, with three ones after it, is little; behind a line reset it is a debugger's."""
from __future__ import annotations

import numpy as np

RESET_ONES = 50
DPIDR = [1, 0, 1, 0, 0, 1, 0, 1]                                   # start, DP, R, A 00, parity, stop, park
SWITCH = [0, 1, 1, 1, 1, 0, 0, 1, 1, 1, 1, 0, 0, 1, 1, 1]
SWITCH_ONES = 8                                                    # before the switch: a line reset's, or its last
TRY_BITS = 11                                                      # the request and the ACK
SWITCH_BITS = 16
MET_BITS = 46                                                      # a read answered: the turnarounds, 32 bits, parity
EVIDENCE_BITS = 8
MET_ONCE = 0.8                                                     # the most a connection scores that is one read of
MET_ALL = 0.9                                                      # DPIDR answered, and its share of the bus's bits


def tries(bits, t) -> tuple[list[dict], int]:
    """(the reads of DPIDR no target answers, as packets; the switches from JTAG) of a clock's bits, all its bursts in
    one: a clock may stop between the line reset and the request."""
    b = np.asarray(bits, np.uint8)
    if len(b) < RESET_ONES + len(DPIDR) + 5:
        return [], 0
    cut = np.flatnonzero(np.diff(b)) + 1
    starts = np.concatenate(([0], cut)).tolist()
    ends = np.concatenate((cut, [len(b)])).tolist()
    out, switches = [], 0
    for k in range(len(starts) - 1):
        ones = ends[k] - starts[k]
        if not b[starts[k]] or ones < SWITCH_ONES:
            continue
        z = ends[k]                                                # the zeros after the line reset
        if b[z:z + 16].tolist() == SWITCH and b[z + 13:z + 13 + RESET_ONES].all() and len(b) >= z + 13 + RESET_ONES:
            switches += 1
            continue
        if ones < RESET_ONES:
            continue
        p = ends[k + 1]                                            # the request's start, the first one after them
        if b[p:p + 8].tolist() == DPIDR and len(b) >= p + 12 and b[p + 9:p + 12].all():
            out.append({"start": int(t[p]), "end": int(t[p + 11]), "apndp": "DP", "rnw": "R", "a": 0, "ack": "NONE",
                        "answered": False, "ok": True})
    return out, switches


def met(bits, t) -> list[dict]:
    """The reads of DPIDR a target answered behind a line reset, as packets: of connections so short that each is one,
    the same target's (one value; else none)."""
    out = []
    b = np.asarray(bits, np.uint8)
    head = "".join(map(str, DPIDR))
    text = "".join(map(str, b.tolist()))
    p = text.find("1" * RESET_ONES)
    while p >= 0:
        z = text.find("0", p)
        q = text.find("1", z) if z >= 0 else -1
        data = text[q + 12:q + 45] if q >= 0 else ""
        if q >= 0 and text.startswith(head, q) and text[q + 9:q + 12] == "100" and len(data) == 33 \
                and data.count("1") % 2 == 0:
            end = min(q + MET_BITS, len(b)) - 1
            out.append({"apndp": "DP", "rnw": "R", "a": 0, "ack": "OK", "data": int(data[31::-1], 2), "ok": True,
                        "start": int(t[q]), "end": int(t[end])})
            z = q + 45
        p = text.find("1" * RESET_ONES, z) if z >= 0 else -1
    return out if len({x["data"] for x in out}) == 1 else []


def alone(n: int, switches: int, active: int, reads: list[dict] = ()) -> float:
    """The score of tries no target answers, with no packet answered beside them (or those of DPIDR alone, `reads`)."""
    # (one read alone, no switch before it: only where it is all there is, its value a DPIDR's, whose bit 0 is 1)
    answered = len(reads)
    if answered == 1 and not n and not switches:
        whole = MET_BITS >= MET_ALL * active and reads[0]["data"] & 1
        return MET_ONCE * (1 - 0.5 ** (MET_BITS / EVIDENCE_BITS)) if whole else 0.0
    if n + switches + answered < 2 or n + answered < 1:
        return 0.0
    bits = TRY_BITS * n + SWITCH_BITS * switches + MET_BITS * answered
    return (1 - 0.5 ** (bits / EVIDENCE_BITS)) * min(1.0, bits / max(1, active))


def after_resets(bits, t, packets: list[dict]) -> float:
    """The share of the packets answered right behind a line reset (50 ones or more, then zeros or none) that are no
    read of DPIDR, the only one a target answers there: another bus's bytes, FFs between them (an SD card on SPI)."""
    b, t = np.asarray(bits, np.uint8), np.asarray(t, np.int64)
    if not packets:
        return 0.0
    # (the ones up to each place, and those up to the last one before it)
    n = np.arange(len(b) + 1)
    run = n - np.maximum.accumulate(np.concatenate(([0], np.where(b == 0, n[1:], 0))))
    one = np.maximum.accumulate(np.concatenate(([0], np.where(b == 1, n[1:], 0))))
    lost = 0
    for p in packets:
        k = one[int(np.searchsorted(t, p["start"]))]
        lost += bool(run[k] >= RESET_ONES and not (p["apndp"] == "DP" and p["rnw"] == "R" and p["a"] == 0))
    return lost / len(packets)
