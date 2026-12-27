"""What the messages on a UART say: Modbus RTU's requests and answers (`modbus`), a GPS's sentences (`nmea`), MIDI
(`midi`). Each message with its first and last tick and in words (crates/wireskein-core/src/serial.rs)."""

from __future__ import annotations

# ---------------- Modbus RTU ----------------

READS = {1: "coils", 2: "discrete inputs", 3: "holding registers", 4: "input registers"}
OTHERS = {7: "read exception status", 8: "diagnostics", 11: "read event counter", 12: "read event log",
          17: "report server ID", 20: "read file record", 21: "write file record", 24: "read FIFO queue",
          43: "read device identification"}
ERRORS = {1: "illegal function", 2: "illegal data address", 3: "illegal data value", 4: "device failure",
          5: "acknowledge", 6: "device busy", 8: "memory parity error", 10: "gateway path unavailable",
          11: "gateway target does not answer"}
MOST = 16                       # values written in a message's words at most


def _w(p: bytes, at: int) -> int:
    return p[at] << 8 | p[at + 1]


def _span(what: str, first: int, n: int) -> str:
    return f"{what[:-1]} {first}" if n == 1 else f"{what} {first} to {first + n - 1}"


def _list(v: list[int]) -> str:
    return ", ".join(map(str, v[:MOST])) + (", ..." if len(v) > MOST else "")


def _words(b: bytes) -> list[int]:
    return [_w(b, i) for i in range(0, len(b) - 1, 2)]


def _bits(b: bytes, n: int) -> list[int]:
    return [b[i // 8] >> i % 8 & 1 for i in range(n)]


def _shape(f: int, p: bytes) -> tuple[bool, bool]:
    """Whether a function's bytes have the shape of a request, and of an answer."""
    n = len(p)
    if f in (1, 2, 3, 4):
        most = 2000 if f < 3 else 125
        return n == 4 and 1 <= _w(p, 2) <= most, n >= 2 and n == 1 + p[0] and (f < 3 or p[0] % 2 == 0)
    if f in (5, 6):
        return n == 4, n == 4
    if f in (15, 16):
        return n >= 6 and n == 5 + p[4] and p[4] == ((_w(p, 2) + 7) // 8 if f == 15 else 2 * _w(p, 2)), n == 4
    if f == 22:
        return n == 6, n == 6
    if f == 23:
        return n >= 11 and n == 9 + p[8] and p[8] == 2 * _w(p, 6), n >= 3 and n == 1 + p[0] and p[0] % 2 == 0
    return False, False


def _wanted(f: int, p: bytes) -> int:
    """The bytes a read's answer has."""
    return (_w(p, 2) + 7) // 8 if f < 3 else 2 * _w(p, 2)


def _request(f: int, p: bytes) -> str:
    a = _w(p, 0)
    if f in READS:
        return f"read {_span(READS[f], a, _w(p, 2))}"
    if f == 5:
        return f"write coil {a} {'on' if p[2] else 'off'}"
    if f == 6:
        return f"write register {a} = {_w(p, 2)}"
    if f == 15:
        return f"write {_span('coils', a, _w(p, 2))} = {_list(_bits(p[5:], _w(p, 2)))}"
    if f == 16:
        return f"write {_span('registers', a, _w(p, 2))} = {_list(_words(p[5:]))}"
    if f == 22:
        return f"mask register {a}: and 0x{_w(p, 2):04x}, or 0x{_w(p, 4):04x}"
    return (f"read {_span('registers', a, _w(p, 2))}, write {_span('registers', _w(p, 4), _w(p, 6))} = "
            f"{_list(_words(p[9:]))}")


def _answer(f: int, p: bytes, asked: bytes | None) -> str:
    if f in READS or f == 23:
        what = READS.get(f, "registers")
        fits = asked is not None and _wanted(f, asked) == p[0]
        v = _bits(p[1:], _w(asked, 2) if fits else 8 * p[0]) if f < 3 else _words(p[1:])
        return f"{_span(what, _w(asked, 0), _w(asked, 2)) if fits else what} = {_list(v)}"
    a = _w(p, 0)
    if f == 22:
        return f"register {a} masked"
    what = "coils" if f in (5, 15) else "registers"
    return f"{_span(what, a, _w(p, 2) if f > 6 else 1)} written"


def _refused(b: bytes) -> bool:
    return b[1] & 0x80 != 0 and len(b) == 5


def modbus(ms: list[tuple[int, int, bytes]]) -> list[dict]:
    """Messages (first tick, last tick, bytes with their CRC) in words. A request and an answer may look alike (a write
    of one register is answered by itself): what else the line carries tells, else the one after a request is its
    answer."""
    shapes = [_shape(b[1], b[2:-2]) if not _refused(b) else (False, True) for _, _, b in ms]
    asks, answers = (True, False) in shapes, (False, True) in shapes
    out, asked = [], None                       # (asked: the last request, while it is not answered)
    for (s, e, b), (req, ans) in zip(ms, shapes):
        unit, f, p = b[0], b[1], b[2:-2]
        it = {"s": s, "e": e, "unit": unit, "function": f & 0x7F}
        mine = asked[2] if asked and asked[:2] == (unit, f & 0x7F) else None
        if _refused(b):
            code = p[0]
            it |= {"kind": "answer", "error": code}
            said = f"error {code}" + (f", {ERRORS[code]}" if code in ERRORS else "")
        elif req or ans:
            if req and ans:
                ans = (mine is not None and _wanted(f, mine) == p[0] if f < 3 else mine == p if asks == answers
                       else answers)
            it["kind"] = "answer" if ans else "request"
            said = _answer(f, p, mine) if ans else _request(f, p)
        else:
            ans = False
            said = OTHERS.get(f, f"function {f}") + (f": {p.hex(' ')}" if p else "")
        asked = None if ans or _refused(b) else (unit, f, p) if req else asked
        out.append(it | {"bytes": b.hex(), "text": f"unit {unit}: {said}"})
    return out


# ---------------- NMEA 0183 ----------------

def _num(x: str) -> float | None:
    return float(x) if x and x.count(".") <= 1 and x.replace(".", "").isdigit() and x.isascii() else None


def _plain(x: str) -> str:
    """A number without the zeros before it."""
    y = x.lstrip("0")
    return y if y[:1].isdigit() else "0" + y if x[:1] == "0" else x


def _clock(x: str) -> str | None:
    return f"{x[:2]}:{x[2:4]}:{x[4:6]}" if len(x) >= 6 and x.isascii() and x[:6].isdigit() else None


def _place(f: list[str]) -> str | None:
    """Latitude and longitude (degrees and minutes run together, 4807.038) in degrees."""
    out = []
    for v, side in ((f[0], f[1]), (f[2], f[3])):
        x = _num(v)
        if x is None or side not in ("N", "S", "E", "W"):
            return None
        whole = int(x / 100)
        out.append(f"{whole + (x - 100 * whole) / 60:.5f} {side}")
    return " ".join(out)


def nmea(body: str) -> str:
    """A sentence in words: where, when, how sure; one not known, as it is."""
    f = body.split(",")
    kind = f[0][2:] if len(f[0]) == 5 else ""
    f += [""] * (15 - len(f))
    if kind == "GGA" and (at := _clock(f[1])):
        where = _place(f[2:6]) if f[6] not in ("", "0") else None
        return f"GGA {at} {where or 'no fix'}, {_plain(f[7]) or 0} satellites" + (f", {_plain(f[9])} m" if where and f[9] else "")
    if kind == "RMC" and (at := _clock(f[1])):
        d = f[9]
        day = f"20{d[4:6]}-{d[2:4]}-{d[:2]} " if len(d) == 6 and d.isascii() and d.isdigit() else ""
        where = _place(f[3:7]) if f[2] == "A" else None
        return f"RMC {day}{at} {where or 'no fix'}" + (f", {_plain(f[7])} knots" if where and f[7] else "")
    if kind == "GSV" and f[3]:
        return f"GSV {f[2]} of {f[1]}, {_plain(f[3])} satellites in view"
    if kind == "GSA" and f[2] in ("1", "2", "3"):
        return "GSA " + {"1": "no fix", "2": "2D fix", "3": "3D fix"}[f[2]]
    if kind == "VTG" and f[7]:
        return f"VTG {_plain(f[7])} km/h"
    return body


# ---------------- MIDI ----------------

MIDI_BAUD, MIDI_OFF = 31250, 0.03
MIDI_LEAST = 0.8                # of the messages, whole ones at least
NOTES = ("C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B")
CONTROLS = {0: "bank", 1: "modulation", 2: "breath", 4: "foot", 5: "portamento time", 6: "data entry", 7: "volume",
            8: "balance", 10: "pan", 11: "expression", 32: "bank, low", 64: "sustain", 65: "portamento",
            66: "sostenuto", 67: "soft pedal", 98: "NRPN, low", 99: "NRPN, high", 100: "RPN, low", 101: "RPN, high",
            120: "all sound off", 121: "reset controllers", 123: "all notes off"}
REAL_TIME = {0xF8: "clock", 0xFA: "start", 0xFB: "continue", 0xFC: "stop", 0xFE: "active sensing", 0xFF: "reset"}
SYSTEM = {0xF1: 1, 0xF2: 2, 0xF3: 1, 0xF6: 0}                # their data bytes


def is_midi(baud) -> bool:
    return baud is not None and abs(float(baud) / MIDI_BAUD - 1) <= MIDI_OFF


def _midi_said(b: bytes) -> str:
    k, d = b[0], b[1:]
    if k == 0xF0:
        return f"system exclusive, {len(d)} bytes" + (f": {d[:MOST].hex(' ')}" if d else "") + (
            " ..." if len(d) > MOST else "")
    if k == 0xF1:
        return f"time code {d[0]:02x}"
    if k == 0xF2:
        return f"song position {d[0] | d[1] << 7}"
    if k == 0xF3:
        return f"song {d[0]}"
    if k == 0xF6:
        return "tune request"
    ch, k, note = f"ch {(k & 15) + 1}", k >> 4, f"{NOTES[d[0] % 12]}{d[0] // 12 - 1}"
    if k == 8 or k == 9 and d[1] == 0:
        return f"{ch} {note} off"
    if k == 9:
        return f"{ch} {note} on, velocity {d[1]}"
    if k == 10:
        return f"{ch} {note} pressure {d[1]}"
    if k == 11:
        return f"{ch} control {d[0]}" + (f" ({CONTROLS[d[0]]})" if d[0] in CONTROLS else "") + f" = {d[1]}"
    if k == 12:
        return f"{ch} program {d[0]}"
    if k == 13:
        return f"{ch} pressure {d[0]}"
    return f"{ch} pitch bend {(d[0] | d[1] << 7) - 8192:+d}"


def midi(v: bytes, st: list[int], cs: float) -> tuple[int, int, list[dict]]:
    """MIDI's messages in a line's bytes (st: their ticks, cs: a character's): how many are whole, what fits none, and
    each in words. A message like the one before may leave its first byte out; a clock may come inside another."""
    out, bad = [], 0
    cur, first, running, seen = b"", 0, 0, False

    def told(s: int, k: int, b: bytes, text: str) -> None:
        ch = {"channel": (b[0] & 15) + 1} if b[0] < 0xF0 else {}
        out.append({"s": s, "e": int(st[k] + cs) - 1, **ch, "bytes": b.hex(), "text": text})
    for k, x in enumerate(v):
        if x >= 0xF8:
            if x in REAL_TIME:
                told(st[k], k, bytes([x]), REAL_TIME[x])
            else:
                bad += 1
            continue
        if x == 0xF7:
            if cur[:1] == b"\xF0":
                told(first, k, cur + b"\xF7", _midi_said(cur))
            else:
                bad += seen
            cur, running = b"", 0
            continue
        if x >= 0x80:
            bad += cur != b""
            seen, first, running = True, st[k], x if x < 0xF0 else 0
            cur = bytes([x])
            if x in (0xF4, 0xF5):
                bad, cur = bad + 1, b""
        elif cur:
            cur += bytes([x])
        elif running:
            cur, first = bytes([running, x]), st[k]
        else:
            bad += seen                                      # (before the first: a message begun before the recording)
            continue
        if not cur or cur[0] == 0xF0:
            continue
        need = SYSTEM[cur[0]] if cur[0] >= 0xF0 else 1 if cur[0] >> 4 in (12, 13) else 2
        if len(cur) == 1 + need:
            told(first, k, cur, _midi_said(cur))
            cur = b""
    out.sort(key=lambda m: m["s"])
    return len(out), bad, out
