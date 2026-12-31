"""A capture's lines as CSV (`wireskein convert IN OUT.csv`, docs/interface.md §2), the same text as the Rust
wireskein-io's `csv::capture_csv`: a row where any logic line changes or an analog line has a sample, `time_s,tick,`
then a column a logic line (0 / 1) and a column an analog line (`name (unit)`, in volts when it converts, else its raw
values with the unit "raw"; its value as `repr(float)`, the latest sample at or before the row, empty before its
first). The first row is at tick 0 with each line's level and value there, the last at the recording's last tick. With `every` (`--every S`): a row every
S seconds (rounded to whole ticks) instead, each line's level and value at the row's tick.

read_csv reads such a CSV back as wireskein-io's `csv::read` does: a capture of one part, its ticks from the first
row's, its tick rate from the time and tick columns, a column of only 0 and 1 a logic line, any other an analog line
(`name (unit)`, its samples evenly spaced on the rows, or on those where it changes). Other tools' CSV of lines too, as wireskein-io reads them
(its `csv` module doc): Logic 2's raw export (`Time [s],...` digital with `X` for no data, `Trigger [s],Time [s],...`
analog in volts; the tick the largest whole number of nanoseconds the rows' times are multiples of) and DSView's (`;`
lines with `; Sample rate: ...`, then `Time(s), ...`; the tick a sample at that rate). Any other table of numbers with
a column of times first, an oscilloscope's say, is `csvtable`'s."""

from __future__ import annotations

import csv
import io
import math
from fractions import Fraction
from pathlib import Path

import numpy as np

from .. import _fileformat as fileformat
from . import csvtable, mathexpr
from .fileio import sound
from .model import AnalogTrace, Capture, Channel

ROWS_MAX = 2_000_000


def _field(s: str) -> str:
    return '"' + s.replace('"', '""') + '"' if any(c in s for c in ',"\n\r') else s


def _head(name: str, unit: str) -> str:
    return f"{name} ({unit})" if unit else name


def sample_ticks(a, n: int, tick_hz) -> np.ndarray:
    """Each sample's tick: the first tick at or after it (t0_ticks + k * tick_hz / rate_hz, exact)."""
    t0, per = Fraction(a.t0_ticks), Fraction(tick_hz) / Fraction(a.rate_hz)
    num0, step, den = t0.numerator * per.denominator, per.numerator * t0.denominator, t0.denominator * per.denominator
    if abs(num0) + n * step < 2**62 and den < 2**62:       # in int64 (else Python's integers)
        return -((-(num0 + np.arange(n, dtype=np.int64) * step)) // den)
    return np.array([-(-(num0 + k * step) // den) for k in range(n)], dtype=np.int64)


def every_ticks(seconds: float, tick_hz) -> int:
    """The ticks of an interval of `seconds` (rounded to whole ticks; refused under one)."""
    t = math.floor(seconds * (tick_hz.numerator / tick_hz.denominator) + 0.5) if math.isfinite(seconds) else 0
    if t < 1:
        raise ValueError(f"--every {seconds!r}: shorter than a tick")
    return int(t)


def shown_of_layout(data: bytes | None) -> dict:
    """The analog lines as a viewer shows them, from a view/layout.json (wireskein-format §5.5): {name: (gain,
    offset, unit or None)} for its analog channels with a `probe` above 0, an `offset` or a `unit` (wireskein-io's
    `csv::shown_of_layout`)."""
    import json
    if not data:
        return {}
    try:
        doc = json.loads(data)
    except ValueError:
        return {}
    if not isinstance(doc, dict) or doc.get("format") != "wireskein-view-layout/1":
        return {}
    lay = doc.get("layout")
    chans = lay.get("channels") if isinstance(lay, dict) else None
    num = lambda v: float(v) if isinstance(v, (int, float)) and not isinstance(v, bool) else None   # noqa: E731
    out = {}
    for c in chans if isinstance(chans, list) else []:
        if not isinstance(c, dict) or not isinstance(c.get("key"), str) or c.get("analog") is not True:
            continue
        g, o, u = num(c.get("probe")), num(c.get("offset")), c.get("unit")
        g = g if g is not None and math.isfinite(g) and g > 0 else None
        o = o if o is not None and math.isfinite(o) else None
        u = u if isinstance(u, str) and u else None
        if g is None and o is None and u is None:
            continue
        if c["key"] not in out:
            out[c["key"]] = (1.0 if g is None else g, 0.0 if o is None else o, u)
    return out


def thresholds_of_layout(data: bytes | None) -> list[tuple[str, str, float, float]]:
    """The digital lines a viewer makes from analog ones by a threshold, from a view/layout.json's `derived`
    (wireskein-format §5.5): [(name, from, low, high)] (those not read left out; wireskein-io's
    `csv::thresholds_of_layout`)."""
    import json
    if not data:
        return []
    try:
        doc = json.loads(data)
    except ValueError:
        return []
    if not isinstance(doc, dict) or doc.get("format") != "wireskein-view-layout/1":
        return []
    lay = doc.get("layout")
    ds = lay.get("derived") if isinstance(lay, dict) else None
    num = lambda v: float(v) if isinstance(v, (int, float)) and not isinstance(v, bool) else None   # noqa: E731
    out: list[tuple[str, str, float, float]] = []
    for d in ds if isinstance(ds, list) else []:
        if not isinstance(d, dict) or not isinstance(d.get("name"), str) or not isinstance(d.get("from"), str):
            continue
        lo, hi = num(d.get("low")), num(d.get("high"))
        if lo is None or hi is None or not (math.isfinite(lo) and math.isfinite(hi)) or not d["name"]:
            continue
        if any(x[0] == d["name"] for x in out):
            continue
        out.append((d["name"], d["from"], min(lo, hi), max(lo, hi)))
    return out


def math_of_layout(data: bytes | None) -> list[tuple[str, str]]:
    """The analog lines a viewer makes by an expression, from a view/layout.json's `math` (wireskein-format §5.5):
    [(name, expr)] in order (those without a name or an expression left out; wireskein-io's
    `csv::math_of_layout`)."""
    import json
    if not data:
        return []
    try:
        doc = json.loads(data)
    except ValueError:
        return []
    if not isinstance(doc, dict) or doc.get("format") != "wireskein-view-layout/1":
        return []
    lay = doc.get("layout")
    ms = lay.get("math") if isinstance(lay, dict) else None
    return [(m["name"], m["expr"]) for m in (ms if isinstance(ms, list) else [])
            if isinstance(m, dict) and isinstance(m.get("name"), str) and isinstance(m.get("expr"), str)
            and m["name"] and m["expr"].strip()]


def threshold_edges(low: float, high: float, vals, ticks, end: int) -> tuple[int, list[int]]:
    """A threshold's line from its analog line's values as shown (`vals`, at `ticks`): its level at tick 0 and its
    changes in (0, end). It starts high when its first sample is above the middle of the two; samples that are not
    numbers leave it as it is; two changes at one tick are none (wireskein-io's `csv::threshold_edges`)."""
    mid = (low + high) / 2
    level, initial, edges = None, 0, []
    for v, t in zip(vals.tolist(), ticks.tolist()):
        if not math.isfinite(v):
            continue
        if level is None:
            level = initial = int(v > mid)
            continue
        if level == 0 and v > high:
            to = 1
        elif level == 1 and v < low:
            to = 0
        else:
            continue
        level = to
        if t <= 0:
            initial = to
            continue
        if t >= end:
            break
        if edges and edges[-1] >= t:
            edges.pop()
        else:
            edges.append(t)
    return initial, edges


def capture_csv(cap: Capture, every: float | None = None) -> str:
    hid = [t.name for t in cap.events if t.hidden]
    if hid:
        raise ValueError(f"a CSV has no form for lines kept as changes whose quanta hide changes: {', '.join(hid)} "
                         f"(keep it as a WireSkein file)")
    b = cap.n_samples
    tick_hz = Fraction(cap.meta.get("tick_hz", cap.rate))
    heads, levels, ev = [], [], []
    for k, ch in enumerate(cap.channels):
        e = np.asarray(ch.edges, dtype=np.int64)
        heads.append(_field(ch.name))
        levels.append(int(ch.initial) ^ (int(np.count_nonzero(e <= 0)) & 1))
        ev.extend((int(t), k, 0.0) for t in e[(e > 0) & (e < b)])
    # the analog lines as the recording's viewer layout shows them (probe, offset, unit); the analog lines it makes
    # from them by an expression after the recording's analog ones, and the digital lines it makes by a threshold
    # after the recording's own (wireskein-io's `csv::capture_csv_view`: one named as a line of the recording or an
    # earlier one, one that does not read or names a line it may not, a threshold from a line that is none, left out)
    layout = (cap.meta.get("extras") or {}).get("view/layout.json")
    shown = shown_of_layout(layout)
    taken = {ch.name for ch in cap.channels} | {a.name for a in cap.analog}
    # each analog line: (name, unit, values as shown, the line timed by, t0 and dt in ticks, dt in seconds)
    cols: list[tuple] = []
    for a in cap.analog:
        v = a.volts()
        unit = a.unit if v is not None else "raw"
        v = (v if v is not None else a.values).astype(np.float64)
        if a.name in shown:
            g, o, u = shown[a.name]
            if g != 1.0:
                v = v * g
            if o != 0.0:
                v = v + o
            unit = u or unit
        rate, t0 = Fraction(a.rate_hz), Fraction(a.t0_ticks)
        cols.append((a.name, unit, v, a, float(t0.numerator) / float(t0.denominator),
                     float(tick_hz.numerator * rate.denominator) / float(tick_hz.denominator * rate.numerator),
                     float(rate.denominator) / float(rate.numerator)))
    n_rec = len(cols)
    for name, text in math_of_layout(layout):
        if name in taken or any(c[0] == name for c in cols[n_rec:]):
            continue
        try:
            e = mathexpr.parse(text)
        except ValueError:
            continue
        by = {c[0]: c for c in cols}
        if any(n not in by for n in e.lines):
            continue
        src = [by[n] for n in e.lines]
        vals = mathexpr.eval_lines(e, [(c[2], c[4], c[5]) for c in src], src[0][6])
        u = mathexpr.unit(e.node, [c[1] for c in src]) or ""
        if name in shown:                            # its own row's probe, offset and unit, as any analog line's
            g, o, su = shown[name]
            if g != 1.0:
                vals = vals * g
            if o != 0.0:
                vals = vals + o
            u = su or u
        cols.append((name, u, vals, src[0][3], src[0][4], src[0][5], src[0][6]))
    made = {}
    ths = [x for x in thresholds_of_layout(layout) if x[0] not in taken and not any(c[0] == x[0] for c in cols)]
    at = {c[0]: k for k, c in enumerate(cols)}           # (in the order of the lines they are made from)
    ths.sort(key=lambda x: at.get(x[1], len(at)))
    for name, frm, lo, hi in ths:
        c = next((c for c in cols if c[0] == frm), None)
        if c is None:
            continue
        made[name] = threshold_edges(lo, hi, c[2], sample_ticks(c[3], len(c[2]), tick_hz), b)
    for name, _, _, _ in ths:
        if name in made:
            initial, edges = made[name]
            k = len(heads)
            heads.append(_field(name))
            levels.append(initial)
            ev.extend((t, k, 0.0) for t in edges)
    nd = len(heads)
    values: list[float | None] = []
    for k, (name, unit, v, a, _, _, _) in enumerate(cols):
        heads.append(_field(_head(name, unit)))
        ticks = sample_ticks(a, len(v), tick_hz)
        before = v[ticks <= 0]
        values.append(float(before[-1]) if len(before) else None)
        inside = (ticks > 0) & (ticks < b)
        ev.extend((int(t), nd + k, float(x)) for t, x in zip(ticks[inside], v[inside]))
    if not heads:
        raise ValueError("no line to write")
    step = every_ticks(every, tick_hz) if every is not None else None
    if step is not None and (max(b, 1) + step - 1) // step > ROWS_MAX:
        raise ValueError(f"more than {ROWS_MAX} rows in the range at that interval: choose a longer one")
    if step is None and len(ev) > ROWS_MAX:
        raise ValueError(f"more than {ROWS_MAX} changes and samples in the range: choose a shorter one")
    ev.sort(key=lambda e: e[0])
    num, den = tick_hz.numerator, tick_hz.denominator
    out = ["time_s,tick," + ",".join(heads) if heads else "time_s,tick"]

    def row(t: int) -> None:
        cells = [f"{t * den / num:.12f}", str(t)] + ["1" if lv == 1 else "0" for lv in levels] \
            + ["" if x is None else repr(x) for x in values]
        out.append(",".join(cells))

    def put(e) -> None:
        _, k, x = e
        if k < nd:
            levels[k] ^= 1
        else:
            values[k - nd] = x

    if step is not None:                                 # a row at each interval, what came up to its tick put first
        i, t = 0, 0
        while True:
            while i < len(ev) and ev[i][0] <= t:
                put(ev[i])
                i += 1
            row(t)
            t += step
            if t >= b:
                break
        return "\n".join(out) + "\n"
    row(0)
    i = 0
    while i < len(ev):
        t = ev[i][0]
        while i < len(ev) and ev[i][0] == t:
            _, k, x = ev[i]
            if k < nd:
                levels[k] ^= 1
            else:
                values[k - nd] = x
            i += 1
        row(t)
    if (ev[-1][0] if ev else 0) < b - 1:                 # the end: how long the lines stay as they were left
        row(b - 1)
    return "\n".join(out) + "\n"


def write_csv(path: str | Path, cap: Capture, every: float | None = None) -> Path:
    path = Path(path)
    text = capture_csv(cap, every)
    with fileformat.whole_or_not(path) as at:
        at.write_text(text, encoding="utf-8", newline="\n")
    return path


def looks_like(head: bytes) -> bool:
    """Whether a file's first bytes are such a CSV's head (`time_s,tick`, after a byte order mark), or Logic 2's
    (`Time [s],`, `Trigger [s],Time [s],`) or DSView's (`Time(s),` after its `;` lines), or a table of numbers with a
    column of times (`csvtable`)."""
    head = csvtable.head_of(head)
    h = head[3:] if head.startswith(b"\xef\xbb\xbf") else head
    if h.startswith(b"time_s,tick") and h[11:12] in (b"", b",", b"\r", b"\n"):
        return True
    if h.startswith((b"Time [s],", b"Trigger [s],Time [s],")):
        return True
    dsview = False
    while h[:1] == b";" and b"\n" in h:
        dsview = True
        h = h[h.find(b"\n") + 1:]
    return dsview and h.startswith(b"Time(s),") or csvtable.looks_like(head)


def _rate_of(text: str):
    """A rate as DSView's comment writes it ("250 MHz") as a Fraction of hertz, None when not one."""
    t = text.strip()
    num, _, unit = t.partition(" ")
    mult = {"": 1, "Hz": 1, "kHz": 1_000, "MHz": 1_000_000, "GHz": 1_000_000_000}.get(unit.strip())
    if mult is None:
        return None
    whole, _, frac = num.partition(".")
    if not whole or not whole.isascii() or not whole.isdigit() or (frac and not (frac.isascii() and frac.isdigit())):
        return None
    if len(frac) > 9 or len(whole) > 12:
        return None
    n = int(whole + frac)
    return Fraction(n * mult, 10 ** len(frac)) if n > 0 else None


def _tick_rate(dt: int, ds: float) -> Fraction:
    """A whole number of hertz when the times fit one to the 12 decimals they are written with, else to a
    thousandth of a hertz (wireskein-io's `tick_rate`)."""
    hz = dt / ds
    r = math.floor(hz + 0.5)
    if r >= 1 and abs(dt / r - ds) <= 1e-12 + 1e-9 * ds:
        return Fraction(r)
    return Fraction(max(math.floor(hz * 1000.0 + 0.5), 1), 1000)


def _ceil_div(n: int, d: int) -> int:
    return -(-n // d)


def _analog_grid(name: str, ticks: list[int], cells: list, dig: list[bool], end: bool):
    """((count, span): a sample every span / count ticks, the first sample's tick times count, the values). end: the
    last row is the end alone (nothing changes there)."""
    r = [i for i in range(1, len(ticks) - end) if cells[i] is not None]
    t = [i for i in r if not dig[i]]
    if len(t) < 2:
        t = r
    import bisect

    def held(x: int):
        k = bisect.bisect_right(ticks, x)
        return cells[k - 1] if k else None

    if not t:
        return (1, 1), 0, [] if cells[0] is None else [cells[0]]     # (none: a line with no sample in the recording)
    if len(t) == 1:
        x, v1 = ticks[t[0]], cells[t[0]]
        return ((1, x), 0, [cells[0], v1]) if cells[0] is not None else ((1, 1), x, [v1])
    tt = [ticks[i] for i in t]
    diffs = sorted(b - a for a, b in zip(tt, tt[1:]))
    m = diffs[(len(diffs) - 1) // 2]
    t0, last = tt[0], tt[-1]
    span = last - t0
    count = max((2 * span + m) // (2 * m), 1)
    most = 64 * len(ticks) + ROWS_MAX
    if count > most or not _on_grid(tt, count):
        own = _own_grid(ticks, cells)                    # rows of other analog columns' samples between its own
        if own is None:
            raise ValueError(f"{name}: an analog column whose samples are not evenly spaced on the rows")
        t0, span, count, last = own
    at = {x: i for i, x in enumerate(ticks)}

    def row(c: int):
        return at.get(_ceil_div(c, count))

    first = t0 * count
    while (row(first - span) or 0) > 0 and cells[row(first - span)] is not None:
        first -= span                                    # back to the first on the grid after the first row
    values = []
    if cells[0] is not None:
        # the value at the first row: a sample at it or before (one step, when that is too many of them)
        n = _ceil_div(first, span)
        n = n if 0 <= n <= most else 1
        first -= n * span
        values = [cells[0]] * n
    k = len(values)
    # on past the last found while a row is there (one of a logic change too)
    while first + k * span <= last * count or row(first + k * span) is not None:
        v = held(_ceil_div(first + k * span, count))
        values.append(0.0 if v is None else v)
        k += 1
    return (count, span), first, values


def _on_grid(tt: list[int], count: int) -> bool:
    """Whether ticks (in order, two or more) are all samples of a grid of `count` steps from the first to the last:
    sample k at ceil(first + k * span / count)."""
    t0, span = tt[0], tt[-1] - tt[0]
    return all(_ceil_div(t0 * count + (2 * (x - t0) * count + span) // (2 * span) * span, count) == x for x in tt)


def _own_grid(ticks: list[int], cells: list):
    """The samples of a column among rows that are other columns' too (analog lines each at a time or a rate of their
    own): the longest even steps that every change of its value is on, a row at each. (first tick, span, count, last
    tick), or None: no such steps."""
    t = [i for i in range(1, len(ticks)) if cells[i] != cells[i - 1]]     # (its first value after none is one too)
    if not t:
        t = [0, len(ticks) - 1]                          # held all along: the first row and the last
    elif len(t) == 1:                                    # one change: the first row and its own, or its own alone
        if cells[0] is None:
            return ticks[t[0]], 1, 1, ticks[t[0]]
        t = [0, t[0]]
    tt = [ticks[i] for i in t]
    # the step from the shortest on: each longer one a whole number of it, which then tells it closer
    span = count = 0
    for d in sorted(b - a for a, b in zip(tt, tt[1:])):
        n = 1 if count == 0 else (2 * d * count + span) // (2 * span)
        span, count = span + d, count + n
    if span <= 0 or count >= len(ticks) or not _on_grid(tt, count):
        return None
    have = set(ticks)
    if not all(_ceil_div(tt[0] * count + k * span, count) in have for k in range(count + 1)):
        return None
    return tt[0], span, count, tt[-1]


def read_csv(path: str | Path) -> Capture:
    """A CSV of lines (as capture_csv writes it) read back: a capture of one part (module doc)."""
    path = Path(path)
    with fileformat.readable(path):
        try:
            cap = _read(csvtable.text(path.read_bytes()))
        except ValueError as e:
            raise ValueError(f"{path}: {e}") from None
        return sound(cap, path)


def _read(text: str) -> Capture:
    if text.startswith("\ufeff"):
        text = text[1:]
    whole, comments = text, []
    while text.startswith(";"):                          # the comment lines before the head (DSView's)
        line, nl, text = text.partition("\n")
        comments.append(line.rstrip("\r"))
        if not nl:
            text = ""
    head = text.partition("\n")[0].split(",")
    if not (head[0] in ("Time [s]", "Trigger [s]") or comments and head[0] == "Time(s)"
            or [h.strip() for h in head[:2]] == ["time_s", "tick"]):
        t = csvtable.read(whole)
        if t is not None:
            names, units, cols, ticks, tick_hz = t[:5]
            return _build(names, cols, ticks, tick_hz, units)
    try:
        recs = [r for r in csv.reader(io.StringIO(text, newline=""), strict=True) if r and r != [""]]
    except csv.Error:
        raise ValueError("a quoted field not closed") from None
    if not recs:
        raise ValueError("an empty CSV")
    head, rows = recs[0], recs[1:]
    if len(head) >= 2 and head[0] == "time_s" and head[1] == "tick":
        foreign = None
    elif comments and head[0] == "Time(s)":
        foreign = "dsview"
    elif not comments and head[0] in ("Time [s]", "Trigger [s]"):
        foreign = "logic2"
    else:
        raise ValueError("not a CSV of lines: its head is not time_s,tick,... (nor Logic 2's or DSView's), and it is "
                         "no table of numbers with their times first")
    if not rows:
        raise ValueError("a CSV of no rows")
    for i, r in enumerate(rows):
        if len(r) != len(head):
            raise ValueError(f"line {i + 2}: {len(r)} fields, the head has {len(head)}")
    if len(rows) < 2:
        raise ValueError("a CSV of one row: no time to tell its tick rate from")
    if foreign is None:
        return _read_ours(head, rows)
    tc = int(head[0] == "Trigger [s]")
    if tc and (len(head) < 2 or head[1] != "Time [s]"):
        raise ValueError("not a CSV of lines: Trigger [s] without Time [s] after it")
    times = []
    for i, r in enumerate(rows):
        try:
            t = float(r[tc].strip())
        except ValueError:
            t = math.nan
        if not math.isfinite(t):
            raise ValueError(f"line {i + 2}: time {r[tc]!r} is no number")
        if times and t <= times[-1]:
            raise ValueError(f"line {i + 2}: time {_rs_float(t)} not after the row before's")
        times.append(t)
    rate = None
    for c in comments:
        c = c.lstrip(";").strip()
        if c.startswith("Sample rate:"):
            r = c[len("Sample rate:"):]
            rate = _rate_of(r)
            if rate is None:
                raise ValueError(f"a sample rate not read: {r.strip()}")
            break
    if rate is not None:
        f = rate.numerator / rate.denominator
        ticks = [math.floor((t - times[0]) * f + 0.5) for t in times]
        for i in range(1, len(ticks)):
            if ticks[i] <= ticks[i - 1]:
                raise ValueError(f"line {i + 2}: its time falls on the tick of the row before's at {_rs_float(f)} Hz "
                                 "(times written too coarsely)")
        tick_hz = rate
    else:
        ns = [math.floor(t * 1e9 + 0.5) for t in times]
        d = [n - ns[0] for n in ns]
        for i in range(1, len(d)):
            if d[i] <= d[i - 1]:
                raise ValueError(f"line {i + 2}: its time is the row before's to the nanosecond")
        g = 0
        for x in d:
            g = math.gcd(g, x)
        g = max(g, 1)
        tick_hz = Fraction(1_000_000_000, g)
        ticks = [x // g for x in d]
    names, cols = [], []
    for j in range(tc + 1, len(head)):
        col = [r[j].strip() for r in rows]
        if foreign == "logic2":
            if all(c == "X" for c in col):
                continue
            before = next((c for c in col if c != "X"), "")
            for i, c in enumerate(col):
                if c == "X":
                    col[i] = before
                else:
                    before = c
        names.append(head[j].strip())
        cols.append(col)
    return _build(names, cols, ticks, tick_hz, "V" if foreign == "logic2" else "")


def _rs_float(x: float) -> str:
    """A float as Rust's Display writes it (the shortest digits, no exponent, no ".0" for a whole number)."""
    return np.format_float_positional(x, trim="-")


def _read_ours(head: list[str], rows: list[list[str]]) -> Capture:
    times, ticks = [], []
    for i, r in enumerate(rows):
        at = i + 2
        try:
            s = float(r[0].strip())
        except ValueError:
            raise ValueError(f"line {at}: time_s {r[0]!r} is no number") from None
        try:
            t = int(r[1].strip())
        except ValueError:
            raise ValueError(f"line {at}: tick {r[1]!r} is no whole number") from None
        if ticks and t <= ticks[-1]:
            raise ValueError(f"line {at}: tick {t} not after the row before's")
        times.append(s)
        ticks.append(t)
    dt, ds = ticks[-1] - ticks[0], times[-1] - times[0]
    if not ds > 0:
        raise ValueError("its times do not go forward: no tick rate")
    tick_hz = _tick_rate(dt, ds)
    base = ticks[0]
    ticks = [t - base for t in ticks]
    cols = [[r[j] for r in rows] for j in range(2, len(head))]
    return _build(head[2:], cols, ticks, tick_hz, "")


def _build(names: list[str], cols: list[list[str]], ticks: list[int], tick_hz: Fraction,
           unit0: str | list[str]) -> Capture:
    """A capture of one part from the value columns at the rows' ticks (from 0) (wireskein-io's `build`); `unit0`: the
    unit of a column whose name has none, or each column's (its name is the whole of it then)."""
    n = len(ticks)
    is_dig = [all(x in ("0", "1") for x in c) for c in cols]
    dig = [False] + [any(g and c[i] != c[i - 1] for c, g in zip(cols, is_dig)) for i in range(1, n)]
    end = n > 1 and all(c[-1] == c[-2] for c in cols)
    channels, analog = [], []
    known = isinstance(unit0, list)
    names, units = list(names), unit0 if known else [unit0] * len(names)     # each column's name and unit
    for k, name in enumerate(names):
        if not known and not is_dig[k] and name.endswith(")") and " (" in name:
            nm, u = name[:-1].rsplit(" (", 1)
            if "(" not in u and ")" not in u:
                names[k], units[k] = nm, u
    for name, unit, col, g in zip(fileformat.distinct(names), units, cols, is_dig):
        if g:
            e = [ticks[i] for i in range(1, n) if col[i] != col[i - 1]]
            channels.append(Channel(name, int(col[0] == "1"), np.array(e, dtype=np.int64)))
            continue
        cells, seen = [], False
        for i, c in enumerate(col):
            c = c.strip()
            if not c:
                if seen:
                    raise ValueError(f"line {i + 2}: {name} is empty after a value")
                cells.append(None)
                continue
            seen = True
            try:
                cells.append(float(c))
            except ValueError:
                raise ValueError(f"line {i + 2}: {name}: {c!r} is no number") from None
        (count, span), first, values = _analog_grid(name, ticks, cells, dig, end)
        analog.append(AnalogTrace(name, np.array(values, dtype=np.float64), tick_hz * count / span,
                                  Fraction(first, count), "analog-f32", width=32, unit=unit))
    return Capture(float(tick_hz), ticks[-1] + 1, channels, meta={"tick_hz": tick_hz}, analog=analog)
