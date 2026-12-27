"""SWD with nobody on the other side: a debugger's tries to connect (ADIv5 / ADIv6). Each is a line reset (50 ones or
more, then zeros), the first read a target takes after it (DPIDR), and an ACK of three ones, the line's pull-up: no
target drove it. Before the first there may be the switch from JTAG (16 bits, 0xE79E LSB first) between two line
resets. A request alone, with three ones after it, is little; behind a line reset it is a debugger's."""
from __future__ import annotations

import numpy as np

RESET_ONES = 50
DPIDR = [1, 0, 1, 0, 0, 1, 0, 1]                                   # start, DP, R, A 00, parity, stop, park
SWITCH = [0, 1, 1, 1, 1, 0, 0, 1, 1, 1, 1, 0, 0, 1, 1, 1]
TRY_BITS = 11                                                      # the request and the ACK
SWITCH_BITS = 16
EVIDENCE_BITS = 8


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
        if not b[starts[k]] or ends[k] - starts[k] < RESET_ONES:
            continue
        z = ends[k]                                                # the zeros after the line reset
        if b[z:z + 16].tolist() == SWITCH and b[z + 13:z + 13 + RESET_ONES].all() and len(b) >= z + 13 + RESET_ONES:
            switches += 1
            continue
        p = ends[k + 1]                                            # the request's start, the first one after them
        if b[p:p + 8].tolist() == DPIDR and len(b) >= p + 12 and b[p + 9:p + 12].all():
            out.append({"start": int(t[p]), "end": int(t[p + 11]), "apndp": "DP", "rnw": "R", "a": 0, "ack": "NONE",
                        "answered": False, "ok": True})
    return out, switches


def alone(n: int, switches: int, active: int) -> float:
    """The score of tries no target answers, with no packet answered beside them."""
    if n + switches < 2 or n < 1:
        return 0.0
    bits = TRY_BITS * n + SWITCH_BITS * switches
    return (1 - 0.5 ** (bits / EVIDENCE_BITS)) * min(1.0, bits / max(1, active))
