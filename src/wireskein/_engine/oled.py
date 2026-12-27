"""A small OLED display (an SSD1306, an SH1106 and their kind; 128 x 64, 128 x 32), as the Rust core's oled.rs: its
commands, each with what they take, and the pixels it shows. On I2C a control byte tells which come, on SPI a line of
its own (display.py)."""
from __future__ import annotations

COMMANDS = 4              # known commands, this many at least
KNOWN = 0.9               # the share of the commands' bytes that are commands, at least
SURE = 4                  # so many settings given a value that they can have: it is one of these displays
# a setting's bytes after it, and the values the first of them can have
SETTINGS = {0x20: (1, range(3)), 0x21: (2, range(128)), 0x22: (2, range(8)), 0x26: (6, (0,)), 0x27: (6, (0,)),
            0x29: (5, (0,)), 0x2A: (5, (0,)), 0x81: (1, range(256)), 0x8D: (1, (0x10, 0x14)), 0xA3: (2, range(64)),
            0xA8: (1, range(15, 64)), 0xAD: (1, (0x8A, 0x8B)), 0xD3: (1, range(64)), 0xD5: (1, range(256)),
            0xD9: (1, range(256)), 0xDA: (1, (0x02, 0x12, 0x22, 0x32)), 0xDB: (1, range(0x41))}
PLAIN = {0x2E: ("SCROLL", "scrolling off"), 0x2F: ("SCROLL", "scrolling on"), 0xA0: ("MIRROR", "left to right"),
         0xA1: ("MIRROR", "right to left"), 0xA4: ("SHOW", "shows what is drawn"), 0xA5: ("SHOW", "every pixel lit"),
         0xA6: ("INVERT", "not inverted"), 0xA7: ("INVERT", "inverted"), 0xAE: ("DISPLAY", "display off"),
         0xAF: ("DISPLAY", "display on"), 0xC0: ("MIRROR", "top to bottom"), 0xC8: ("MIRROR", "bottom to top"),
         0xE3: ("NOP", "nothing")}


def takes(c: int) -> int:
    """How many bytes a command takes after it."""
    return SETTINGS[c][0] if c in SETTINGS else 0


def fits(c: int, args: list[int]) -> bool:
    return args[0] in SETTINGS[c][1]


def told(c: int, a: list[int]) -> dict | None:
    """What a command and its values say; None: it is none."""
    if c in PLAIN:
        k, text = PLAIN[c]
        return {"command": k, "text": text}
    if c == 0x20:
        return {"command": "ORDER", "text": "drawn " + ("row by row", "column by column", "a page at a time")[a[0] % 3]}
    if c == 0x21:
        return {"command": "COLUMN", "text": f"columns {a[0]} to {a[1]}"}
    if c == 0x22:
        return {"command": "PAGE", "text": f"pages {a[0]} to {a[1]}"}
    if c in (0x26, 0x27, 0x29, 0x2A):
        to = "right" if c in (0x26, 0x29) else "left"
        return {"command": "SCROLL", "text": f"scrolls {to}, pages {a[1]} to {a[3]}"}
    if c == 0x81:
        return {"command": "CONTRAST", "text": f"contrast {a[0]}"}
    if c in (0x8D, 0xAD):
        return {"command": "PUMP", "text": f"charge pump {'on' if a[0] in (0x14, 0x8B) else 'off'}"}
    if c == 0xA8:
        return {"command": "ROWS", "text": f"{a[0] + 1} rows"}
    if c == 0xD3:
        return {"command": "OFFSET", "text": f"moved up {a[0]} rows"}
    if c in (0xA3, 0xD5, 0xD9, 0xDA, 0xDB):
        k = {0xA3: "scroll area", 0xD5: "clock", 0xD9: "precharge", 0xDA: "row wiring", 0xDB: "row level"}[c]
        return {"command": "SETUP", "text": f"{k} {' '.join(f'0x{x:02x}' for x in a)}"}
    if c < 0x20:
        return {"command": "COLUMN", "text": f"column {'low' if c < 0x10 else 'high'} {c & 15}"}
    if 0x40 <= c < 0x80:
        return {"command": "LINE", "text": f"starts at row {c - 0x40}"}
    if 0xB0 <= c < 0xB8:
        return {"command": "PAGE", "text": f"page {c - 0xB0}"}
    if 0x30 <= c < 0x34:
        return {"command": "SETUP", "text": f"pump voltage {c - 0x30}"}
    return None


class Run:
    """Bytes sent one after another as commands, or as the pixels shown (`data`), and where each begins and ends."""

    def __init__(self, data: bool, values: list[int], start, end):
        self.data, self.values, self.start, self.end = data, values, start, end


def _runs(txs: list[dict]) -> list[Run] | None:
    """What an address is written, behind control bytes; None: there is none, no such display."""
    out = []
    for t in txs:
        if t.get("rw") != "write" or not t.get("addr_ack"):
            continue
        b, k = [int(x) for x in t["bytes"]], 0
        s, e = t.get("start", t.get("s")), t.get("end", t.get("e"))

        def of(i: int, n: int = len(b), s=s, e=e):
            """Where its byte i starts, of bytes as long as each other after the address (the first: the whole)."""
            return s if i == 0 or s is None or e is None else s + (e - s) * (i + 1) // (n + 1)

        def to(i: int, n: int = len(b), e=e, of=of):
            return e if i == n or e is None else of(i) - 1
        while k < len(b):
            if b[k] & 0x3F:
                return None
            data, one = bool(b[k] & 0x40), b[k] & 0x80
            run, k0 = b[k + 1:k + 2] if one else b[k + 1:], k
            if run:
                # (the first with its control byte)
                out.append(Run(data, run, lambda i, k0=k0, of=of: of(k0 + 1 + i if i else k0),
                               lambda i, k0=k0, to=to: to(k0 + 2 + i)))
            k += 1 + len(run)
    return out


def read(txs: list[dict]) -> tuple[str, str, dict, list[dict]] | None:
    """(name, level, evidence, messages) of one address's transactions, where they work such a display."""
    runs = _runs(txs)
    return said(runs) if runs else None


def said(runs: list[Run]) -> tuple[str, str, dict, list[dict]] | None:
    """(name, level, evidence, messages) of what is sent, where it works such a display."""
    out: list[dict] = []
    known = unknown = sure = pixels = 0
    codes, part = set(), None                   # (a command whose values are still to come: its start, code, values)
    for r in runs:
        if r.data:
            part, pixels = None, pixels + len(r.values)
            if not out or out[-1]["command"] != "PIXELS":
                out.append({"s": r.start(0), "e": 0, "command": "PIXELS", "count": 0})
            last = out[-1]
            last.update(e=r.end(len(r.values) - 1), count=last["count"] + len(r.values))
            last["text"] = f"pixels, {last['count']} bytes"
            continue
        for i, x in enumerate(r.values):
            if part is None:
                part = (r.start(i), x, [])
            else:
                part[2].append(x)
            at, c, a = part
            if len(a) < takes(c):
                continue
            part = None
            m = told(c, a)
            if m is None or a and not fits(c, a):
                unknown += 1
                out.append({"s": at, "e": r.end(i), "command": f"0x{c:02x}", "known": False,
                            "text": " ".join(f"0x{v:02x}" for v in [c, *a])})
                continue
            known += 1
            sure += bool(a) and c not in codes and len(SETTINGS[c][1]) < 128
            codes.add(c)
            out.append({"s": at, "e": r.end(i), **m})
    if known < COMMANDS or known < KNOWN * (known + unknown) or not (pixels or sure >= SURE):
        return None
    if sure < SURE and "PAGE" not in {m["command"] for m in out}:
        return None                              # (any small number is a column's)
    name = "SSD1306" if codes & {0x8D, 0x21, 0x22} else "SH1106" if 0xAD in codes else "SSD1306 / SH1106"
    ev = {"known_commands": known, "unknown_commands": unknown, "pixel_bytes": pixels}
    return name, "identified" if sure >= SURE else "consistent", ev, out
