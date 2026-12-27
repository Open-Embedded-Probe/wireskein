"""A character display (an HD44780: 16 x 2, 20 x 4) behind an I2C port expander (a PCF8574, as the common backpack
boards wire it: P0 RS, P1 R/W, P2 E, P3 the backlight, P4 to P7 the display's D4 to D7), read from the expander's
transactions (as the Rust core's lcd.rs): each fall of E latches four bits, two of them a byte, a command (RS low) or a
character."""
from __future__ import annotations

RS, RW, E, LIGHT = 1, 2, 4, 8
NIBBLES = 8               # latched four bits, this many at least
HELD = 0.9                # the share of them whose other lines hold through E's fall
ROWS = {0x00: 1, 0x40: 2, 0x14: 3, 0x54: 4}      # where a row begins (the third and the fourth of a 20 x 4)


def _latched(txs: list[dict]) -> tuple[list[tuple], int]:
    """[(start, end, the port)] at each fall of E, and how many of them held the other lines through it."""
    out, held, last, since = [], 0, None, None
    for t in txs:
        if t.get("rw") != "write" or not t.get("addr_ack"):
            continue
        for b in t["bytes"]:
            b = int(b)
            if last is not None and last & E and not b & E:
                out.append((since, t.get("end", t.get("e")), last))
                held += (last ^ b) & ~(E | LIGHT) == 0
            if b & E and not (last or 0) & E:
                since = t["s"]
            last = b
    return out, held


def _bytes(got: list[tuple]) -> tuple[list[tuple], int]:
    """[(start, end, is a character, value)] and how many latches made none: a command 3 alone is the start of the
    display's setting up (three of them), a 2 after it what puts it on four lines; all else goes by twos."""
    out, odd, k = [], 0, 0
    fresh = False
    while k < len(got):
        s, e, p = got[k]
        n, rs = p >> 4, p & RS
        if p & RW:                          # (the busy flag asked for: no byte of the display's)
            k += 1
            continue
        nxt = got[k + 1] if k + 1 < len(got) else None
        if not rs and n == 3 and (fresh or (nxt and not nxt[2] & RS and nxt[2] >> 4 == 3)):
            fresh = True
            out.append((s, e, False, 0x30))
            k += 1
        elif not rs and n == 2 and fresh:
            fresh = False
            out.append((s, e, False, 0x20))
            k += 1
        elif nxt is None or nxt[2] & RS != rs or nxt[2] & RW:
            odd += 1
            k += 1
        else:
            out.append((s, nxt[1], bool(rs), n << 4 | nxt[2] >> 4))
            k += 2
    return out, odd


def _command(v: int) -> dict:
    if v & 0x80:
        a = v & 0x7F
        start = max((x for x in ROWS if x <= a and (a >= 0x40) == (x >= 0x40)), default=0)
        # (a 16 x 2's rows are 0x00 and 0x40 on, 40 long each; a 20 x 4's third and fourth begin inside them)
        return {"command": "CURSOR", "address": a, "text": f"row {ROWS[start]}, column {a - start + 1}"}
    if v & 0x40:
        return {"command": "GLYPH", "address": v & 0x3F, "text": f"character {(v & 0x3F) >> 3} drawn"}
    if v & 0x20:
        return {"command": "SETUP", "text": f"{'8' if v & 0x10 else '4'} data lines, {'2 rows' if v & 8 else '1 row'}"}
    if v & 0x10:
        return {"command": "SHIFT",
                "text": f"{'display' if v & 8 else 'cursor'} moved {'right' if v & 4 else 'left'}"}
    if v & 0x08:
        return {"command": "DISPLAY", "text": ("display off" if not v & 4 else "display on"
                                               + (", cursor" if v & 2 else "") + (", blinking" if v & 1 else ""))}
    if v & 0x04:
        return {"command": "ENTRY", "text": f"text goes {'right' if v & 2 else 'left'}"
                                            + (", the display moving" if v & 1 else "")}
    return {"command": "HOME", "text": "cursor home"} if v & 2 else {"command": "CLEAR", "text": "clear"}


def _shown(b: int) -> str:
    """A character of the display's (its own eight drawn ones, and what is not ASCII's, by number)."""
    return {0x5C: "\u00a5", 0x7E: "\u2192", 0x7F: "\u2190", 0xDF: "\u00b0"}.get(b) or (
        chr(b) if 0x20 <= b < 0x7E else f"<{b:02x}>")


def strange(said: list[tuple]) -> int:
    """How many of the bytes a display is seldom sent: a command of nothing, a character that is not ASCII's."""
    return sum(1 for b in said if b[3] == 0 or b[2] and not 0x20 <= b[3] < 0x7E)


def read(txs: list[dict]) -> tuple[dict, list[dict]] | None:
    """(evidence, messages) of one expander's transactions, where they work a display."""
    got, held = _latched(txs)
    if len(got) < NIBBLES or held < HELD * len(got):
        return None
    if (said := told(got)) is None:
        return None
    n, _, odd, messages = said
    return {"known_commands": n, "unknown_commands": odd}, messages


def told(got: list[tuple]) -> tuple[int, int, int, list[dict]] | None:
    """What is latched, where it works a display: how many bytes, how many of them not the one before again, how many
    latches made none, and the messages, the text of a row in one."""
    ways = [_bytes(got), _bytes(got[1:])]             # (a recording may begin between a byte's halves)
    return tell(*min(ways, key=lambda x: (x[1], strange(x[0]))))


def tell(said: list[tuple], odd: int) -> tuple[int, int, int, list[dict]] | None:
    """`told` of the bytes themselves, (start, end, is a character, value) each."""
    n = len(said)
    if odd > (1 - HELD) * n or any(not c and v == 0 for _, _, c, v in said):
        return None
    out, drawing = [], False
    for s, e, char, v in said:
        end = {"e": e} if e is not None else {}
        if not char:
            m = _command(v)
            drawing = m["command"] == "GLYPH"
            out.append({"s": s, **end, **m})
            continue
        last = out[-1] if out else None
        kind = "PIXELS" if drawing else "TEXT"
        if last is None or last["command"] != kind:
            out.append({"s": s, **end, "command": kind, "bytes": "", "text": ""})
            last = out[-1]
        last.update(end)
        last["bytes"] += f"{v:02x}"
        last["text"] = "pixels" if drawing else f'"{"".join(_shown(b) for b in bytes.fromhex(last["bytes"]))}"'
    if not any(m["command"] in ("TEXT", "CURSOR", "SETUP") for m in out):
        return None
    new = sum(k == 0 or x[2:] != said[k - 1][2:] for k, x in enumerate(said))
    return n, new, odd, out
