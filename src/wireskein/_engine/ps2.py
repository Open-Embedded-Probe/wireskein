"""PS/2 (the Rust core's ps2.rs): CLK and DATA idling high, CLK in bursts at 10-16.7 kHz, a byte a burst: a start 0, 8
data bits LSB first, odd parity, a stop 1. The device drives the clock both ways: its own byte is read at CLK's falls,
the host's at its rises, where the device answers with a 0 after the stop. The host asks for that by holding CLK low,
and holds the device off so too. What the bytes say: a keyboard's keys, a mouse's movements, the host's commands."""
from __future__ import annotations

import numpy as np

from .kernels import deglitch
from .stack import Node, Stream

MIN_HZ, MAX_HZ = 5e3, 30e3
EVIDENCE_BITS = 8.0
HELD = 1.7          # CLK low this many of its half periods: the host holds it (100 us and more; the clock's 50 at most)

KEYS = {
    0x1C: "A", 0x32: "B", 0x21: "C", 0x23: "D", 0x24: "E", 0x2B: "F", 0x34: "G", 0x33: "H", 0x43: "I", 0x3B: "J",
    0x42: "K", 0x4B: "L", 0x3A: "M", 0x31: "N", 0x44: "O", 0x4D: "P", 0x15: "Q", 0x2D: "R", 0x1B: "S", 0x2C: "T",
    0x3C: "U", 0x2A: "V", 0x1D: "W", 0x22: "X", 0x35: "Y", 0x1A: "Z", 0x45: "0", 0x16: "1", 0x1E: "2", 0x26: "3",
    0x25: "4", 0x2E: "5", 0x36: "6", 0x3D: "7", 0x3E: "8", 0x46: "9", 0x0E: "`", 0x4E: "-", 0x55: "=", 0x5D: "\\",
    0x54: "[", 0x5B: "]", 0x4C: ";", 0x52: "'", 0x41: ",", 0x49: ".", 0x4A: "/", 0x61: "ISO \\", 0x66: "Backspace",
    0x29: "Space", 0x0D: "Tab", 0x58: "Caps Lock", 0x12: "Left Shift", 0x14: "Left Ctrl", 0x11: "Left Alt",
    0x59: "Right Shift", 0x5A: "Enter", 0x76: "Esc", 0x05: "F1", 0x06: "F2", 0x04: "F3", 0x0C: "F4", 0x03: "F5",
    0x0B: "F6", 0x83: "F7", 0x0A: "F8", 0x01: "F9", 0x09: "F10", 0x78: "F11", 0x07: "F12", 0x7E: "Scroll Lock",
    0x77: "Num Lock", 0x7C: "KP *", 0x7B: "KP -", 0x79: "KP +", 0x71: "KP .", 0x70: "KP 0", 0x69: "KP 1", 0x72: "KP 2",
    0x7A: "KP 3", 0x6B: "KP 4", 0x73: "KP 5", 0x74: "KP 6", 0x6C: "KP 7", 0x75: "KP 8", 0x7D: "KP 9", 0x84: "SysRq",
    0x13: "Kana", 0x64: "Henkan", 0x67: "Muhenkan", 0x6A: "Yen", 0x51: "Ro"}
KEYS_E0 = {
    0x11: "Right Alt", 0x14: "Right Ctrl", 0x1F: "Left Win", 0x27: "Right Win", 0x2F: "Menu", 0x4A: "KP /",
    0x5A: "KP Enter", 0x69: "End", 0x6B: "Left", 0x6C: "Home", 0x70: "Insert", 0x71: "Delete", 0x72: "Down",
    0x74: "Right", 0x75: "Up", 0x7A: "Page Down", 0x7D: "Page Up", 0x12: "(shift)", 0x59: "(shift)",
    0x7C: "Print Screen", 0x7E: "Break", 0x34: "Play", 0x15: "Previous track", 0x4D: "Next track", 0x3B: "Stop",
    0x23: "Mute", 0x32: "Volume up", 0x21: "Volume down", 0x37: "Power", 0x3F: "Sleep", 0x5E: "Wake"}
PAUSE = [0xE1, 0x14, 0x77, 0xE1, 0xF0, 0x14, 0xF0, 0x77]
COMMANDS = {0xFF: "reset", 0xFE: "resend", 0xF6: "set defaults", 0xF5: "disable", 0xF4: "enable", 0xF3: "set rate",
            0xF2: "identify", 0xF0: "scan code set", 0xEE: "echo", 0xED: "set LEDs", 0xEB: "read data",
            0xEA: "stream mode", 0xE9: "status request", 0xE8: "set resolution", 0xE7: "scaling 2:1",
            0xE6: "scaling 1:1"}
REPLIES = {0xFA: "ACK", 0xFE: "resend", 0xFC: "error", 0xEE: "echo"}


def _argument(command: int, v: int) -> str | None:
    """What goes with a command, as it is said; None: the command takes nothing."""
    if command == 0xED:
        on = [n for k, n in ((1, "Num"), (2, "Caps"), (0, "Scroll")) if v >> k & 1]
        return "LEDs: " + (", ".join(on) if on else "off")
    if command == 0xF0:
        return f"set {v}" if v else "which set?"
    if command == 0xE8 and v < 4:
        return f"{1 << v} counts/mm"
    return f"rate {v}" if command == 0xF3 else None


def _keys(b: list[int]) -> dict[int, str] | None:
    """A keyboard's bytes as its keys (scan code set 2): place of each key's last byte -> its words. None: no
    keyboard's (a code that is no key's, or no key let go)."""
    out, i, released = {}, 0, 0
    while i < len(b):
        if b[i] == 0xAA:
            out[i], i = "self-test passed", i + 1
            continue
        if b[i:i + 8] == PAUSE:
            out[i + 7], i = "Pause", i + 8
            continue
        k = i
        table = KEYS_E0 if b[k] == 0xE0 else KEYS
        k += b[k] == 0xE0
        up = k < len(b) and b[k] == 0xF0
        k += up
        if k >= len(b):
            break                                   # (cut by the recording's end)
        if b[k] not in table:
            return None
        out[k] = table[b[k]] + (" released" if up else "")
        released += up
        i = k + 1
    return out if released else None


def _moves(b: list[int], wheel: bool | None) -> dict[int, str] | None:
    """A mouse's bytes as its packets of three (four with a wheel): the last byte's place -> its words. None: no
    mouse's (every packet's first byte has its bit 3 set, and no movement over the most)."""
    for size in (3, 4) if wheel is None else (4,) if wheel else (3,):
        for at in range(size):
            firsts = b[at::size]
            whole = (len(b) - at) // size
            if whole < (3 if wheel is None else 1) + (at > 0) or any(x & 0xC8 != 0x08 for x in firsts):
                continue
            if size == 4 and any(x not in (0, 1, 2, 3, 0xFD, 0xFE, 0xFF) for x in b[at + 3::4]):
                continue
            out = {}
            for i in range(at, at + whole * size, size):
                f = b[i]
                said = [n for k, n in ((0, "left"), (1, "right"), (2, "middle")) if f >> k & 1]
                x, y = b[i + 1] - (f >> 4 & 1) * 256, b[i + 2] - (f >> 5 & 1) * 256
                z = (b[i + 3] ^ 0x80) - 0x80 if size == 4 else 0
                said += [f"{n} {v:+d}" for n, v in (("x", x), ("y", y), ("wheel", z)) if v]
                out[i + size - 1] = ", ".join(said) or "no button"
            return out
    return None


def said(rows: list[dict]) -> None:
    """What a PS/2 bus's bytes say, as each one's `text` (the last byte of what takes several)."""
    stream, command, last, wait, keyboard, wheel = [], None, None, 0, False, None
    for r in rows:
        v = r["data"]
        if not r["ok"]:
            command, wait = None, 0
            continue
        if r.get("host"):
            words = _argument(command, v) if command is not None else None
            command = None if words is not None else v
            if words or v in COMMANDS:
                r["text"] = words or COMMANDS[v]
            keyboard |= command == 0xED
            last, wait = command, 1
        elif wait == 1:
            wait = 0
            if v not in REPLIES:
                stream.append(r)
                continue
            r["text"] = REPLIES[v]
            if v == 0xFA:
                wait = {0xFF: 2, 0xF2: 3, 0xE9: 6}.get(last, 0)
            else:
                command = None
        elif wait == 2:                             # a reset's outcome, and a mouse's number after it
            r["text"] = {0xAA: "self-test passed", 0xFC: "self-test failed"}.get(v) or f"{v:02x}"
            wait = 5 if v == 0xAA else 0
        elif wait in (3, 5):                        # what it is
            if wait == 3 and v == 0xAB:
                keyboard, wait = True, 4
                continue
            wait = 0
            if v in (0, 3, 4):
                r["text"], wheel = "mouse with a wheel" if v else "mouse", v != 0
            else:
                stream.append(r)
        elif wait == 4:
            r["text"], wait = "keyboard", 0
        elif wait > 5:                              # a status, three bytes
            wait = wait + 1 if wait < 8 else 0
        else:
            stream.append(r)
    b = [r["data"] for r in stream]
    if not keyboard and b[:2] == [0xAA, 0x00]:      # a mouse plugged in
        stream[0]["text"], stream[1]["text"] = "self-test passed", "mouse"
        stream, b = stream[2:], b[2:]
        wheel = bool(wheel)
    words = _keys(b) if wheel is None else None
    if words is None and not keyboard:
        words = _moves(b, wheel)
    for i, t in (words or {}).items():
        stream[i]["text"] = t


def _frame(dat, falls, rises) -> tuple[dict, int]:
    """A burst's byte and how many of its checks held (of four, five with the host's); its falls and rises."""
    def byte(bits):
        return sum(int(x) << i for i, x in enumerate(bits))
    at = [int(dat.level_at(int(x))) for x in falls]
    ok = [at[0] == 0, at[10] == 1, sum(at[1:10]) & 1 == 1]
    f = {"s": int(falls[0]), "e": int(falls[-1]), "data": byte(at[1:9]), "ok": all(ok)}
    if not all(ok) and len(rises) >= 10:
        up = [int(dat.level_at(int(x))) for x in rises[:10]]
        host = [at[0] == 0, up[9] == 1, sum(up[:9]) & 1 == 1, at[10] == 0]
        if all(host):
            return {**f, "data": byte(up[:8]), "ok": True, "host": True}, 5
    return f, 1 + sum(ok)


def read(clk, dat, rate: float):
    """(frames, bursts, checks held, checks broken) of a clock and its data line; None: no PS/2."""
    e = np.asarray(clk.edges, np.int64)
    if len(e) < 22:
        return None
    half = float(np.median(np.diff(e)))
    if not MIN_HZ <= rate / (2 * half) <= MAX_HZ:
        return None
    k = max(int(0.3 * half), 2)
    from .model import Channel
    e = deglitch(e, k)
    if clk.initial == 0:
        e = e[1:]
    dat = Channel(dat.name, dat.initial, deglitch(np.asarray(dat.edges, np.int64), k))
    m = len(e) // 2
    fall, rise = e[0:2 * m:2], e[1:2 * m:2]         # (its whole low pulses)
    mine = rise - fall <= HELD * half               # (not the host holding it)
    # (a host that takes hold in the stop bit's low, or right at its end: the byte's eleventh clock)
    apart = np.concatenate(([True], (fall[1:] - rise[:-1] > 4 * half) | ~mine[:-1]))
    first = np.maximum.accumulate(np.where(apart, np.arange(m), 0))
    last = ~mine & ~apart & (np.arange(m) - first == 10)
    rise, mine = np.where(last, fall + int(half), rise), mine | last
    fall, rise = fall[mine], rise[mine]
    if not len(fall):
        return None
    cut = np.flatnonzero(fall[1:] - rise[:-1] > 4 * half) + 1
    frames, n, held, broken = [], 0, 0, 0
    for a, z in zip([0, *cut], [*cut, len(fall)]):
        n += 1
        if z - a != 11:
            broken += 1
            continue
        f, good = _frame(dat, fall[a:z], rise[a:z])
        frames.append(f)
        held += good
        broken += 0 if f["ok"] else 4 - good
    return (frames, n, held, broken) if frames and n >= 2 else None


class Ps2Plugin:
    """PS/2 on a clock and a data line, both idling high."""
    name = "ps2"

    def run(self, c, clk: str, dat: str):
        cap = c.cap
        got = read(cap.channel(clk), cap.channel(dat), float(cap.rate))
        if got is None:
            return []
        frames, n, held, broken = got
        data = [f["data"] for f in frames]
        top = max(np.unique(data, return_counts=True)[1]) / len(data)
        degenerate = 1.0 if len(data) < 4 or top <= 0.5 else max(1 - (top - 0.5) / 0.5, 0.05)
        fit = sum(f["ok"] for f in frames) / n
        score = fit * (1 - 0.5 ** (max(held - broken, 0) / EVIDENCE_BITS)) * (0.5 + 0.5 * degenerate)
        said(frames)
        return [Node("ps2", {}, {"clk": clk, "data": dat}, Stream("ps2.frames", frames),
                     {"frames": len(frames), "bursts": n, "degenerate": degenerate}, layer_score=score, total=score)]
