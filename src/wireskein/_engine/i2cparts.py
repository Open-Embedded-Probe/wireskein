"""Small parts on I2C whose bytes are commands or bits, not registers (as the Rust core's i2cparts.rs): a switch that
puts the bus through to one of its channels (TCA9548A), a driver of LED digits and matrices (HT16K33)."""
from __future__ import annotations

from .tm1637 import CHARACTERS

BLINKS = ("", ", blinking twice a second", ", blinking once a second", ", blinking every two seconds")


def _span(t: dict) -> dict:
    return {"s": t.get("start", t.get("s")), "e": t.get("end", t.get("e"))}


def switch(addr: int, txs: list[dict]) -> tuple[dict, list[dict]] | bool:
    """(evidence, messages) of a switch: one byte at a time, a bit for each channel, with others spoken to between.
    One channel ever chosen tells it only where it is read back. Else: whether it may be one."""
    out, chosen, back, used, now = [], set(), 0, False, None
    for t in (t for t in txs if t.get("addr_ack", True)):
        if t["addr"] != addr:
            used = used or bool(now)
            continue
        b = bytes(t["bytes"])
        if not b:
            continue
        if len(b) != 1 or t["rw"] == "read" and now is not None and b[0] != now:
            return False
        on = [str(k) for k in range(8) if b[0] >> k & 1]
        text = f"channel{'s' * (len(on) > 1)} {', '.join(on)}" if on else "no channel"
        if t["rw"] == "read":
            back += now is not None and bool(on)
            out.append({**_span(t), "read": "channels", "value": b.hex(), "text": f"read back: {text}"})
        else:
            if len(on) > 1:
                return False
            now = b[0]
            chosen |= {now} - {0}
            out.append({**_span(t), "write": "channels", "value": b.hex(), "text": text})
    if not used or len(chosen) < 2 and not back:
        return bool(out)
    return {"channels": len(chosen), "read_back": back}, out


def _digits(b: bytes) -> str | None:
    """What a clock's four digits show (the common board: digits at 0, 2, 6 and 8, the colon at 4); None: no digits."""
    d = [b[k] for k in (0, 2, 6, 8)] if len(b) >= 9 else []
    if not any(d) or any(b[1::2]) or any(b[10:]) or b[4] not in (0, 2) or any(x & 0x7F not in CHARACTERS for x in d):
        return None
    c = [CHARACTERS[x & 0x7F] + "." * (x >> 7) for x in d]
    return "".join(c[:2]) + ":" * (b[4] == 2) + "".join(c[2:])


def ht16k33(txs: list[dict]) -> tuple[dict, list[dict]] | bool:
    """(evidence, messages) of one address's transactions, where they work such a driver: its clock is turned on, its
    display too, and what it shows is written. Else: whether it may be one."""
    out, seen = [], set()
    for t in txs:
        b = bytes(t["bytes"])
        if not t.get("addr_ack", True) or not b:
            continue
        if t["rw"] == "read":
            out.append({**_span(t), "read": "keys", "value": b.hex(), "text": f"read: {b.hex(' ')}"})
            continue
        c, data = b[0], b[1:]
        if c < 0x10 and len(data) <= 16:
            if not data:                                           # (where the reading after it begins)
                continue
            seen.add("shown")
            said = _digits(data) if c == 0 else None
            text = f'"{said}"' if said else "clear" if not any(data) and len(data) > 1 else f"show: {data.hex(' ')}"
            out.append({**_span(t), "write": "display", "value": data.hex(), "text": text})
            continue
        if data:
            return False
        if c in (0x20, 0x21):
            text = "clock on" if c & 1 else "standby"
            seen |= {"clock"} if c & 1 else set()
        elif 0x80 <= c <= 0x87:
            text = "display on" + BLINKS[c >> 1 & 3] if c & 1 else "display off"
            seen |= {"on"} if c & 1 else set()
        elif c >> 4 == 0xE:
            text = f"brightness {(c & 15) + 1}/16"
        elif 0xA0 <= c <= 0xA3 or c in (0x40, 0x60):
            text = {4: "keys", 6: "interrupts?"}.get(c >> 4, "interrupt pin" if c & 1 else "row pin")
        else:
            return False
        out.append({**_span(t), "command": text, "text": text})
    return ({"known_commands": len(out), "unknown_commands": 0}, out) if len(seen) == 3 else bool(out)
