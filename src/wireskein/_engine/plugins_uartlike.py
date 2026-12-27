"""UART-like protocols as small plugins on top of RateBlocks -> Chars.

Each plugin receives characters (with framing flags and break events) that the
common stages already produced; none of them touches edges or bit times.
"""

from __future__ import annotations

import numpy as np

from .gen import lin_checksum, lin_pid


def _split_on_breaks(ch):
    """Characters between consecutive breaks: [(break_time, values, ok, the last one's start)]."""
    out = []
    b = np.concatenate((ch.breaks, [np.iinfo(np.int64).max]))
    if not len(ch.start) or bool(np.all(ch.start[1:] >= ch.start[:-1])):
        # in time order already (as the characters come): each break's characters are a slice, no sort a break
        # (a clock read as a UART has hundreds of thousands of "breaks": 444 000 sorts of a LinkE read)
        lo = np.searchsorted(ch.start, b[:-1], side="right")
        hi = np.searchsorted(ch.start, b[1:], side="left")
        v8 = ch.values & 0xFF
        return [(int(t), v8[a:z], ch.ok[a:z], int(ch.start[z - 1]) if z > a else int(t))
                for t, a, z in zip(b[:-1].tolist(), lo.tolist(), hi.tolist())]
    order = np.argsort(ch.start, kind="stable")
    start, values, ok = ch.start[order], ch.values[order], ch.ok[order]
    lo = np.searchsorted(start, b[:-1], side="right")
    hi = np.searchsorted(start, b[1:], side="left")
    for i in range(len(b) - 1):
        sel = order[lo[i]:hi[i]]
        sel = np.sort(sel)                                 # in the characters' own order
        out.append((int(b[i]), ch.values[sel] & 0xFF, ch.ok[sel], int(ch.start[sel].max()) if len(sel) else int(b[i])))
    return out


def lin(ch, u: float = 0.0) -> dict:
    """LIN: break, sync 0x55, PID with parity, data, enhanced checksum (`u`: a bit, for the frames' ends)."""
    frames, checks = [], {"sync": 0, "pid_parity": 0, "checksum": 0, "frames": 0, "alternating": 0}
    for t, v, ok, last in _split_on_breaks(ch):
        if len(v) < 3:
            continue
        checks["frames"] += 1
        # every byte 0x55 (a run of alternating bits: a clock's burst between two gaps): the sync and the PID's
        # parity hold on it (0x55 is a valid PID), and the checksum by its length's luck
        checks["alternating"] += bool((v == 0x55).all())
        sync, pid, data, cs = int(v[0]), int(v[1]), bytes(int(x) for x in v[2:-1]), int(v[-1])
        good = (sync == 0x55, lin_pid(pid & 0x3F) == pid, lin_checksum(data, pid) == cs)
        checks["sync"] += good[0]
        checks["pid_parity"] += good[1]
        checks["checksum"] += good[2]
        frames.append({"s": t, "e": last + int(10 * u + 0.5), "id": pid & 0x3F, "data": data.hex(), "ok": all(good)})
    return {"frames": frames, "checks": checks}


def dmx512(ch, u: float = 0.0) -> dict:
    """DMX512: break, start code, up to 512 slots (`u`: a bit, for the packets' ends)."""
    packets, checks = [], {"packets": 0, "start_code_0": 0, "framing_ok": 0, "chars": 0}
    for t, v, ok, last in _split_on_breaks(ch):
        if len(v) < 2:
            continue
        checks["packets"] += 1
        checks["start_code_0"] += int(v[0]) == 0
        checks["framing_ok"] += int(ok.sum())
        checks["chars"] += len(ok)
        packets.append({"s": t, "e": last + int(10 * u + 0.5), "start_code": int(v[0]),
                        "data": bytes(int(x) for x in v[1:]).hex()})
    return {"packets": packets, "checks": checks}
