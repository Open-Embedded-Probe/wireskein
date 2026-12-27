"""A TM1637 (Titan Micro; the four digit clock displays) read from an I2C reading of its two wires (as the Rust core's
tm1637.rs). It frames as I2C does - a start, bytes each acknowledged by the chip, a stop - but has no address, and
sends each byte its lowest bit first: an I2C reader takes its command 0x40 for a write to 0x01, and 0xC0 with the
digits for a read of 0x01."""
from __future__ import annotations

DIGITS = 6
# a digit's segments (bit 0: a, the top one, ... bit 6: g, the middle one) as a character
CHARACTERS = {0x00: " ", 0x3F: "0", 0x06: "1", 0x5B: "2", 0x4F: "3", 0x66: "4", 0x6D: "5", 0x7D: "6", 0x07: "7",
              0x27: "7", 0x7F: "8", 0x6F: "9", 0x77: "A", 0x7C: "b", 0x39: "C", 0x5E: "d", 0x79: "E", 0x71: "F",
              0x40: "-", 0x08: "_", 0x63: "\u00b0", 0x76: "H", 0x38: "L", 0x54: "n", 0x5C: "o", 0x73: "P", 0x50: "r",
              0x78: "t", 0x3E: "U"}


def _turned(b: int) -> int:
    return int(f"{b:08b}"[::-1], 2)


def shown(digits: bytes) -> str:
    """What the digits show; a digit's eighth segment is its point (a clock's: the colon after its second digit)."""
    return "".join(CHARACTERS.get(d & 0x7F, "?") + ("." if d & 0x80 else "") for d in digits)


def _message(t: dict) -> dict | None:
    """What one transaction asks of the chip; None: nothing it knows."""
    if t.get("rw") not in ("read", "write") or t["addr"] > 0x7F:
        return None
    first = _turned(t["addr"] << 1 | (t["rw"] == "read"))
    data = bytes(_turned(int(b)) for b in t["bytes"])
    n = len(data)
    if first in (0x40, 0x44) and not n:
        m = {"command": "WRITE", "text": "write digits" if first == 0x40 else "write one digit"}
    elif first in (0x42, 0x46) and n == 1:
        m = {"command": "KEYS", "bytes": data.hex(),
             "text": "keys: none" if data[0] == 0xFF else f"keys: 0x{data.hex()}"}
    elif 0xC0 <= first <= 0xC5 and 1 <= n <= DIGITS - (first - 0xC0):
        at = first - 0xC0 + 1
        m = {"command": "DIGITS", "digit": at, "bytes": data.hex(),
             "text": f'"{shown(data)}"' + ("" if at == 1 else f" from digit {at}")}
    elif 0x80 <= first <= 0x87 and not n:
        m = {"command": "OFF", "text": "display off"}
    elif 0x88 <= first <= 0x8F and not n:
        m = {"command": "ON", "brightness": first - 0x87, "text": f"brightness {first - 0x87}/8"}
    else:
        return None
    return {"s": t["s"], **({"e": t["e"]} if t.get("e") is not None else {}), **m}


def read(txs: list[dict]) -> tuple[dict, list[dict]] | None:
    """(evidence, messages) where every transaction is a command of the chip's and digits are written after the
    command that says so."""
    ms = [_message(t) for t in txs]
    if None in ms or not any(a["command"] == "WRITE" and b["command"] == "DIGITS" for a, b in zip(ms, ms[1:])):
        return None
    return {"known_commands": len(ms), "unknown_commands": 0}, ms
