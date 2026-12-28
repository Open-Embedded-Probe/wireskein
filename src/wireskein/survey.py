"""An overview of a capture, read once a block at a time (any length): how each line moves over the whole, before
deciding what to analyse and how (wireskein-survey/1).

    wireskein survey CAPTURE [--pins A,B] [--bins 1000] [--top 10] [--plan] [--split KEY=VALUE,...]

Per line: its changes; their count over the time in `bins` bins (activity); the intervals between its changes and
the lengths of its highs and lows in bins of powers of two; its longest stills (where, how long: before its first
change and after its last too); the share of its
intervals of a tick or two (a floating input trembling, a reflection ringing); and, for a line that never stops
(its longest still within four times its usual interval), its period and duty. Over all the lines: the longest
stretches where none of them moves. An analog channel that is a digital signal is a line too (read as logic at a
threshold found from its samples); every analog channel is listed with the range its samples have. With --plan, the pieces a long capture would be cut into (wireskein.split).
Python: survey_file(path, ...), or survey(source, ...) on a wireskein.split source.
"""

from __future__ import annotations

from pathlib import Path

import numpy as np

from .given import no_part

FORMAT = "wireskein-survey/1"
SAMPLE = 200_000          # intervals kept per line for its median (the first ones)


def _bin(d: np.ndarray) -> np.ndarray:
    """The power-of-two bin of each length (ticks >= 1): 0 for 1, 1 for 2-3, 2 for 4-7, ..."""
    return np.minimum(63, np.floor(np.log2(np.maximum(d, 1))).astype(np.int64))


def _hist(counts: np.ndarray) -> dict:
    return {f"{1 << k}-{(2 << k) - 1}" if k else "1": int(c) for k, c in enumerate(counts) if c}


class _Top:
    """The `n` longest stills seen: (length, start)."""

    def __init__(self, n: int):
        self.n, self.len, self.s = n, np.zeros(0, np.int64), np.zeros(0, np.int64)

    def add(self, lengths: np.ndarray, starts: np.ndarray) -> None:
        if not len(lengths):
            return
        L, S = np.concatenate((self.len, lengths)), np.concatenate((self.s, starts))
        if len(L) > self.n:                   # the longest; of equal ones the earliest (the same whatever the blocks)
            o = np.lexsort((S, -L))[: self.n]
            L, S = L[o], S[o]
        self.len, self.s = L, S

    def doc(self, rate: float) -> list:
        o = np.lexsort((self.s, -self.len))
        return [{"s": int(self.s[i]), "e": int(self.s[i] + self.len[i]), "seconds": float(self.len[i] / rate)}
                for i in o]


class _Line:
    def __init__(self, name: str, initial: int, bins: int, top: int):
        self.name, self.initial = name, initial
        self.level, self.last = initial, None
        self.count = 0
        self.activity = np.zeros(bins, np.int64)
        self.ivl = np.zeros(64, np.int64)
        self.high = np.zeros(64, np.int64)
        self.low = np.zeros(64, np.int64)
        self.sample, self.hsample, self.short = [], [], 0
        self.top = _Top(top)
        self.max_still = 0

    def add(self, e: np.ndarray, n: int, bins: int) -> None:
        if not len(e):
            return
        self.activity += np.bincount(np.minimum(bins - 1, e * bins // max(1, n)), minlength=bins)
        prev = np.concatenate(([self.last], e[:-1])) if self.last is not None else e[:-1]
        cur = e if self.last is not None else e[1:]
        d = cur - prev
        if self.last is None:
            self._still(0, int(e[0]))
        if len(d):
            self.ivl += np.bincount(_bin(d), minlength=64)
            # the level of each run: the level before the change that ends it (change j of the line, from 0:
            # initial ^ (j & 1))
            j0 = self.count if self.last is not None else 1
            lv = (self.initial ^ (np.arange(j0, j0 + len(d)) & 1)).astype(bool)
            self.high += np.bincount(_bin(d[lv]), minlength=64)
            self.low += np.bincount(_bin(d[~lv]), minlength=64)
            self.short += int(np.sum(d <= 2))
            self.top.add(d, prev)
            self.max_still = max(self.max_still, int(d.max()))
            if len(self.sample) < SAMPLE:
                take = SAMPLE - len(self.sample)
                self.sample.extend(d[:take].tolist())
                self.hsample.extend(d[:take][lv[:take]].tolist())
        self.count += len(e)
        self.last = int(e[-1])

    def _still(self, a: int, b: int) -> None:
        """A stretch at the recording's start or end, before the first change or after the last."""
        if b > a:
            self.top.add(np.array([b - a]), np.array([a]))
            self.max_still = max(self.max_still, b - a)

    def doc(self, rate: float, n: int) -> dict:
        self._still(self.last or 0, n)
        out = {"name": self.name, "initial": self.initial, "edges": self.count,
               "activity": self.activity.tolist(), "intervals": _hist(self.ivl), "high": _hist(self.high),
               "low": _hist(self.low), "longest_still": self.top.doc(rate)}
        k = max(1, self.count - 1)
        if self.count > 2:
            out["short_share"] = round(self.short / k, 4)
            usual = float(np.median(self.sample))
            out["usual_interval_s"] = usual / rate
            if self.max_still <= 4 * usual:           # never stops: a free-running line
                d = np.asarray(self.sample, np.float64)
                period = float(np.median(d[:-1] + d[1:])) if len(d) > 1 else 2 * usual
                hi = float(np.median(self.hsample)) if self.hsample else None
                out["free_running"] = {"period_s": period / rate, "freq_hz": rate / period if period else None,
                                       **({"duty": round(hi / period, 4)} if hi and period else {})}
        return out


def survey(source, bins: int = 1000, top: int = 10, plan=None) -> dict:
    """The overview of a wireskein.split source (CaptureSource, FileSource, SrSource). plan: split options to also
    give the pieces a long capture is cut into (a second read)."""
    lines = {k: _Line(k, int(source.initial.get(k, 0)), bins, top) for k in source.names}
    still = _Top(top)
    last_any = None
    for _, got in source.blocks():
        for k, e in got.items():
            lines[k].add(np.asarray(e, np.int64), source.n, bins)
        allc = np.sort(np.concatenate([np.asarray(e, np.int64) for e in got.values()] or [np.zeros(0, np.int64)]))
        if len(allc):
            prev = np.concatenate(([last_any or 0], allc[:-1]))
            first = 1 if last_any is None and not allc[0] else 0            # (a change at the very start)
            still.add((allc - prev)[first:], prev[first:])
            last_any = int(allc[-1])
    if source.n > (last_any or 0):
        still.add(np.array([source.n - (last_any or 0)]), np.array([last_any or 0]))
    out = {"format": FORMAT, "ticks": source.n, "rate_hz": source.rate, "bins": bins,
           "bin_seconds": source.n / bins / source.rate if source.n else 0,
           "lines": [lines[k].doc(source.rate, source.n) for k in source.names],
           "all_still": still.doc(source.rate)}
    trembling = {ln["name"]: ln["short_share"] for ln in out["lines"] if ln.get("short_share", 0) > 0.3}
    if trembling:
        out["trembling"] = trembling
    if plan is not None:
        from . import split
        opts = split.options(plan)
        out["pieces"] = [p.doc() for p, _ in split.run(source, opts)]
    return out


def _analog_doc(cap) -> list:
    """The analog channels: each one's range (None: no conversion to volts known), and the threshold it was read as
    logic at (`read_at`), where it was."""
    from ._engine import analog
    at = analog.found(cap.channels)
    out = []
    for a in cap.analog:
        v = a.volts()
        v = v[~np.isnan(v)] if v is not None else []
        out.append({"name": a.name, "unit": a.unit, "min": float(np.min(v)) if len(v) else None,
                    "max": float(np.max(v)) if len(v) else None, **({"read_at": at[a.name]} if a.name in at else {})})
    return out


def survey_file(path, pins: list[str] | None = None, bins: int = 1000, top: int = 10, plan=None,
                part: int | None = None) -> dict:
    """The overview of a capture file: a part of it (`part`, its number; a file of several parts needs it), read a
    block at a time when it is a WireSkein part or a logic .sr that can be; anything else read whole first. Its
    "capture" with the part surveyed (`part`) when one was asked for."""
    from . import _rust
    if _rust.surveys(plan):                             # WIRESKEIN_RUST=survey (wireskein._rust)
        return _rust.survey_file(path, pins, bins, top, plan, part)
    from . import split
    from ._fileformat import sniff
    from .decode import _capture_of, _file_source, _file_sources, _load as load, _with_analog, only
    path = Path(path)
    index, cap = 0, None
    if sniff(path) == "wireskein":
        from ._fileformat import read_header
        heads = read_header(path)["parts"]
        if part is None and len(heads) > 1:
            raise ValueError(f"{path}: {len(heads)} parts: survey one (--part K)")
        if part is not None:
            index = next((k for k, h in enumerate(heads) if h.get("part", k) == part), None)
            if index is None:
                raise ValueError(f"{path}: {no_part(part, len(heads))}")
        srcs = _file_sources(path, pins) if len(heads) > 1 else None
        src = srcs[index] if srcs else (_file_source(path, pins) if len(heads) == 1 else None)
    else:
        if part not in (None, 0):
            raise ValueError(f"{path}: {no_part(part, 1)}")
        src = _file_source(path, pins)

    def kept(cap):
        try:
            return only(_with_analog(cap, None, pins), pins)
        except ValueError as e:
            raise ValueError(f"{path}: {e}") from None

    if src is None and part is not None and sniff(path) == "wireskein":
        # (parts that follow on are read joined: the run holding it)
        from ._fileformat import read_header
        from .decode import _runs
        raw = read_header(path)
        hit = [c for first, span, c in _runs(path, raw) if (span and span[0] <= part <= span[1]) or first == part]
        cap = kept(hit[0])
        src = split.CaptureSource(cap)
    elif src is None:
        cap = kept(load(path))
        src = split.CaptureSource(cap)
        tick = cap.meta.get("tick_hz") or cap.rate
        from fractions import Fraction
        t = Fraction(tick).limit_denominator(10**9)
        raw = {"id": cap.meta.get("capture_id"), "tick_hz": [t.numerator, t.denominator],
               "complete": cap.meta.get("complete", True), "lost": cap.meta.get("lost", []),
               "layout": "timeline", "parts": [{}]}
    else:
        raw = src.raw
    from . import __version__
    capture = _capture_of(path, raw)
    if part is not None:
        capture["part"] = part
    volts = {"analog": _analog_doc(cap)} if cap is not None and cap.analog else {}
    return {**survey(src, bins, top, plan), **volts, "wireskein": __version__, "capture": capture}


def text(doc: dict) -> list[str]:
    """The overview as lines to read."""
    from .summary import _hz, _secs, fmt_rate
    rate = doc["rate_hz"]
    part = f" part {doc['capture']['part']}" if doc["capture"].get("part") is not None else ""
    out = [f"{doc['capture']['file']}{part}: {doc['ticks']} ticks at {fmt_rate(rate)} ({doc['ticks'] / rate:.6g} s)"]
    for ln in doc["lines"]:
        act = np.asarray(ln["activity"])
        busy = float(np.mean(act > 0)) if len(act) else 0.0
        s = f"  {ln['name']:<12} {ln['edges']:>12} changes, active in {busy:6.1%} of the time"
        if ln.get("free_running"):
            fr = ln["free_running"]
            s += f", never stops: {_hz(fr['freq_hz'])}" + (f", high {fr['duty']:.0%}" if "duty" in fr else "")
        if ln.get("short_share", 0) > 0.3:
            s += f", trembling ({ln['short_share']:.0%} of intervals 1-2 ticks)"
        if ln["longest_still"]:
            s += f", longest still {_secs(ln['longest_still'][0]['seconds'])}"
        out.append(s)
    for a in doc.get("analog", []):
        s = f"  {a['name']:<12} "
        s += f"{a['min']:.4g} .. {a['max']:.4g} {a['unit']}" if a["min"] is not None else "analog, not in volts"
        if a.get("read_at"):
            s += f", read as logic at {'..'.join(f'{x:g}' for x in a['read_at'])} {a['unit']}"
        out.append(s)
    if doc["all_still"]:
        st = doc["all_still"][0]
        out.append(f"  no line moves for {_secs(st['seconds'])} at the longest (from {_secs(st['s'] / rate)})")
    if "pieces" in doc:
        from collections import Counter
        c = Counter(p["cut"] for p in doc["pieces"])
        out.append(f"  pieces: {len(doc['pieces'])} ({', '.join(f'{k} {v}' for k, v in c.items())})")
    return out
