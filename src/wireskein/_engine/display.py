"""A display on SPI (as the Rust core's display.rs): the line that tells its commands from what goes with them (D/C,
RS, A0) or, on three wires, a bit before each byte; what it is told is written in words. Three kinds: a colour display
of the MIPI command set (an ILI9341, an ST7789, an ST7735, a GC9A01), a small OLED (oled.py), an e-paper (an SSD1680
and its kind)."""
from __future__ import annotations

import numpy as np

from . import oled

COMMANDS = 4              # known commands, this many at least
KNOWN = 0.8               # the share of the commands that are known, with as many bytes as they take, at least
SURE = 3                  # so many different ones that take bytes, each with as many: it is one of these displays
SHOWN = 8                 # a setting's bytes written, at most

# the MIPI command set: how many bytes a command takes (None: any), its name, what it says
MIPI = {0x00: (0, "NOP", "nothing"), 0x01: (0, "RESET", "reset"), 0x04: (None, "READ", "read its ID"),
        0x09: (None, "READ", "read its status"), 0x0A: (None, "READ", "read its power mode"),
        0x10: (0, "SLEEP", "sleeps"), 0x11: (0, "SLEEP", "wakes up"), 0x12: (0, "SHOW", "a part of the screen"),
        0x13: (0, "SHOW", "the whole screen"), 0x20: (0, "INVERT", "not inverted"), 0x21: (0, "INVERT", "inverted"),
        0x26: (1, "SETUP", "gamma curve"), 0x28: (0, "DISPLAY", "display off"), 0x29: (0, "DISPLAY", "display on"),
        0x2A: (4, "COLUMN", "columns"), 0x2B: (4, "ROW", "rows"), 0x2C: (None, "PIXELS", "pixels"),
        0x2D: (None, "SETUP", "colour table"), 0x2E: (None, "READ", "read its pixels"), 0x30: (4, "SHOW", "shows rows"),
        0x33: (6, "SCROLL", "scroll area"), 0x34: (0, "SYNC", "frame signal off"), 0x35: (1, "SYNC", "frame signal on"),
        0x36: (1, "MIRROR", "orientation"), 0x37: (2, "SCROLL", "scrolled by"), 0x38: (0, "COLOUR", "all colours"),
        0x39: (0, "COLOUR", "8 colours"), 0x3A: (1, "COLOUR", "colours"), 0x3C: (None, "PIXELS", "pixels"),
        0x51: (1, "BRIGHTNESS", "brightness"), 0x53: (1, "SETUP", "brightness control"),
        0x55: (1, "SETUP", "backlight saving")}
MAKERS = 0xB0             # and from here on those of the chip's maker
CHIPS = (("ILI9341", {0xCB, 0xCF, 0xED}), ("ST7789", {0xBB, 0xC6, 0xD0}))
DEPTH = {3: 12, 5: 16, 6: 18, 7: 24}      # bits a pixel (of 0x3A)
# an e-paper of the SSD16xx (Solomon Systech): the same
EPAPER = {0x01: ((3,), "SETUP", "rows"), 0x03: ((1,), "SETUP", "gate voltage"),
          0x04: ((1, 3), "SETUP", "source voltages"), 0x0C: ((3, 4), "SETUP", "soft start"),
          0x10: ((1,), "SLEEP", "deep sleep"), 0x11: ((1,), "ORDER", "order drawn"), 0x12: ((0,), "RESET", "reset"),
          0x18: ((1,), "SETUP", "temperature sensor"), 0x1A: ((1, 2), "SETUP", "temperature"),
          0x20: ((0,), "REFRESH", "refresh"), 0x21: ((1, 2), "SETUP", "refresh setting"),
          0x22: ((1,), "SETUP", "refresh steps"), 0x24: (None, "PIXELS", "black and white pixels"),
          0x26: (None, "PIXELS", "red or old pixels"), 0x2C: ((1,), "SETUP", "VCOM"),
          0x32: (None, "SETUP", "waveform table"), 0x37: (None, "SETUP", "display option"),
          0x3C: ((1,), "SETUP", "border"), 0x44: ((2, 4), "COLUMN", "columns"), 0x45: ((4,), "ROW", "rows"),
          0x4E: ((1, 2), "COLUMN", "column"), 0x4F: ((2,), "ROW", "row"), 0x74: ((1,), "SETUP", "analog block"),
          0x7E: ((1,), "SETUP", "digital block")}


def _hex(b) -> str:
    return " ".join(f"0x{x:02x}" for x in b[:SHOWN]) + (" ..." if len(b) > SHOWN else "")


def _pairs(a: list[int]) -> list[int]:
    return [a[k] << 8 | a[k + 1] for k in range(0, len(a) - 1, 2)]


def _mipi(c: int, a: list[int], count: int, state: dict) -> tuple[bool | None, dict]:
    """(whether a command is one of the set with what it takes; None for its maker's, what it says)."""
    if c not in MIPI:
        return (None if c >= MAKERS else False), {"command": f"0x{c:02x}", "text": f"setting 0x{c:02x}"
                                                  + (f": {_hex(a)}" if a else "")}
    n, name, text = MIPI[c]
    fits = n is None or n == count
    if fits and c in (0x2A, 0x2B, 0x30):
        x, y = _pairs(a)
        fits = x <= y
        state[c] = y - x + 1
        text += f" {x} to {y}"
    elif c in (0x2C, 0x3C):
        w, h, bits = state.get(0x2A), state.get(0x2B), state.get(0x3A, 16)
        # (18 bits a pixel go as three bytes)
        whole = c == 0x2C and w and h and count == w * h * (24 if bits == 18 else bits) // 8
        text = f"{w} x {h} pixels" if whole else f"pixels, {count} bytes"
    elif fits and c == 0x3A:
        bits = DEPTH.get(a[0] & 7)
        fits = bits is not None
        state[c] = bits or 16
        text += f" of {bits} bits" if bits else f" {_hex(a)}"
    elif fits and c == 0x36:
        way = [w for bit, w in ((0x20, "rows and columns swapped"), (0x40, "right to left"), (0x80, "bottom to top"))
               if a[0] & bit]
        text += ": " + (", ".join(way) or "as it is") + (", BGR" if a[0] & 8 else "")
    elif fits and c == 0x37:
        text += f" {_pairs(a)[0]}"
    elif fits and c == 0x51:
        text += f" {a[0]}"
    elif a and name != "READ":
        text += f" {_hex(a)}"
    return fits, {"command": name, "text": text, **({"count": count} if name == "PIXELS" else {})}


def _epaper(c: int, a: list[int], count: int, state: dict) -> tuple[bool | None, dict]:
    if c not in EPAPER:
        return False, {"command": f"0x{c:02x}", "text": f"setting 0x{c:02x}" + (f": {_hex(a)}" if a else "")}
    n, name, text = EPAPER[c]
    fits = n is None or count in n
    # (a place is told low byte first)
    if fits and c == 0x01:
        text = f"{(a[0] | a[1] << 8) + 1} rows"
    elif fits and c == 0x44 and count == 2:
        text += f" {8 * a[0]} to {8 * a[1] + 7}"
    elif fits and c == 0x45:
        text += f" {a[0] | a[1] << 8} to {a[2] | a[3] << 8}"
    elif fits and c == 0x4E and count == 1:
        text += f" {8 * a[0]}"
    elif fits and c == 0x4F:
        text += f" {a[0] | a[1] << 8}"
    elif name == "PIXELS":
        text += f", {count} bytes"
    elif a:
        text += f" {_hex(a)}"
    return fits, {"command": name, "text": text, **({"count": count} if name == "PIXELS" else {})}


def _told(runs: list[oled.Run], kind) -> tuple[int, int, int, int, set, list[dict]]:
    """The commands known and not, the different ones that take bytes, the pixels' bytes, all the codes and what is
    said, of a display whose commands are a byte and what they take comes as data."""
    known = unknown = pixels = 0
    codes, sure, out, state = set(), set(), [], {}
    sent: list[tuple] = []           # (each command: its byte, start and end, what it takes: the first bytes, how many)
    for r in runs:
        if r.data:
            if sent:
                c, s, _, a, n = sent[-1]
                a = a + r.values[:max(0, SHOWN + 1 - len(a))]
                sent[-1] = (c, s, r.end(len(r.values) - 1), a, n + len(r.values))
            continue
        sent += [(x, r.start(i), r.end(i), [], 0) for i, x in enumerate(r.values)]
    for c, s, e, a, n in sent:
        fits, m = kind(c, a, n, state)
        codes.add(c)
        if fits:
            known += 1
            if n and m["command"] not in ("PIXELS", "READ"):
                sure.add(c)
        elif fits is False:
            unknown += 1
            m["known"] = False
        if m["command"] == "PIXELS":
            pixels += n
        out.append({"s": s, "e": e, **m})
    return known, unknown, len(sure), pixels, codes, out


def said(runs: list[oled.Run]) -> tuple[str, str, dict, list[dict]] | None:
    """(name, level, evidence, messages) of what is sent, where it works one of these displays."""
    best = None
    for kind in (_mipi, _epaper):
        known, unknown, sure, pixels, codes, out = _told(runs, kind)
        if known < COMMANDS or known < KNOWN * (known + unknown) or not (pixels or sure >= SURE):
            continue
        name = "SSD1680" if kind is _epaper else next((n for n, own in CHIPS if codes & own), "MIPI display")
        if best is None or (sure, known) > best[0]:
            best = (sure, known), (name, "identified" if sure >= SURE else "consistent",
                                   {"known_commands": known, "unknown_commands": unknown, "pixel_bytes": pixels}, out)
    small = oled.said(runs)
    if small is not None and (best is None or best[1][1] != "identified"):
        return small
    return best[1] if best else None


def _of(transfers: list[dict], sent: str, dc: str, t: np.ndarray, word: int) -> list[oled.Run] | None:
    """The runs of a line's bytes (`sent`) that another (`dc`) tells apart, all along each byte; None: it does not.
    t: the sampling edges' ticks, `word` of them a byte."""
    out = []
    for x in transfers:
        b, d = bytes.fromhex(x.get(sent) or ""), bytes.fromhex(x.get(dc) or "")
        if len(b) != len(d) or set(d) - {0, 0xFF}:
            return None
        k0 = int(np.searchsorted(t, x["s"]))
        if k0 + word * len(b) > len(t):
            return None
        cut = [k for k in range(len(d)) if k == 0 or d[k] != d[k - 1]] + [len(d)]
        for a, z in zip(cut, cut[1:]):
            out.append(oled.Run(d[a] == 0xFF, list(b[a:z]), lambda i, k=k0 + word * a: int(t[k + word * i]),
                                lambda i, k=k0 + word * a: int(t[k + word * i + word - 1])))
    return out if any(r.data for r in out) and not all(r.data for r in out) else None


def read(layers: dict, params: dict) -> tuple[str, str, dict, list[dict]] | None:
    """(name, level, evidence, messages) of an SPI bus's transfers, where they work one of these displays."""
    tr, t = layers.get("transfers") or [], (layers.get("bits") or {}).get("t")
    if not tr or t is None:
        return None
    t = np.asarray(t, np.int64)
    if params.get("dc"):                                  # (three wires: export.first_bit_dc)
        lines, tells, word = [k for k in tr[0] if k not in ("s", "e", "dc")], ["dc"], 9
    elif params.get("word_bits", 8) == 8 and params.get("bit_order", "msb") == "msb":
        lines = tells = [k for k in tr[0] if k not in ("s", "e")]
        word = 8
    else:
        return None
    for dc in tells:
        for sent in lines:
            if sent == dc or (runs := _of(tr, sent, dc, t, word)) is None or (got := said(runs)) is None:
                continue
            name, level, ev, out = got
            own = {} if params.get("dc") else {"dc_pin": dc}
            return name, level, {**ev, "command_pin": sent, **own}, out
    return None
