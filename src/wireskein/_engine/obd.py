"""A car's diagnostics on CAN (OBD-II, ISO 15765-4, and UDS's services; the Rust core's obd.rs): what the frames of the
identifiers kept for it ask and answer, a message of several frames put together (ISO 15765-2)."""
from __future__ import annotations

# service 01's data: number, name, bytes, value = raw * a / b + c, unit
DATA = [
    (0x04, "engine load", 1, 100, 255, 0, "%"), (0x05, "coolant", 1, 1, 1, -40, "\u00b0C"),
    (0x06, "short fuel trim 1", 1, 100, 128, -100, "%"), (0x07, "long fuel trim 1", 1, 100, 128, -100, "%"),
    (0x08, "short fuel trim 2", 1, 100, 128, -100, "%"), (0x09, "long fuel trim 2", 1, 100, 128, -100, "%"),
    (0x0A, "fuel pressure", 1, 3, 1, 0, "kPa"), (0x0B, "intake pressure", 1, 1, 1, 0, "kPa"),
    (0x0C, "engine speed", 2, 1, 4, 0, "rpm"), (0x0D, "speed", 1, 1, 1, 0, "km/h"),
    (0x0E, "timing advance", 1, 1, 2, -64, "\u00b0"), (0x0F, "intake air", 1, 1, 1, -40, "\u00b0C"),
    (0x10, "air flow", 2, 1, 100, 0, "g/s"), (0x11, "throttle", 1, 100, 255, 0, "%"),
    (0x1F, "run time", 2, 1, 1, 0, "s"), (0x21, "distance with the lamp on", 2, 1, 1, 0, "km"),
    (0x2F, "fuel level", 1, 100, 255, 0, "%"), (0x31, "distance since cleared", 2, 1, 1, 0, "km"),
    (0x33, "barometer", 1, 1, 1, 0, "kPa"), (0x42, "module voltage", 2, 1, 1000, 0, "V"),
    (0x45, "relative throttle", 1, 100, 255, 0, "%"), (0x46, "outside air", 1, 1, 1, -40, "\u00b0C"),
    (0x49, "pedal", 1, 100, 255, 0, "%"), (0x4C, "commanded throttle", 1, 100, 255, 0, "%"),
    (0x5C, "engine oil", 1, 1, 1, -40, "\u00b0C"), (0x5E, "fuel rate", 2, 1, 20, 0, "L/h")]
SERVICES = {0x01: "current data", 0x02: "freeze frame", 0x03: "stored codes", 0x04: "clear codes",
            0x07: "pending codes", 0x09: "vehicle", 0x0A: "permanent codes", 0x10: "session", 0x11: "ECU reset",
            0x14: "clear codes", 0x19: "read codes", 0x22: "read data", 0x27: "security access",
            0x28: "communication control", 0x2E: "write data", 0x2F: "input output control", 0x31: "routine",
            0x34: "download", 0x35: "upload", 0x36: "transfer", 0x37: "transfer end", 0x3E: "tester present",
            0x85: "code setting"}
VEHICLE = {0x02: "VIN", 0x04: "calibration ID", 0x06: "calibration check", 0x0A: "ECU name"}
REFUSED = {0x10: "general reject", 0x11: "service not supported", 0x12: "not supported", 0x13: "wrong length",
           0x21: "busy", 0x22: "conditions not correct", 0x24: "wrong sequence", 0x31: "out of range",
           0x33: "access denied", 0x35: "invalid key", 0x36: "too many attempts", 0x37: "too early",
           0x78: "wait, answer pending", 0x7E: "not in this session", 0x7F: "not in this session"}
GO_ON = ("go on", "wait", "too long")


def asks(ident: int, extended: bool) -> bool | None:
    """Whether an identifier is a tester's (True) or a control unit's (False); None: not kept for diagnostics."""
    if not extended:
        return True if 0x7DF <= ident <= 0x7E7 else False if 0x7E8 <= ident <= 0x7EF else None
    if ident == 0x18DB33F1 or ident & 0xFFFF00FF == 0x18DA00F1:
        return True
    return False if ident & 0xFFFFFF00 == 0x18DAF100 else None


def _number(x: float) -> str:
    return f"{x:.2f}".rstrip("0").rstrip(".")


def _pid(p: int) -> str:
    return next((d[1] for d in DATA if d[0] == p), None) or (
        "supported data" if p % 0x20 == 0 else "status" if p == 1 else f"data {p:02x}")


def _codes(b: bytes) -> str:
    """Trouble codes, two bytes each (zeros fill a frame up)."""
    said = [f"{'PCBU'[b[i] >> 6]}{b[i] >> 4 & 3}{b[i] & 15:X}{b[i + 1]:02X}" for i in range(0, len(b) - 1, 2)
            if b[i] or b[i + 1]]
    return ", ".join(said) or "none"


def _characters(b: bytes) -> str | None:
    b = b.strip(b"\0")
    return b.decode("ascii") if b and all(32 <= x < 127 for x in b) else None


def message(b: bytes, asked: bool) -> dict | None:
    """What a whole message says: `text`, and `values` where it brings some; None: none known."""
    if asked:
        name = SERVICES.get(b[0])
        if name is None:
            return None
        rest = b[1:]
        if b[0] == 1 and rest:
            return {"text": ", ".join(map(_pid, rest)) + "?"}
        if b[0] == 9 and rest:
            return {"text": VEHICLE.get(rest[0], f"vehicle {rest[0]:02x}") + "?"}
        return {"text": name + (" " + rest.hex(" ") if rest else "")}
    if b[0] == 0x7F and len(b) >= 3:
        return {"text": f"refused: {SERVICES.get(b[1], f'{b[1]:02x}')}, {REFUSED.get(b[2], f'{b[2]:02x}')}"}
    name = SERVICES.get(b[0] - 0x40)
    if name is None:
        return None
    service, rest = b[0] - 0x40, b[1:]
    if service == 1 and rest:
        said, values = [], []
        while rest:
            p, rest = rest[0], rest[1:]
            d = next((d for d in DATA if d[0] == p), None)
            if d is not None and len(rest) >= d[2]:
                x = int.from_bytes(rest[:d[2]], "big") * d[3] / d[4] + d[5]
                said.append(f"{d[1]} {_number(x)} {d[6]}")
                values.append({"name": d[1], "value": x, "unit": d[6]})
                rest = rest[d[2]:]
            elif p == 1 and len(rest) >= 4:
                n = rest[0] & 0x7F
                said.append(f"lamp {'on' if rest[0] & 0x80 else 'off'}, {n} code{'' if n == 1 else 's'}")
                rest = rest[4:]
            elif p % 0x20 == 0 and len(rest) >= 4:
                has = [f"{p + k + 1:02x}" for k in range(32) if int.from_bytes(rest[:4], "big") >> 31 - k & 1]
                said.append("supported: " + (" ".join(has) or "none"))
                rest = rest[4:]
            else:
                said.append(_pid(p) + (": " + rest.hex(" ") if rest else ""))
                break
        return {"text": ", ".join(said), **({"values": values} if values else {})}
    if service in (3, 7, 10) and rest:
        return {"text": f"{name}: {_codes(rest[1:])}"}
    if service == 9 and len(rest) >= 2:
        what = VEHICLE.get(rest[0], f"vehicle {rest[0]:02x}")
        return {"text": f"{what}: {_characters(rest[2:]) or rest[2:].hex(' ')}"}
    if service == 4:
        return {"text": "codes cleared"}
    if service == 0x22 and len(rest) > 2:
        return {"text": f"{rest[:2].hex()}: {_characters(rest[2:]) or rest[2:].hex(' ')}"}
    return {"text": f"{name}: OK" + (" " + rest.hex(" ") if rest else "")}


def said(rows: list[dict]) -> None:
    """The `text` and `values` of a CAN bus's frames that carry diagnostics; of a message in several, on its last."""
    parts: dict[int, tuple[int, bytes, int]] = {}
    for r in rows:
        if not r.get("ok") or r.get("rtr") or r.get("id") is None or not r.get("data"):
            continue
        asked = asks(r["id"], bool(r.get("ide")))
        b = bytes.fromhex(r["data"])
        if asked is None:
            continue
        kind, low = b[0] >> 4, b[0] & 15
        got = None
        if kind == 0 and 1 <= low < len(b):
            got = message(b[1:1 + low], asked)
        elif kind == 1 and len(b) == 8 and (n := low << 8 | b[1]) >= 8:
            parts[r["id"]] = (n, b[2:], 1)
            got = {"text": f"first part of {n} bytes"}
        elif kind == 2 and r["id"] in parts:
            n, sofar, turn = parts.pop(r["id"])
            if turn == low:
                sofar += b[1:]
                if len(sofar) >= n:
                    got = message(sofar[:n], asked) or {"text": "last part"}
                else:
                    parts[r["id"]] = (n, sofar, turn + 1 & 15)
                    got = {"text": "next part"}
        elif kind == 3 and low < 3 and len(b) >= 3:
            got = {"text": GO_ON[low]}
        r.update(got or {})
