"""What a radio receiver tells a flight controller on a UART: SBUS (100000 baud), iBUS and CRSF - the sticks' channels,
and how the link is. Each frame with its first and last tick and in words (crates/wireskein-core/src/rc.rs)."""
from __future__ import annotations

SHARE = 0.6              # the frames hold this share of the line's bytes at least
SBUS_BAUD = (97e3, 103e3)
SBUS, IBUS = 25, 32      # a frame's bytes
GAP = 1.6                # characters: the bytes of an SBUS frame come closer than this
CRSF_BAUD = 100e3        # CRSF is this fast at least
CRSF_TO = (0xC8, 0xEA, 0xEC, 0xEE)       # whom a CRSF frame is for: the flight controller, the handset, a receiver, a module
CRSF_MOST = 62           # its bytes after the length at most
CRSF_TYPES = {0x02: "GPS", 0x07: "vertical speed", 0x08: "battery", 0x09: "altitude", 0x0B: "heartbeat",
              0x14: "link", 0x16: "channels", 0x1E: "attitude", 0x21: "flight mode", 0x28: "ping", 0x29: "device",
              0x2B: "setting", 0x2C: "setting read", 0x2D: "setting write", 0x32: "command", 0x3A: "radio"}


def _packed(b: bytes) -> list[int]:
    """Sixteen channels of 11 bits, the first in the lowest bits."""
    x = int.from_bytes(b[:22], "little")
    return [x >> 11 * k & 0x7FF for k in range(16)]


def _us(raw: int) -> int:
    """An SBUS or CRSF channel as the pulse it stands for: 992 is 1500 us, 172 is 988, 1811 is 2012."""
    return (raw * 5 + 4) // 8 + 880


def _sticks(us: list[int]) -> str:
    return " ".join(map(str, us)) + " us"


def _crc8(b: bytes) -> int:
    c = 0
    for x in b:
        c ^= x
        for _ in range(8):
            c = (c << 1 ^ 0xD5) & 0xFF if c & 0x80 else c << 1
    return c


def _sbus(b: bytes) -> dict | None:
    if len(b) < SBUS or b[0] != 0x0F or b[24] & 0xCF or b[23] & 0xF0:
        return None
    ch, flags = _packed(b[1:23]), b[23]
    said = f"SBUS: {_sticks([_us(x) for x in ch])}"
    state = {**({"lost": True} if flags & 4 else {}), **({"failsafe": True} if flags & 8 else {})}
    return {"kind": "SBUS", "channels": ch, **state,
            "text": said + (", a frame lost" if flags & 4 else "") + (", failsafe" if flags & 8 else "")}


def _ibus(b: bytes) -> dict | None:
    if len(b) < IBUS or b[:2] != b"\x20\x40" or 0xFFFF - sum(b[:30]) != int.from_bytes(b[30:32], "little"):
        return None
    ch = [int.from_bytes(b[k:k + 2], "little") & 0xFFF for k in range(2, 30, 2)]
    return {"kind": "iBUS", "channels": ch, "text": f"iBUS: {_sticks(ch)}"}


def _crsf(b: bytes) -> tuple[int, dict] | None:
    """(its bytes, what it says)"""
    if len(b) < 4 or b[0] not in CRSF_TO or not 2 <= b[1] <= CRSF_MOST or len(b) < b[1] + 2:
        return None
    n = b[1] + 2
    if _crc8(b[2:n - 1]) != b[n - 1]:
        return None
    k, d = b[2], b[3:n - 1]
    name = CRSF_TYPES.get(k, f"type 0x{k:02x}")
    m: dict = {"kind": "CRSF"}
    if k == 0x16 and len(d) == 22:
        m["channels"] = _packed(d)
        name = _sticks([_us(x) for x in m["channels"]])
    elif k == 0x14 and len(d) == 10:
        name = f"link: quality {d[2]} %, -{min(d[0], d[1] or d[0])} dBm, SNR {d[3] - (d[3] >> 7 << 8)} dB"
    elif k == 0x08 and len(d) == 8:
        v, a, used = (int.from_bytes(d[x:y], "big") for x, y in ((0, 2), (2, 4), (4, 7)))
        name = f"battery: {v // 10}.{v % 10} V, {a // 10}.{a % 10} A, {used} mAh used, {d[7]} % left"
    elif k == 0x21:
        name = f"flight mode: {''.join(chr(x) if 32 <= x < 127 else '.' for x in d.rstrip(bytes(1)))}"
    elif d:
        name += f": {d.hex(' ')}"
    return n, {**m, "text": f"CRSF: {name}"}


def frames(v: bytes, st: list[int], cs: float, baud: float) -> tuple[list[dict], int]:
    """The frames in a line's bytes (st: their ticks, cs: a character's), and how many of the bytes are in none; no frame
    where they hold few of the bytes."""
    out, k, held = [], 0, 0
    sbus = SBUS_BAUD[0] <= baud <= SBUS_BAUD[1]
    while k < len(v):
        got = None
        if v[k] == 0x0F and sbus and k + SBUS <= len(v) and st[k + SBUS - 1] - st[k] <= GAP * cs * (SBUS - 1):
            m = _sbus(v[k:k + SBUS])
            got = m and (SBUS, m)
        elif v[k] == 0x20:
            m = _ibus(v[k:k + IBUS])
            got = m and (IBUS, m)
        elif baud >= CRSF_BAUD:
            got = _crsf(v[k:k + CRSF_MOST + 2])
        if got is None:
            k += 1
            continue
        n, m = got
        out.append({"s": st[k], "e": int(st[k + n - 1] + cs) - 1, **m})
        k, held = k + n, held + n
    return (out, len(v) - held) if held >= SHARE * len(v) else ([], len(v))
