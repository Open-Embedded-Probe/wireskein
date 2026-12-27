"""A memory on I2C (an EEPROM of the 24Cxx kind, an FRAM), as the Rust core's eeprom.rs: a place in it, one byte or
two, then the bytes written there, or read after it. It is told by what is read back as written, or by its silence
while it writes; what a monitor's says (EDID) is read."""
from __future__ import annotations

SHOWN = 8                 # bytes written out, at most
SAME = 8                  # so many bytes read as they were written, at least
PAGE = 128                # what one writing holds, at most (a larger part's page is 256: its place has three bytes)
HEAD = bytes.fromhex("00ffffffffffff00")            # an EDID's first bytes


def _hex(b: bytes) -> str:
    return b[:SHOWN].hex(" ") + (f" ... ({len(b)} bytes)" if len(b) > SHOWN else "")


def edid(b: bytes) -> str | None:
    """What a monitor's first 128 bytes say: who made it, its name, the picture it likes best."""
    if len(b) < 128 or b[:8] != HEAD or sum(b[:128]) % 256:
        return None
    n = b[8] << 8 | b[9]
    maker, name, size = "".join(chr(64 + (n >> k & 31)) for k in (10, 5, 0)), "", ""
    for k in range(54, 126, 18):
        d = b[k:k + 18]
        if d[:4] == b"\0\0\0\xfc":
            name = "".join(chr(x) for x in d[5:].split(b"\n")[0] if 32 <= x < 127).strip()
        elif (d[0] or d[1]) and not size:
            size = f", {d[2] | (d[4] >> 4) << 8} x {d[5] | (d[7] >> 4) << 8}"
    return f"monitor {name} ({maker}){size}" if name else f"monitor of {maker}{size}"


def _with(txs: list[dict], n: int) -> tuple[tuple, dict, list[dict]] | None:
    """The transactions read as a memory's whose places are `n` bytes; None: one of them is none."""
    memory: dict[int, int] = {}
    at, sets, same, polls, wrote = None, 0, 0, 0, False      # (at: where it is; wrote: the last thing was a writing)
    msgs: list[dict] = []
    monitor = False
    for t in txs:
        b, span = bytes(t["bytes"]), {"s": t.get("start", t.get("s")), "e": t.get("end", t.get("e"))}
        if not t.get("addr_ack", True):
            if wrote:                                         # (it does not answer while it writes)
                polls += 1
                if msgs[-1].get("command") == "BUSY":
                    msgs[-1] |= {"e": span["e"], "count": msgs[-1]["count"] + 1}
                else:
                    msgs.append({**span, "command": "BUSY", "count": 1})
                msgs[-1]["text"] = f"busy writing, asked {msgs[-1]['count']} times"
            continue
        if t["rw"] == "write":
            if not b:
                continue                                      # (asked whether it is there)
            if len(b) < n:
                return None
            at, b = int.from_bytes(b[:n], "big"), b[n:]
            wrote = bool(b)
            if not b:
                sets += 1
                continue
            if len(b) > PAGE:
                return None
            memory |= {at + k: x for k, x in enumerate(b)}
            msgs.append({**span, "write": f"0x{at:0{2 * n}x}", "value": b.hex(),
                         "text": f"write at 0x{at:0{2 * n}x}: {_hex(b)}"})
            at += len(b)
        elif b:
            wrote = False
            if at is None:
                msgs.append({**span, "read": "on", "value": b.hex(), "text": f"read on: {_hex(b)}"})
                continue
            known = [(memory[at + k], x) for k, x in enumerate(b) if at + k in memory]
            if any(a != x for a, x in known):
                return None
            same += len(known) if len({a for a, _ in known}) > 1 else 0
            says = edid(b) if at % 256 == 0 else None
            monitor |= says is not None
            msgs.append({**span, "read": f"0x{at:0{2 * n}x}", "value": b.hex(),
                         "text": f"read at 0x{at:0{2 * n}x}: {says or _hex(b)}"})
            at += len(b)
    if not (monitor or same >= SAME or polls and memory):
        return None
    ev = {"pointer_bytes": n, "accesses": len(msgs), "read_back": same, "busy": polls}
    return (monitor, sets, same), ev, msgs


def read(txs: list[dict]) -> tuple[str, str, dict, list[dict]] | None:
    """(name, level, evidence, messages) of what is said to one address, where it is a memory."""
    got = [x for n in (1, 2) if (x := _with(txs, n)) is not None]
    if not got:
        return None
    score, ev, msgs = max(got, key=lambda x: x[0])
    return ("EDID", "identified", ev, msgs) if score[0] else ("EEPROM (24Cxx)", "consistent", ev, msgs)
