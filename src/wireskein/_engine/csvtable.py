"""A table of numbers read as lines (docs/interface.md §2): what oscilloscopes save as CSV, and a table made by hand.
No maker's format in particular; what they have in common, whatever words stand before the numbers:

- a column of times first, then a column a channel; or the samples' numbers first with `Start` and `Increment` in the
  head; or no times at all with the time between samples in the head (`tInc = 1e-9`, `Sample Interval`, `XInc`);
- fields apart by commas, by semicolons or tabs (then a comma may be the decimal point); fields of words beside the
  numbers' own columns (the numbers begin where the last line's first field that is not empty is);
- the line of names and one of units (`Second,Volt`, `(ms),(mV)`) right before the numbers, or units in the names
  (`Time (us)`, `CH1(V)`); without names CH1, CH2, ...; without units seconds and volts; millivolts are made volts.

Times evenly apart to the last digit they are written with are samples at one rate, the roundest that fits (a tick a
sample); other times are read to the nanosecond, a row where something changes. The Rust wireskein-io's `table` reads
the same."""

from __future__ import annotations

import math
import re
from fractions import Fraction

HEAD = 4096                                     # bytes looked at to tell such a table
NUMBER = re.compile(r"[+-]?(?:[0-9]+\.?[0-9]*|\.[0-9]+)(?:[eE][+-]?[0-9]+)?")
T_INC = re.compile(r"tInc\s*=\s*([-+0-9.eE]+)")
UNITS = {"v": ("V", 1.0), "volt": ("V", 1.0), "volts": ("V", 1.0), "mv": ("V", 1e-3), "millivolt": ("V", 1e-3),
         "millivolts": ("V", 1e-3), "a": ("A", 1.0), "amp": ("A", 1.0), "amps": ("A", 1.0), "ampere": ("A", 1.0),
         "amperes": ("A", 1.0), "ma": ("A", 1e-3)}
SECONDS = {"s": 1.0, "sec": 1.0, "second": 1.0, "seconds": 1.0, "ms": 1e-3, "millisecond": 1e-3, "milliseconds": 1e-3,
           "us": 1e-6, "\u00b5s": 1e-6, "\u03bcs": 1e-6, "microsecond": 1e-6, "microseconds": 1e-6, "ns": 1e-9,
           "nanosecond": 1e-9, "nanoseconds": 1e-9, "ps": 1e-12, "picosecond": 1e-12, "picoseconds": 1e-12}
INTERVALS = ("sample interval", "xinc", "x inc", "x increment", "xincrement")


def _number(s: str) -> float | None:
    v = float(s) if NUMBER.fullmatch(s) else None
    return v if v is not None and math.isfinite(v) else None


def _split(line: str, d: str) -> list[str]:
    """A line's fields without the empty ones at its end; a decimal comma made a point."""
    out = [f.strip().strip('"').strip() for f in line.split(d)]
    while out and not out[-1]:
        out.pop()
    if d != ",":
        out = [p if NUMBER.fullmatch(p := f.replace(",", ".")) else f for f in out]
    return out


def _bare(s: str) -> str:
    return s.strip("()[] \t").lower()


def _apart(name: str) -> tuple[str, str]:
    """A name and the unit in brackets at its end ("" without one)."""
    m = re.fullmatch(r"(.*?)\s*[(\[]([^()\[\]]*)[)\]]", name)
    return (m[1], m[2].strip()) if m else (name, "")


class Table:
    """The numbers' rows (`rows`: (line number, fields)) and what the lines before them say."""

    def __init__(self, lines: list[tuple[int, str]], d: str):
        rows = [(at, _split(x, d)) for at, x in lines]
        last = rows[-1][1]
        skip = next((k for k, f in enumerate(last) if f), 0)      # (words beside the numbers of the first rows)
        cut = [(at, r[skip:]) for at, r in rows]

        def numbers(r):
            return bool(r) and bool(r[0]) and all(not f or _number(f) is not None for f in r)

        first = next((k for k in range(len(cut) - 1) if numbers(cut[k][1]) and numbers(cut[k + 1][1])
                      and len(cut[k][1]) == len(cut[k + 1][1])), None)
        self.rows = [] if first is None else cut[first:]
        self.n = n = len(self.rows[0][1]) if self.rows else 0
        self.names, self.units, self.step = [], [], None
        if not n:
            return
        before = [r for _, r in cut[:first]]
        # the units' line and the names'
        k = len(before) - 1
        if k >= 1 and any(before[k][1:n]) and all(not f or _bare(f) in UNITS for f in before[k][1:n]):
            self.units, k = before[k], k - 1
        if k >= 0 and len(before[k]) >= max(n, 2) and any(_number(f) is None for f in before[k][:n]):
            self.names = before[k]
        # the time between samples, where the head has it
        said = [r for _, r in rows[:first + (20 if skip else 0)]]
        for j, f in enumerate(self.names):
            if f.lower() == "increment" and j >= n and j < len(self.units):
                self.step = _number(self.units[j])
        self.counted = self.step is not None                      # (the first column: the samples' numbers)
        self.timed = True
        if self.step is None:
            m = next((m for at, x in lines[:first] if (m := T_INC.search(x))), None)
            if m:
                self.step = _number(m[1])
                self.timed = bool(self.names) and self.names[0].lower().startswith(("time", "x", "second"))
        if self.step is None:
            for r in said:
                if r and r[0].rstrip(":").strip().lower() in INTERVALS:
                    of = (_number(f.rsplit(":", 1)[-1].strip()) for f in r[1:])
                    self.step = next((v for v in of if v is not None), None)
                    self.timed = n > 1
                    break
        if self.step is not None and not self.step > 0:
            self.step = None
        if not self.names and skip and n == 2:
            src = next((r[1] for r in said if len(r) > 1 and r[0].lower() == "source"), "")
            self.names = ["", src] if src else []

    def start(self) -> float:
        """The first row's time in seconds, 0 where the file has none."""
        first = _number(self.rows[0][1][0]) or 0.0
        if self.step is not None and self.counted:
            j = next((j for j, n in enumerate(self.names) if n.lower() == "start"), None)
            at = _number(self.units[j]) if j is not None and j < len(self.units) else None
            return (at or 0.0) + first * self.step
        return first * self.seconds() if self.timed else 0.0

    def levels_first(self) -> bool:
        """Whether what would be the times are a line's 0s and 1s: nothing says they are times (a name, a time between
        samples), and there is no other number among them."""
        if self.step is not None or self.names and self.names[0].lower().startswith(("time", "x", "second")):
            return False
        if any(_bare(s) in SECONDS for s in (*self.units[:1], *(_apart(self.names[0]) if self.names else ()))):
            return False
        return all(_number(r[0]) in (0.0, 1.0) for _, r in self.rows if r)

    def ok(self) -> bool:
        if self.n and self.timed and self.levels_first():
            return False
        return self.n >= 2 or self.n == 1 and self.step is not None and not self.timed

    def column(self, j: int) -> tuple[str, str, float]:
        """A value column's name, unit and what its values are times to be in it."""
        name, unit = _apart(self.names[j]) if j < len(self.names) else ("", "")
        if j < len(self.units) and self.units[j]:
            unit = _bare(self.units[j])
        if re.fullmatch(r"CH[0-9]+V", name):
            name = name[:-1]
        if not name:
            name = f"CH{j + (not self.timed)}"
        elif name.isascii() and name.isdigit():
            name = "CH" + name
        of, by = UNITS.get(unit.lower(), (unit or "V", 1.0))
        return name, of, by

    def seconds(self) -> float:
        """The unit of the times."""
        for s in (self.units[0] if self.units else "", *reversed(_apart(self.names[0]) if self.names else ())):
            if _bare(s) in SECONDS:
                return SECONDS[_bare(s)]
        return 1.0


def _table(text: str, whole: bool) -> Table | None:
    lines = [(k + 1, x.rstrip("\r")) for k, x in enumerate(text.split("\n"))]
    if not whole:
        lines = lines[:-1]                                         # (cut in the middle)
    lines = [(k, x) for k, x in lines if x.strip()]
    if len(lines) < 2:
        return None
    found = [t for d in "\t;," if (t := Table(lines, d)).ok()]
    return next((t for t in found if t.n >= 2), found[0] if found else None)


def looks_like(head: bytes) -> bool:
    """Whether a file's first bytes (HEAD of them) are such a table's."""
    b = head[:HEAD]
    if any(c < 32 and c not in b"\t\r\n" for c in b):
        return False
    t = _table(b.decode("utf-8", "replace").removeprefix("\ufeff"), len(b) < HEAD)
    if t is None:
        return False
    if not t.timed:
        return True
    at = [_number(r[0]) for _, r in t.rows if r and _number(r[0]) is not None]
    return all(a <= b for a, b in zip(at, at[1:])) and at[0] < at[-1]


def _quanta(texts: list[str]) -> list[float]:
    """The worth of the last digit each time is written with: of those with an exponent each its own, of the others
    the finest (zeros at the end may be left out)."""
    out, plain = [], None
    for s in texts:
        m, _, e = s.lower().partition("e")
        q = int(e or 0) - len(m.partition(".")[2])
        out.append((bool(e), q))
        if not e:
            plain = q if plain is None else min(plain, q)
    return [10.0 ** (q if own else plain) for own, q in out]


def _round_rate(rate: float, off: float) -> Fraction:
    """The roundest rate within `off` of `rate` (a share of it): of the fewest digits, itself or its period."""
    for k in range(12):
        for x, up in ((rate, False), (1 / rate, True)):
            s = f"{x:.{k}e}"
            if abs(float(s) / x - 1) <= off:
                m, e = s.split("e")
                f = Fraction(int(m.replace(".", ""))) * Fraction(10) ** (int(e) - k)
                f = 1 / f if up else f
                if f.numerator < 2**63 and f.denominator < 2**63:
                    return f
    return Fraction(max(math.floor(rate * 1000 + 0.5), 1), 1000)


def read(text: str):
    """(names, units, columns of text, the rows' ticks from 0, ticks a second, line numbers, the first row's time in
    seconds) of such a table; None: not one."""
    t = _table(text, True)
    if t is None:
        return None
    for at, r in t.rows:
        if len(r) != t.n:
            raise ValueError(f"line {at}: {len(r)} fields, the first numbers' line has {t.n}")
        for f in r:
            if f and _number(f) is None:
                raise ValueError(f"line {at}: {f} is no number")
        if not r[0]:
            raise ValueError(f"line {at}: its first field is empty")
    n = len(t.rows)
    if not t.timed:
        ticks, hz = list(range(n)), _round_rate(1 / t.step, 1e-9)
    else:
        texts = [r[0] for _, r in t.rows]
        unit = t.step if t.counted else t.seconds()
        x = [float(s) for s in texts]
        for i in range(1, n):
            if x[i] < x[i - 1]:
                raise ValueError(f"line {t.rows[i][0]}: time {texts[i]} before the row before's")
        span = x[-1] - x[0]
        if not span > 0:
            raise ValueError("its times do not go forward: no tick rate")
        q = _quanta(texts)
        dt, ends = span / (n - 1), max(q[0], q[-1])
        if all(abs(x[i] - x[0] - i * dt) <= q[i] + ends + 1e-9 * span for i in range(n)):
            ticks, off = list(range(n)), 1e-9 + (0.0 if t.counted else 2 * ends / span)
            rate = 1 / (dt * unit)
            if t.step is not None and not t.counted and abs(t.step * rate - 1) <= off + 1e-6:
                rate, off = 1 / t.step, 1e-9
            hz = _round_rate(rate, off)
        else:
            ns = [math.floor((v - x[0]) * unit * 1e9 + 0.5) for v in x]
            for i in range(1, n):
                if ns[i] <= ns[i - 1]:
                    raise ValueError(f"line {t.rows[i][0]}: its time is the row before's to the nanosecond")
            g = 0
            for v in ns:
                g = math.gcd(g, v)
            ticks, hz = [v // g for v in ns], Fraction(1_000_000_000, g)
    names, units, cols = [], [], []
    for j in range(int(t.timed), t.n):
        name, unit, by = t.column(j)
        col = [r[j] for _, r in t.rows]
        if by != 1.0:
            col = [repr(float(c) * by) if c else c for c in col]
        names.append(name)
        units.append(unit)
        cols.append(col)
    return names, units, cols, ticks, hz, [at for at, _ in t.rows], t.start()
