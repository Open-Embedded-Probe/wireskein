"""A capture's lines as CSV (`wireskein convert IN OUT.csv`, docs/interface.md §2), the same text as the Rust
wireskein-io's `csv::capture_csv`: a row where any logic line changes or an analog line has a sample, `time_s,tick,`
then a column a logic line (0 / 1) and a column an analog line (`name (unit)`, in volts when it converts, else its raw
values with the unit "raw"; its value as `repr(float)`, the latest sample at or before the row, empty before its
first). The first row is at tick 0 with each line's level and value there."""

from __future__ import annotations

from fractions import Fraction
from pathlib import Path

import numpy as np

from .model import Capture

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


def capture_csv(cap: Capture) -> str:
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
    nd = len(cap.channels)
    values: list[float | None] = []
    for k, a in enumerate(cap.analog):
        v = a.volts()
        unit = a.unit if v is not None else "raw"
        v = (v if v is not None else a.values).astype(np.float64)
        heads.append(_field(_head(a.name, unit)))
        ticks = sample_ticks(a, len(v), tick_hz)
        before = v[ticks <= 0]
        values.append(float(before[-1]) if len(before) else None)
        inside = (ticks > 0) & (ticks < b)
        ev.extend((int(t), nd + k, float(x)) for t, x in zip(ticks[inside], v[inside]))
    if not heads:
        raise ValueError("no line to write")
    if len(ev) > ROWS_MAX:
        raise ValueError(f"more than {ROWS_MAX} changes and samples in the range: choose a shorter one")
    ev.sort(key=lambda e: e[0])
    num, den = tick_hz.numerator, tick_hz.denominator
    out = ["time_s,tick," + ",".join(heads) if heads else "time_s,tick"]

    def row(t: int) -> None:
        cells = [f"{t * den / num:.12f}", str(t)] + ["1" if lv == 1 else "0" for lv in levels] \
            + ["" if x is None else repr(x) for x in values]
        out.append(",".join(cells))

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
    return "\n".join(out) + "\n"


def write_csv(path: str | Path, cap: Capture) -> Path:
    path = Path(path)
    path.write_text(capture_csv(cap), newline="\n")
    return path
