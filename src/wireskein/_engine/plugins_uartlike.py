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


NEXT_CHAR_BITS = 20        # a frame's next byte begins within so many bits of the one before: its own ten, the space


def lin(ch, u: float = 0.0, n: int | None = None) -> dict:
    """LIN: break, sync 0x55, PID with parity, data, a checksum of the identifier and the data (enhanced) or of the data
    alone (classic, LIN 1's); a header alone where no slave answers (`u`: a bit, for the frames' ends; `n`: the recording's
    length, for the frame its end cuts)."""
    frames, checks = [], {"sync": 0, "pid_parity": 0, "checksum": 0, "frames": 0, "alternating": 0, "silent": 0}
    split = _split_on_breaks(ch)
    for i, (t, v, ok, last) in enumerate(split):
        e = last + int(10 * u + 0.5)
        # the recording ended before the frame's next byte could be told missing: what follows is not known
        open_ = n is not None and i == len(split) - 1 and n - e < NEXT_CHAR_BITS * u
        if len(v) == 2 and v[0] == 0x55 and lin_pid(int(v[1]) & 0x3F) == v[1]:
            checks["silent"] += 1
            frames.append({"s": t, "e": e, "id": int(v[1]) & 0x3F, "data": "",
                           **({"complete": False} if open_ else {"ok": True, "answered": False})})
        if len(v) < 3:
            continue
        checks["frames"] += 1
        # every byte 0x55 (a run of alternating bits: a clock's burst between two gaps): the sync and the PID's
        # parity hold on it (0x55 is a valid PID), and the checksum by its length's luck
        checks["alternating"] += bool((v == 0x55).all())
        sync, pid, data, cs = int(v[0]), int(v[1]), bytes(int(x) for x in v[2:-1]), int(v[-1])
        enhanced = lin_checksum(data, pid) == cs
        good = (sync == 0x55, lin_pid(pid & 0x3F) == pid, enhanced or lin_checksum(data, 0) == cs)
        checks["sync"] += good[0]
        checks["pid_parity"] += good[1]
        checks["checksum"] += good[2]
        if open_ and good[0] and good[1] and not good[2]:
            # (its bytes are data as far as read, the checksum not seen)
            frames.append({"s": t, "e": e, "id": pid & 0x3F, "data": bytes(int(x) for x in v[2:]).hex(),
                           "complete": False})
            continue
        frames.append({"s": t, "e": e, "id": pid & 0x3F, "data": data.hex(), "ok": all(good),
                       # (the diagnostic frames' is classic in every LIN)
                       **({"checksum": "classic"} if all(good) and not enhanced and pid & 0x3F < 0x3C else {})})
    return {"frames": frames, "checks": checks}


def lin_passed(ck: dict) -> float:
    """The share of LIN's checks that hold: three a frame, two a header nobody answers."""
    n = 3 * ck["frames"] + 2 * ck["silent"]
    return (ck["sync"] + ck["pid_parity"] + ck["checksum"] + 2 * ck["silent"]) / n if n else 0.0


def lin_enough(ck: dict) -> bool:
    """Whether there are frames enough to tell LIN: two, or three headers with no answer at all."""
    return ck["frames"] >= 2 or ck["frames"] + ck["silent"] >= 3


def rdm_ok(v) -> bool:
    """Whether a packet's characters (its start code first) are an RDM message whose checksum holds: start code CC, 01,
    its length to the checksum's two bytes (what follows is the answer to a search, without a break)."""
    if len(v) < 26 or v[0] != 0xCC or v[1] != 1 or not 24 <= v[2] <= len(v) - 2:
        return False
    n = int(v[2])
    return sum(int(x) for x in v[:n]) & 0xFFFF == int(v[n]) << 8 | int(v[n + 1])


DMX_SLOTS = 512            # a packet's, at most


def dmx512(ch, u: float = 0.0, n: int | None = None) -> dict:
    """DMX512: break, start code, up to 512 slots (`u`: a bit, for the packets' ends; `n`: the recording's length, for the
    packet its end cuts)."""
    packets, checks = [], {"packets": 0, "start_code_0": 0, "rdm": 0, "framing_ok": 0, "chars": 0}
    split, most = _split_on_breaks(ch), 0
    for i, (t, v, ok, last) in enumerate(split):
        if len(v) < 2:
            continue
        checks["packets"] += 1
        rdm = rdm_ok(v)
        checks["start_code_0"] += int(v[0]) == 0 or rdm
        checks["rdm"] += rdm
        checks["framing_ok"] += int(ok.sum())
        checks["chars"] += len(ok)
        e = last + int(10 * u + 0.5)
        # (the recording ended before its next slot could: fewer than another packet has, or than there may be)
        cut = (n is not None and i == len(split) - 1 and n - e < NEXT_CHAR_BITS * u
               and len(v) - 1 < (most or DMX_SLOTS) and not rdm)
        most = max(most, len(v) - 1)
        packets.append({"s": t, "e": e, "start_code": int(v[0]), "data": bytes(int(x) for x in v[1:]).hex(),
                        **({"complete": False} if cut else {"ok": rdm} if v[0] == 0xCC else {})})
    return {"packets": packets, "checks": checks}
