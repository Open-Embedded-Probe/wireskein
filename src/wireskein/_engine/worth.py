"""What the bytes a part answers are worth, in their unit (a device pack's [[value]]; the Rust core's devices.rs
`values`)."""
from __future__ import annotations

import math
import struct

# how a value of an answer is written ([[value]]'s `type`): its bytes, their order, whether it has a sign
TYPES = {"u8": (1, "big", False), "s8": (1, "big", True), "u16": (2, "big", False), "s16": (2, "big", True),
         "u16le": (2, "little", False), "s16le": (2, "little", True), "u20": (3, "big", False),
         "u20low": (3, "big", False),               # (twenty bits, at the top or at the bottom of three bytes)
         "u24le": (3, "little", False), "s13": (2, "big", False),       # (s13: the lowest thirteen bits, signed)
         "u13hi": (2, "big", False),                # (the highest thirteen)
         "s24": (3, "big", True), "u7": (1, "big", False),      # (u7: a bit of another meaning above them)
         "f32crc": (5, "big", False)}               # (a float in two words, a check after each)


def values(pack, of: int, b: bytes, step: int | None, written: bool = False) -> list[dict]:
    """What an answer's bytes are worth ([[value]]: raw * scale / per + offset, in its unit); of: the command answered,
    or the register read from, `step` bytes each (a read goes on into the next ones). written: what is
    sent to it, of which only those are told that say so (`written`)."""
    out = []
    for v in pack.get("value", []):
        if written and not v.get("written"):
            continue
        size, order, signed = TYPES[v.get("type", "u16")]
        for x in v["of"]:
            at = int(v.get("at", 0)) + (0 if step is None else (int(x) - of) * step)
            if (step is None and int(x) != of) or not 0 <= at <= len(b) - size:
                continue
            raw = int.from_bytes(b[at:at + size], order, signed=signed)
            raw = raw >> 4 if v.get("type") == "u20" else raw & 0xFFFFF if v.get("type") == "u20low" else raw
            raw = raw >> 3 if v.get("type") == "u13hi" else raw
            raw = ((raw & 0x1FFF) ^ 0x1000) - 0x1000 if v.get("type") == "s13" else raw
            raw = raw & 0x7F if v.get("type") == "u7" else raw
            if v.get("type") == "f32crc":
                (raw,) = struct.unpack(">f", b[at:at + 2] + b[at + 3:at + 5])
                if not math.isfinite(raw):
                    continue
            got = raw * float(v.get("scale", 1)) / float(v.get("per", 1)) + float(v.get("offset", 0))
            out.append({"name": v["name"], "value": float(f"{got:.{int(v.get('digits', 0))}f}"),
                        "unit": v.get("unit", "")})
            break
    return out


def said(pack, values: list[dict]) -> str:
    """An answer's values in words."""
    digits = {v["name"]: int(v.get("digits", 0)) for v in pack.get("value", [])}
    return ", ".join(f"{v['name']} {v['value']:.{digits[v['name']]}f} {v['unit']}".rstrip() for v in values)
