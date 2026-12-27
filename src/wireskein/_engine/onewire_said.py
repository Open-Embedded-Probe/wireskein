"""What a 1-Wire bus's bytes after a reset say (the Rust core's onewire::said): the command that picks a device, the
device's own command, and a thermometer's (a DS18B20 and its kind) temperature."""
from __future__ import annotations

FAMILY = {0x01: "DS1990A", 0x10: "DS18S20", 0x22: "DS1822", 0x28: "DS18B20", 0x3B: "DS1825", 0x42: "DS28EA00"}
THERMOMETERS = (0x10, 0x22, 0x28, 0x3B, 0x42)
FUNCTION = {0x44: "convert temperature", 0x48: "copy scratchpad", 0xB8: "recall settings"}


def crc8(b: bytes) -> int:
    """The 1-Wire CRC (x^8 + x^5 + x^4 + 1, the lowest bit first): 0 over bytes and their CRC."""
    c = 0
    for x in b:
        c ^= x
        for _ in range(8):
            c = c >> 1 ^ (0x8C if c & 1 else 0)
    return c


def _rom(b: bytes) -> tuple[str, dict]:
    ok = crc8(b) == 0 and any(b)
    name = FAMILY.get(b[0]) if ok else None
    return (f"{name} " if name else "") + b.hex(), {"rom": b.hex(), "checksum_ok": ok}


def _found(b: bytes) -> bytes:
    """The ROM a search went to: of each three slots (a bit, its inverse, the way taken) the third."""
    v = int.from_bytes(b[:24], "little")
    return sum((v >> 3 * k + 2 & 1) << k for k in range(64)).to_bytes(8, "little")


def _scratchpad(b: bytes) -> tuple[str, dict]:
    if b == b"\xff" * 9:
        return "read scratchpad: no answer", {}
    if crc8(b) or not any(b):
        return "read scratchpad: " + b.hex(" "), {"checksum_ok": False}
    raw = int.from_bytes(b[:2], "little", signed=True)
    if b[4] & 0x9F == 0x1F:
        t = (raw & -1 << 3 - (b[4] >> 5)) / 16          # (the bits its resolution leaves unset)
    elif b[4] == b[5] == 0xFF:
        t = raw / 2
    else:
        return "read scratchpad: " + b.hex(" "), {"checksum_ok": True}
    said = f"{t:.4f}".rstrip("0").rstrip(".")
    return (f"read scratchpad: {said} \u00b0C",
            {"checksum_ok": True, "values": [{"name": "temperature", "value": t, "unit": "\u00b0C"}]})


def said(data: bytes, presence: bool) -> dict:
    """The reset's `text`, and with it `rom`, `checksum_ok` and `values` where it has them."""
    if not data:
        return {} if presence else {"text": "no device"}
    pick, rest, more, family = data[0], data[1:], {}, None
    if pick in (0xCC, 0x3C):
        text = "skip ROM"
    elif pick in (0x55, 0x69) and len(rest) >= 8:
        who, more = _rom(rest[:8])
        text, family, rest = f"match ROM {who}", rest[0], rest[8:]
    elif pick == 0x33 and len(rest) >= 8:
        who, more = _rom(rest[:8])
        text, rest = f"read ROM: {who}", rest[8:]
    elif pick in (0xF0, 0xEC):
        text = "search ROM" if pick == 0xF0 else "search alarms"
        if len(rest) >= 24:
            who, more = _rom(_found(rest))
            text, rest = f"{text}: {who}", rest[24:]
        else:
            rest = b""
    elif pick == 0xA5:
        text = "resume"
    else:
        return {"text": data.hex(" ")}
    if rest:
        does, args = rest[0], rest[1:]
        if family is not None and family not in THERMOMETERS:
            text += ", " + rest.hex(" ")
        elif does == 0xBE and len(args) >= 9:
            t, m = _scratchpad(args[:9])
            if "checksum_ok" in m and more.get("checksum_ok") is False:
                m["checksum_ok"] = False
            text, more = f"{text}, {t}", {**more, **m}
        elif does == 0xB4 and args:
            text += ", read power supply: " + ("its own" if args[0] & 1 else "the data line")
        elif does == 0x4E and len(args) >= 2:
            text += ", write scratchpad: " + args.hex(" ")
        elif does in FUNCTION:
            text += ", " + FUNCTION[does]
        else:
            text += ", " + rest.hex(" ")
    if not presence:
        text += ", no device"
    return {**more, "text": text}
