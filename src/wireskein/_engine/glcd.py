"""Small one-colour liquid crystal displays, as the Rust core's glcd.rs: the 84 x 48 of old phones (a PCD8544) and the
128 x 64 modules (an ST7565, a UC1701 and their kind). Each command is a byte (a setting's value too), the pixels come
as data (display.py tells the runs)."""
from __future__ import annotations

COMMANDS = 4              # known commands, this many at least
KNOWN = 0.9               # the share of the commands that are known, at least
SURE = 4                  # so many different kinds of settings that the others do not have: it is one of these

SHOWS = {0xA4: ("SHOW", "shows what is drawn"), 0xA5: ("SHOW", "every pixel dark"), 0xA6: ("INVERT", "not inverted"),
         0xA7: ("INVERT", "inverted"), 0xAE: ("DISPLAY", "display off"), 0xAF: ("DISPLAY", "display on"),
         0xA0: ("MIRROR", "left to right"), 0xA1: ("MIRROR", "right to left"), 0xC0: ("MIRROR", "top to bottom"),
         0xC8: ("MIRROR", "bottom to top"), 0xE2: ("RESET", "reset"), 0xE3: ("NOP", "nothing"),
         0xA2: ("SETUP", "bias 1/9"), 0xA3: ("SETUP", "bias 1/7")}
VALUED = {0x81: ("CONTRAST", "contrast"), 0xF8: ("SETUP", "booster"), 0xFA: ("SETUP", "adjustment")}


def _modules(c: int, value: int | None, state: dict) -> tuple[str, str, str | None] | None:
    """What a command of an ST7565 says: (its name, the words, the kind of setting it is where only these have it)."""
    if value is not None:
        name, text = VALUED[c]
        if c == 0x81 and value > 63 or c == 0xF8 and value > 3:
            return None
        return name, f"{text} {value}", {0x81: "contrast", 0xF8: "booster", 0xFA: None}[c]
    if c in SHOWS:
        return *SHOWS[c], {0xE2: "reset", 0xA2: "bias", 0xA3: "bias"}.get(c)
    if c < 0x20:
        return "COLUMN", f"column {'low' if c < 0x10 else 'high'} {c & 15}", None
    if c < 0x28:
        return "SETUP", f"voltage ratio {c & 7}", "ratio"
    if c < 0x30:
        on = [w for b, w in ((4, "booster"), (2, "regulator"), (1, "follower")) if c & b]
        return "POWER", f"power: {', '.join(on) or 'off'}", "power"
    if 0x40 <= c < 0x80:
        return "LINE", f"starts at row {c - 0x40}", None
    if 0xB0 <= c < 0xB9:
        return "PAGE", f"page {c - 0xB0}", None
    return None


def _phone(c: int, value: int | None, state: dict) -> tuple[str, str, str | None] | None:
    """What a command of a PCD8544 says; the second set of them is chosen by a bit of the first."""
    if 0x20 <= c < 0x28:
        state["more"] = more = bool(c & 1)
        text = "settings" if more else "drawing"
        return "SETUP", f"{'sleeps' if c & 4 else 'wakes up'}, {text}" + (", down first" if c & 2 else ""), \
            "settings" if more else "drawing"
    if "more" not in state:
        return None
    if state["more"]:
        if c >= 0x80:
            return "CONTRAST", f"contrast {c & 127}", "contrast"
        if 0x10 <= c < 0x18:
            return "SETUP", f"bias {c & 7}", "bias"
        return ("SETUP", f"temperature curve {c & 3}", "temperature") if 4 <= c < 8 else None
    if c & ~5 == 8:
        return ("SHOW", {8: "blank", 9: "every pixel dark", 12: "shows what is drawn", 13: "inverted"}[c], "show")
    if 0x40 <= c < 0x46:
        return "PAGE", f"page {c & 7}", None
    return ("COLUMN", f"column {c & 127}", None) if 0x80 <= c < 0x80 + 84 else None


def _read(runs: list, tell, valued) -> tuple[int, int, set, int, list[dict]]:
    out: list[dict] = []
    known = unknown = pixels = 0
    sure, state, part = set(), {}, None                     # (part: a command whose value is still to come)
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
            if part is None and x in valued:
                part = r.start(i), x
                continue
            at, c, value = (*part, x) if part else (r.start(i), x, None)
            part = None
            got = tell(c, value, state)
            if got is None:
                unknown += 1
                text = f"0x{c:02x}" + (f" 0x{value:02x}" if value is not None else "")
                out.append({"s": at, "e": r.end(i), "command": f"0x{c:02x}", "known": False, "text": text})
                continue
            known += 1
            if got[2]:
                sure.add(got[2])
            out.append({"s": at, "e": r.end(i), "command": got[0], "text": got[1]})
    return known, unknown, sure, pixels, out


def said(runs: list) -> tuple[str, str, dict, list[dict]] | None:
    """(name, level, evidence, messages) of what is sent, where it surely works one of these displays."""
    for name, tell, valued in (("PCD8544", _phone, ()), ("ST7565 / UC1701", _modules, VALUED)):
        known, unknown, sure, pixels, out = _read(runs, tell, valued)
        if known >= COMMANDS and known >= KNOWN * (known + unknown) and len(sure) >= SURE:
            ev = {"known_commands": known, "unknown_commands": unknown, "pixel_bytes": pixels}
            return name, "identified", ev, out
    return None
