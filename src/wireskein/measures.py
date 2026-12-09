"""Items of one's own in the measurements table worked out in Python (the GUI's `provider: "python"`).

A file defines functions with @measure; each is called once a window (the range, or each cycle of the item's line)
with the window and the lines the item names, and returns a number (None or not a number: none in that window):

    # ripple.py
    from wireskein.measures import measure

    @measure
    def ripple(w, a):                  # an item `ripple(A0)`: the most and least of A0 in each window
        return a.values.max() - a.values.min()

    @measure("rise_to_rise")
    def delay(w, d0, d1):              # `rise_to_rise(D0, D1)`: from D0's first rise to D1's, seconds
        r0, r1 = d0.rises(), d1.rises()
        return (r1[0] - r0[0]) if len(r0) and len(r1) else None

The desktop app runs them when it is started with them (`wireskein-gui --measures ripple.py`, or the environment's
WIRESKEIN_MEASURES: files separated by os.pathsep): it starts `python -m wireskein.measures FILE... --serve` (the
Python WIRESKEIN_PYTHON names, else python3) once and keeps it, gives it each item's lines over the range and its
windows (a JSON request a line, `wireskein-measure/1`: crates/wireskein-view/src/custom_process.rs) and reads a
value a window; a file changed is read again before the next request. The web app has no such provider: an item of
it says it cannot be worked out there. What a function prints goes to standard error (standard output is the
answers').

- `w`: the window: `start`, `end` (seconds from the recording's start), `span`, `index`, `table` (the measurements
  table's values over the range so far: "A0.top", "D0.frequency", another item's name).
- an analog line: `values` (numpy, as shown: probe and offset applied) and `t` (each sample's seconds) of the
  samples in the window, `dt`, `unit`, `name`.
- a digital line: `level` (at the window's start), `edges` (the changes in the window, seconds), `rises()`,
  `falls()`, `name`.

    python -m wireskein.measures FILE.py ...            a request on standard input, its answer on standard output
    python -m wireskein.measures FILE.py ... --serve    a request a line until standard input ends, an answer a line
    python -m wireskein.measures FILE.py ... --list     the functions the files define
"""

from __future__ import annotations

import contextlib
import json
import math
import os
import runpy
import sys
from dataclasses import dataclass, field
from typing import Callable

import numpy as np

__all__ = ["Analog", "Digital", "FORMAT", "Window", "functions", "load", "measure", "run", "serve"]

FORMAT = "wireskein-measure/1"

_FUNCS: dict[str, Callable] = {}


def measure(name=None):
    """A function an item names (`@measure`, or `@measure("its name")`; else its own name)."""
    def put(f, n):
        _FUNCS[n or f.__name__] = f
        return f
    if callable(name):
        return put(name, None)
    return lambda f: put(f, name)


def functions() -> dict[str, Callable]:
    """The functions defined so far, by the names items give them."""
    return dict(_FUNCS)


def load(path: str) -> None:
    """A file of functions run (its @measure put them here)."""
    runpy.run_path(path, run_name="wireskein_measures_file")


@dataclass
class Window:
    start: float
    end: float
    index: int
    table: dict = field(default_factory=dict)

    @property
    def span(self) -> float:
        return self.end - self.start


@dataclass
class Analog:
    name: str
    unit: str
    t: np.ndarray
    values: np.ndarray
    dt: float


@dataclass
class Digital:
    name: str
    level: int
    edges: np.ndarray

    def rises(self) -> np.ndarray:
        """The rising edges (seconds)."""
        return self.edges[self.level::2]

    def falls(self) -> np.ndarray:
        """The falling edges (seconds)."""
        return self.edges[(1 - self.level)::2]


def _cut(name: str, d: dict, a: float, b: float):
    """A line of the request as it is in the window [a, b)."""
    if d.get("kind") == "analog":
        v = np.array([math.nan if x is None else x for x in d["values"]], dtype=np.float64)
        t0, dt = float(d["t0"]), float(d["dt"])
        n = len(v)
        i0 = min(max(math.ceil((a - t0) / dt), 0), n) if dt > 0 else 0
        i1 = min(max(math.ceil((b - t0) / dt), i0), n) if dt > 0 else n
        return Analog(name, d.get("unit", ""), t0 + dt * np.arange(i0, i1), v[i0:i1], dt)
    e = np.asarray(d.get("edges", []), dtype=np.float64)
    k0, k1 = np.searchsorted(e, a, "left"), np.searchsorted(e, b, "left")
    return Digital(name, int(d.get("level", 0)) ^ (int(k0) & 1), e[k0:k1])


def run(request: dict) -> dict:
    """A request answered (the module doc): {"values": [...]} or {"error": why}."""
    if request.get("format") != FORMAT:
        return {"error": f"not a {FORMAT} request: {request.get('format')!r}"}
    name = request.get("function")
    f = _FUNCS.get(name)
    if f is None:
        known = ", ".join(sorted(_FUNCS)) or "none"
        return {"error": f"no function {name} (the files define: {known})"}
    data = request.get("data", {})
    names = request.get("lines", [])
    missing = [n for n in names if n not in data]
    if missing:
        return {"error": f"no line {missing[0]} in the request"}
    out = []
    for k, (a, b) in enumerate(request.get("windows", [])):
        w = Window(float(a), float(b), k, dict(request.get("table", {})))
        try:
            x = f(w, *(_cut(n, data[n], w.start, w.end) for n in names))
        except Exception as e:      # the item's row says why
            return {"error": f"{name}: {type(e).__name__}: {e}"}
        try:
            x = None if x is None else float(x)
        except (TypeError, ValueError):
            return {"error": f"{name}: not a number: {x!r}"}
        out.append(x if x is not None and math.isfinite(x) else None)
    return {"values": out}


def _load_all(files: list[str]) -> str | None:
    """The files run again from nothing (their functions only); why one did not run, or None."""
    _FUNCS.clear()
    for p in files:
        try:
            with contextlib.redirect_stdout(sys.stderr):
                load(p)
        except Exception as e:
            return f"{p}: {type(e).__name__}: {e}"
    return None


def _mtimes(files: list[str]) -> list:
    out = []
    for p in files:
        try:
            out.append(os.stat(p).st_mtime_ns)
        except OSError:
            out.append(None)
    return out


def _answer(line: str, failed: str | None) -> dict:
    if failed:
        return {"error": failed}
    try:
        req = json.loads(line)
    except ValueError as e:
        return {"error": f"not a request: {e}"}
    with contextlib.redirect_stdout(sys.stderr):
        return run(req)


def serve(files: list[str], inp=None, out=None) -> int:
    """A request a line from `inp` (standard input) answered a line on `out` (standard output) until it ends; the
    files read again when one has changed since (a file that does not run: every request's answer says why)."""
    inp = sys.stdin if inp is None else inp
    out = sys.stdout if out is None else out
    failed = _load_all(files)
    seen = _mtimes(files)
    for line in inp:
        if not line.strip():
            continue
        now = _mtimes(files)
        if now != seen:
            failed, seen = _load_all(files), now
        out.write(json.dumps(_answer(line, failed)) + "\n")
        out.flush()
    return 0


def main(argv: list[str] | None = None) -> int:
    args = list(sys.argv[1:] if argv is None else argv)
    listing = "--list" in args
    serving = "--serve" in args
    files = [a for a in args if a not in ("--list", "--serve")]
    if serving:
        return serve(files)
    failed = _load_all(files)
    if failed:
        print(json.dumps({"error": failed}))
        return 0
    if listing:
        for n in sorted(_FUNCS):
            print(n)
        return 0
    print(json.dumps(_answer(sys.stdin.read(), None)))
    return 0


if __name__ == "__main__":
    # run as the module the files import (`python -m` runs this file as __main__, another module)
    from wireskein.measures import main as _main
    sys.exit(_main())
