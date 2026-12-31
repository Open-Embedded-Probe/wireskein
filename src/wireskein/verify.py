"""`ws verify`: check a recorded run (runlog.py) against its expectations.

The segment tree comes from the heading markers in the host log (markers.build
on the host clock, in microseconds). A capture belongs to the innermost segment
containing the time it was armed. Each segment path with expectations is checked
on every capture inside it (children included) that holds the pins a check names.

This is verification, not discovery: pins and roles are given, decoders run with
hints, and the decode of the hypothesis with exactly those roles is compared
even if the discovery verdict would be weaker (one short transaction is not
much evidence, but it is what the test asked for).
"""

from __future__ import annotations

import functools
import json
import math
import re
from dataclasses import dataclass, field
from fractions import Fraction
from pathlib import Path

import numpy as np

from ._engine import analog, events, markers, periph, pulsecode, timing
from . import runlog
from ._engine.model import AnalogTrace, Capture, Channel, EventTrace
from .given import meant
from .runlog import FORMAT


REPORT_FORMAT = "wireskein-report/1"   # docs/run-format.ja.md §3
MEASURED = "measured"             # a check function's verdict for "only measure" (uart(baud=None) with nothing else)

__all__ = ["MARKS", "MEASURED", "NOTICES", "REPORT_FORMAT", "dumps", "failed", "junit", "lines",
           "sections", "summary_line", "verify"]
STATUSES = ("ok", "ng", "unchecked", "measured")      # docs/run-format.ja.md §3


@dataclass
class Result:
    path: str
    capture: str | None
    check: str
    ok: bool | None               # True: ok, False: ng, None: unchecked or measured (see status)
    expected: dict = field(default_factory=dict)
    measured: dict = field(default_factory=dict)
    reason: str = ""
    status: str = ""
    notices: list = field(default_factory=list)    # what the check found allowed but worth a look (NOTICES)

    def __post_init__(self):
        if self.ok == MEASURED:
            self.ok, self.status = None, "measured"
        elif not self.status:
            self.status = {True: "ok", False: "ng", None: "unchecked"}[self.ok]


_LOADED: dict = {}                   # (file, its mtime, armed) -> parts, kept while one verify runs


class Cancelled(Exception):
    """A step callback of `verify` or `sections` gave false: stopped there, nothing given."""


def _go(step, done: int, total: int) -> None:
    """`step(done, total)` called, when given; a false answer cancels (`Cancelled`)."""
    if step is not None and not step(done, total):
        raise Cancelled("cancelled")


def load_capture(run_dir: Path, c: dict) -> list[Capture]:
    """A recorded capture's parts (wireskein-format §3.4), each checked on its own; read once per verify."""
    key = (str(run_dir / c["file"]), (run_dir / c["file"]).stat().st_mtime_ns, c["host_ns"])
    if key not in _LOADED:
        _LOADED[key] = _load_capture(run_dir, c)
    return _LOADED[key]


def _load_capture(run_dir: Path, c: dict) -> list[Capture]:
    from . import _fileformat as fileformat
    from ._engine import fileio
    at = run_dir / c["file"]
    if fileformat.sniff(at) == "wireskein":
        parts = fileio.load_runs(at)                     # parts that follow on without a gap, joined
    else:                                                # another's file (a .sr, a VCD, a CSV, a scope's)
        from .decode import _load_all
        parts = _load_all(at)
        for k, cap in enumerate(parts):
            cap.meta.setdefault("part", k)
    for cap in parts:
        span = cap.meta.get("parts")
        label = c["file"] if len(parts) == 1 else (f"{c['file']}#part{span[0]}-{span[1]}" if span
                                                   else f"{c['file']}#part{cap.meta['part']}")
        cap.meta.update(file=c["file"], host_ns=c["host_ns"], label=label)
    return parts


def _lost(cap: Capture) -> str:
    """Why a capture is incomplete (wireskein-format §3.4), in one line."""
    return "data lost while capturing: " + "; ".join(
        f"after part {x['after_part']}: {x['reason']}" + (f" ({x['ticks']} ticks)" if x.get("ticks") else "")
        + (", stopped there" if x.get("stopped") else "") for x in cap.meta.get("lost", []))


def segment_tree(doc: dict):
    """The sections of the log's headings, on the host clock in microseconds. Each section keeps the log lines that
    open and close it (opened / closed: None when the log ends it), whose probe_ns place it in a capture."""
    log = sorted(doc["log"], key=lambda e: e["host_ns"])
    lines = [(e["text"], i, i) for i, e in enumerate(log) if e["src"] == "marker"]
    end = max([e["host_ns"] for e in log] + [c["host_ns"] for c in doc["captures"]] + [0]) // 1000 + 1
    tree = markers.build(lines, markers.load_dialects()["heading"], len(log))
    us = lambda i: log[i]["host_ns"] // 1000 if i < len(log) else end       # noqa: E731
    for s in tree.walk():                      # built on the lines' order: back to their times
        s.opened = log[s.begin] if s.kind != "root" else None
        s.closed = log[s.end] if s.end is not None and s.end < len(log) else None
        s.begin, s.end = (0, end) if s.kind == "root" else (us(s.begin), us(s.end) if s.end is not None else None)
        for issue in s.issues:
            if "at" in issue:
                issue["at"] = us(issue["at"])
    return tree


def _window(cap: Capture, s0: int, s1: int) -> Capture:
    """Ticks [s0, s1) of a capture as a capture of its own (tick 0 at s0)."""
    chans = []
    for ch in cap.channels:
        e = ch.edges[(ch.edges > s0) & (ch.edges < s1)] - s0
        chans.append(Channel(ch.name, _level_at(ch, s0), e, ch.step, (ch.phase - s0) % ch.step, ch.acquisition))
    an = []
    for a in cap.analog:
        per = Fraction(cap.meta.get("tick_hz", cap.rate)) / a.rate_hz
        k0 = max(0, math.ceil((s0 - a.t0_ticks) / per))
        k1 = max(k0, min(len(a.values), math.ceil((s1 - a.t0_ticks) / per)))
        an.append(AnalogTrace(a.name, a.values[k0:k1], a.rate_hz, a.t0_ticks + k0 * per - s0, a.encoding, a.width,
                              a.value_bits, a.zero, a.scale_nv, a.unit, a.acquisition))
    evs = []
    for t in cap.events:
        k0 = max(0, -(-(s0 - t.phase) // t.step))
        k1 = max(k0, min(t.n, (s1 - t.phase) // t.step))
        before = np.searchsorted(t.quanta, k0)
        sel = (t.quanta >= k0) & (t.quanta < k1)
        evs.append(EventTrace(t.name, t.step, t.phase + k0 * t.step - s0, k1 - k0,
                              int(t.levels[before - 1]) if before else t.start_level, t.quanta[sel] - k0,
                              t.levels[sel], t.counts[sel], t.acquisition))
    base = (cap.meta.get("window") or [0])[0]           # a window of a window: ticks of the part all the same
    meta = {**cap.meta, "window": [base + s0, base + s1]}
    if meta.get("trigger_tick") is not None:
        meta["trigger_tick"] -= s0
    win = Capture(cap.rate, s1 - s0, chans, meta, an, evs)
    win.parent = (cap, s0)            # what came before the window (becomes reads the state the line was in)
    return win


def _on_probe_clock(seg, cap: Capture) -> tuple[tuple | None, str]:
    """A section opened and closed by the probe's lines, in one capture part: ((inner, outer, clipped), "") with the
    windows [s0, s1) the section's bounds give at either end of their uncertainty (inner: both moved in), or
    (None, why) when they do not fall in this part."""
    view = {"meta": cap.meta, "tick_hz": [cap.meta["tick_hz"].numerator, cap.meta["tick_hz"].denominator]}
    (a, ua, why), (b, ub, why_b) = (runlog.place(seg.opened, view), runlog.place(seg.closed, view))
    if a is None or b is None:
        return None, why or why_b
    if b < 0 or a > cap.n_samples:
        return None, "the section is outside this capture"
    clipped = [x for x, out in (("begin", a - ua < 0), ("end", b + ub > cap.n_samples)) if out]
    outer = (max(0, math.floor(a - ua)), min(cap.n_samples, math.ceil(b + ub)))
    inner = (max(0, math.ceil(a + ua)), min(cap.n_samples, math.floor(b - ub)))
    return ((inner if inner[0] < inner[1] else None), outer, clipped), ""


def _probe_section(seg) -> bool:
    return all(e is not None and e.get("probe_ns") is not None for e in (seg.opened, seg.closed))


# ---------------- checks ----------------

def _ch(cap: Capture, pin: str) -> Channel | None:
    try:
        return cap.channel(pin)
    except KeyError:
        return None


def _ev(cap: Capture, pin: str) -> EventTrace | None:
    """The pin kept as changes at step > 1: its counts answer exactly what the Channel view (when there is one)
    cannot see, so the checks that count or compare levels read it first."""
    return next((t for t in cap.events if t.name == pin), None)


def _any(ch: Channel | None) -> int | None:
    """A line reduced to any_high or any_low (wireskein-format §4.5): the level an interval reads when the line was at
    it anywhere in the interval (1 or 0), so reading it there proves nothing about a given tick; the other level is
    sure (the line was at it the whole interval). None for a line of samples."""
    red = ch.acquisition.get("reduction") if ch is not None else None
    return {"any_high": 1, "any_low": 0}.get(red)


def _level_at(ch: Channel, s: int) -> int:
    return int(ch.initial ^ (np.searchsorted(ch.edges, s, side="right") & 1))


def check_square(cap, x):
    ch = _ch(cap, x["pin"])
    if ch is None:
        return None, {}, "pin not captured"
    p = markers._periodic(ch.edges, ch.initial, cap.rate, ch.step)
    if p is None:
        return False, {"edges": int(len(ch.edges))}, "no steady square wave"
    ferr = p["freq_hz"] / x["freq_hz"] - 1
    ok = abs(ferr) <= x["freq_rel"]
    why = [] if ok else [f"frequency {p['freq_hz']:.2f} Hz is {ferr * 100:+.2f}% off"]
    if x.get("duty") is not None:
        if p["duty"] is None or abs(p["duty"] - x["duty"]) > x["duty_abs"] + p["resolution"]:
            ok = False
            why.append(f"duty {p['duty']:.4f} vs {x['duty']:.4f}")
    if x.get("jitter_max") is not None and p["period_spread"] > x["jitter_max"]:
        ok = False
        why.append(f"period spread {p['period_spread']:.4f} > {x['jitter_max']}")
    # every whole period, not only the median: a runt, a missing pulse or a change inside the window shows here
    rows = _pulse_rows(ch)
    per = cap.rate / x["freq_hz"]
    bad = np.abs(rows[:, 2] - per) > x["freq_rel"] * per + ch.step + 1
    if x.get("duty") is not None:                   # the duty of each period: its high against its own period
        bad |= np.abs(rows[:, 1] - x["duty"] * rows[:, 2]) > x["duty_abs"] * rows[:, 2] + ch.step + 1
    # against an ideal grid: the nominal period from the first rising edge, and the period that fits best
    e = np.asarray(ch.edges)
    rises = (e[0::2] if ch.initial == 0 else e[1::2]).astype(np.float64)
    # and it goes on through the whole window: a wave that starts late in it, or stops, has a period out there too
    still = [f"none {side} {gap / cap.rate * 1e3:.3f} ms" for side, gap in
             (("in the first", rises[0]), ("in the last", cap.n_samples - rises[-1]))
             if gap > (1 + x["freq_rel"]) * per + ch.step + 1]
    off = int(np.sum(bad)) + len(still)
    out = {**p, "freq_error": ferr, "outliers": off}
    if len(rises) >= 2:
        n = np.round((rises - rises[0]) / per)
        dev = rises - rises[0] - n * per
        out["grid_max_s"] = float(np.abs(dev).max() / cap.rate)
        A = np.stack([n, np.ones_like(n)], axis=1)
        fit, *_ = np.linalg.lstsq(A, rises, rcond=None)
        out["grid_fit_max_s"] = float(np.abs(rises - A @ fit).max() / cap.rate)
        out["grid_fit_period_s"] = float(fit[0] / cap.rate)
        if x.get("grid_abs_s") is not None and out["grid_max_s"] > x["grid_abs_s"] + 1e-12:
            ok = False
            k = int(np.argmax(np.abs(dev)))
            why.append(f"rising edge at {rises[k] / cap.rate * 1e3:.4f} ms is {dev[k] / cap.rate * 1e9:+.1f} ns off the grid "
                       f"(over {x['grid_abs_s'] * 1e9:.1f} ns)")
    if off > x.get("outliers_max", 0):
        ok = False
        if np.any(bad):
            r = rows[np.argmax(bad)]
            why.append(f"{int(np.sum(bad))} of {len(rows)} periods out of tolerance (first at "
                       f"{r[0] / cap.rate * 1e3:.3f} ms: high {r[1] / cap.rate * 1e6:.1f} us, period "
                       f"{r[2] / cap.rate * 1e6:.1f} us)")
        if still:
            why.append("the wave does not go through the whole window: " + ", ".join(still))
    return ok, out, "; ".join(why)


def check_level(cap, x):
    ch = _ch(cap, x["pin"])
    t = _ev(cap, x["pin"])
    if t is not None:
        ok = not events.moved(t) and t.start_level == x["value"]
        return ok, {"initial": t.start_level, "changing_quanta": int(len(t.quanta)), "step": t.step}, (
            "" if ok else f"not constant {x['value']}")
    if ch is None:
        return None, {}, "pin not captured"
    got = {"initial": ch.initial, "edges": int(len(ch.edges)),
           "high_fraction": float(np.mean(ch.level_at(np.arange(0, cap.n_samples, max(1, cap.n_samples // 4096)))))}
    ok = len(ch.edges) == 0 and ch.initial == x["value"]
    if ok and _any(ch) == x["value"]:
        return None, got, (f"{ch.name} is {ch.acquisition['reduction']} at {ch.step} ticks an interval: an interval at "
                           f"{x['value']} may hold a {1 - x['value']}")
    return ok, got, "" if ok else f"not constant {x['value']}"


def _levels(cap, want: dict, at_end: bool):
    got, bad, missing, unknown = {}, [], [], []
    for pin, v in want.items():
        ch = _ch(cap, pin)
        t = _ev(cap, pin)
        if t is not None:
            got[pin] = events.end_level(t) if at_end else events.first_level(t)
            if got[pin] is None:
                unknown.append(f"{t.name}: quantum 0 changed and its {t.step} ticks do not say whether at the first")
                continue
        elif ch is None:
            missing.append(pin)
            continue
        else:
            got[pin] = _level_at(ch, cap.n_samples - 1) if at_end else ch.initial
            if _any(ch) == got[pin]:          # the line was at it somewhere in that interval, not surely at its tick
                unknown.append(f"{pin}: {ch.acquisition['reduction']} at {ch.step} ticks an interval")
                continue
        if got[pin] != v:
            bad.append(f"{pin}={got[pin]} (want {v})")
    if missing and not got:
        return None, got, "pins not captured: " + ", ".join(missing)
    if bad:
        return False, got, "; ".join(bad)
    if unknown:
        return None, got, "; ".join(unknown) + f": the summaries do not tell its level at the {'end' if at_end else 'start'}"
    return True, got, ""


def check_ends(cap, x):
    return _levels(cap, x["levels"], True)


def check_starts(cap, x):
    return _levels(cap, x["levels"], False)


def check_only_moving(cap, x):
    kept = {t.name for t in cap.events}
    moved = {c.name: int(len(c.edges)) for c in cap.channels
             if len(c.edges) and c.name not in x["pins"] and c.name not in kept}
    for t in cap.events:
        if t.name not in x["pins"] and events.moved(t):
            moved[t.name] = int(np.sum(t.counts))
    if moved:
        return False, {"unexpected": moved}, "other pins moved: " + ", ".join(moved)
    return True, {"unexpected": moved}, ""


def _whole_pulses(ch, level: int) -> tuple[np.ndarray, np.ndarray]:
    """(start, width) in ticks of the pulses at `level` that start and end inside the window."""
    e = np.asarray(ch.edges)
    lv = (ch.initial ^ ((np.arange(len(e)) + 1) & 1)).astype(int)   # the level after each change
    starts = np.flatnonzero(lv == level)
    starts = starts[starts + 1 < len(e)]
    return e[starts], e[starts + 1] - e[starts]


def check_pulses(cap, x):
    ch = _ch(cap, x["pin"])
    t = _ev(cap, x["pin"])
    widths = x.get("width_min_s") is not None or x.get("width_max_s") is not None
    if t is not None and widths:
        return None, {}, f"{events.describe(t)}: a pulse's width needs every edge"
    if _any(ch) is not None and widths:
        return None, {}, (f"{ch.name} is {ch.acquisition['reduction']} at {ch.step} ticks an interval: pulses shorter "
                          f"than one merge or vanish, so their widths are not known")
    if widths:
        if ch is None:
            return None, {}, "pin not captured"
        s, w = _whole_pulses(ch, int(x.get("level", 1)))
        ws = (w / cap.rate).tolist()
        got = {"pulses": len(ws), "widths_s": ws, "starts_s": (s / cap.rate).tolist()}
        why = []
        if x.get("count") is not None and len(ws) != x["count"]:
            why.append(f"{len(ws)} whole pulses at {x.get('level', 1)}, want {x['count']}")
        res = ch.step / cap.rate
        lo, hi = x.get("width_min_s"), x.get("width_max_s")
        bad = [v for v in ws if (lo is not None and v < lo - res) or (hi is not None and v > hi + res)]
        if bad:
            why.append(f"{len(bad)} of {len(ws)} pulses outside {lo}..{hi} s (first {bad[0]:.6g} s)")
        if not ws and x.get("count") is None:
            why.append(f"no whole pulse at {x.get('level', 1)}")
        return not why, got, "; ".join(why)
    if t is not None and (ch is None or x.get("period_s") is None):   # the count from the quanta, exact
        n, exact = events.rises(t)
        got = {"rises": n} if exact else {"rises_at_least": n}
        if x.get("count") is not None:
            if exact and n != x["count"] or not exact and n > x["count"]:
                return False, got, f"{'' if exact else 'at least '}{n} rising edges, want {x['count']}"
            if not exact:
                return None, got, f"{t.name}: at least {n} rising edges (a quantum's count saturated at 127)"
        if x.get("period_s") is not None:
            return None, got, f"{events.describe(t)}: the period needs every edge"
        return True, got, ""
    if ch is None:
        return None, {}, "pin not captured"
    lv = ch.initial
    rises = ch.edges[0::2] if lv == 0 else ch.edges[1::2]
    reduced = _any(ch) is not None          # pulses within an interval merge or vanish: at least this many
    got = {"rises_at_least" if reduced else "rises": int(len(rises))}
    ok, why = True, []
    if x.get("count") is not None and (len(rises) > x["count"] if reduced else len(rises) != x["count"]):
        ok = False
        why.append(f"{'at least ' if reduced else ''}{len(rises)} rising edges, want {x['count']}")
    elif x.get("count") is not None and reduced and len(rises) < x["count"]:
        ok = None
        why.append(f"at least {len(rises)} rising edges ({ch.acquisition['reduction']} at {ch.step} ticks an "
                   f"interval), want {x['count']}")
    if x.get("period_s") is not None and len(rises) >= 2:
        per = float(np.median(np.diff(rises))) / cap.rate
        got["period_s"] = per
        if abs(per / x["period_s"] - 1) > x["period_rel"]:
            ok = False
            why.append(f"period {per * 1e6:.2f} us vs {x['period_s'] * 1e6:.2f} us")
    elif x.get("period_s") is not None and x.get("count") is None:
        ok = False
        why.append(f"{len(rises)} rising edges: no period to measure")
    return ok, got, "; ".join(why)


def _decode(cap, hints, foreign: bool = False):
    """The analysis a check reads. foreign: the check takes any engine's claims (a protocol of others on a bus, read
    by the upper stage from the claim's layers), else the Python engine's readings (their items as it keeps them)."""
    from . import _engines
    if foreign:
        return _engines.analyze(cap, hints, readings=True)
    _engines.python_only("verify's declared protocols")
    return _engines.main(cap, hints)


def _items(n) -> list:
    """An I2C reading's transactions as the Python engine keeps them (bytes as numbers), from its own items or from
    another engine's claim (its transactions layer)."""
    if n is None:
        return []
    if getattr(n, "own_layers", None) is None:
        return n.output.items
    # (a START and a STOP with no word between: no transaction, as the Python engine keeps none)
    return [{**t, "bytes": list(bytes.fromhex(t.get("bytes") or ""))} for t in n.own_layers.get("transactions", [])
            if t.get("addr") is not None]


def _spi_lines(n) -> dict:
    """An SPI reading's frames per data line ({pin: [values of each transfer]}), from its own items or from another
    engine's claim (its transfers layer)."""
    if getattr(n, "own_layers", None) is None:
        return n.output.items["lines"]
    tr = n.own_layers.get("transfers", [])
    pins = [v for k, v in sorted(n.roles.items()) if k.startswith("data") or k in ("mosi", "miso")]
    return {p: [list(bytes.fromhex(x.get(p, ""))) for x in tr] for p in pins}


def _uart_node(n, rate: float):
    """A UART reading as the pair's messages take it (its characters' values and starts), from another engine's claim
    (its bytes layer); the Python engine's own node as it is."""
    if n is None or getattr(n, "own_layers", None) is None:
        return n
    from ._engine.stack import Node, Stream
    b = n.own_layers.get("bytes") or {"hex": "", "s": []}
    v = np.frombuffer(bytes.fromhex(b["hex"]), np.uint8).astype(np.int64)
    cs = rate / n.params["baud"] * (n.params.get("L") or 10)
    items = {"value": v, "start": np.asarray(b["s"], np.int64), "char_samples": cs}
    return Node("uart", dict(n.params), dict(n.roles), Stream("bytes", items, meta={"char_samples": cs}), {},
                layer_score=float(n.total), total=float(n.total))


def _best(res, analyzer, need: dict, also=None):
    cands = [n for n in res.roots if n.analyzer == analyzer and n.output is not None
             and all(n.roles.get(k) == v for k, v in need.items()) and (also is None or also(n))]
    return max(cands, key=lambda n: n.total, default=None)


def _burst_hz(ch: Channel, rate: float) -> float | None:
    """Clock frequency inside bursts: rise to rise, the median (one short interval left by a spike, or a long one by
    a stretched clock, does not move it), gaps between bursts ignored."""
    rises = ch.edges[0::2] if ch.initial == 0 else ch.edges[1::2]
    if len(rises) < 3:
        return None
    d = np.diff(rises)
    med = float(np.median(d))
    d = d[d < 1.5 * med]
    return rate / float(np.median(d)) if len(d) else None


def _i2c_tx(t: dict) -> dict:
    out = {"addr": t["addr"], "rw": t["rw"], "bytes": list(t.get("bytes", [])),
           "ack": bool(t.get("addr_ack")) if t["addr"] is not None else None,
           "acks": [bool(a) for a in t.get("acks", [])],             # each data byte: True ACK, False NACK
           "complete": t.get("complete", True),
           "start": t.get("start_cond"), "end": t.get("end_cond")}   # S / Sr, and P / Sr (None: still open)
    if not out["complete"]:
        out["pending_bits"] = list(t.get("pending_bits", []))
    if "clock_lost" in t:                                         # cut where a clock was lost in an SCL wait
        out["clock_lost"] = int(t["clock_lost"])
    return out


def _i2c_want(t: dict) -> dict:
    out = {"addr": t["addr"], "rw": t.get("rw"), "bytes": list(t.get("bytes", [])),
           "ack": bool(t.get("ack", True)) if t["addr"] is not None else None, "complete": bool(t.get("complete", True))}
    if "pending_bits" in t:
        out["pending_bits"] = list(t["pending_bits"])
    acks = _i2c_want_acks(t, out)
    if acks is not None:
        out["acks"] = acks
    for k in ("start", "end"):                       # compared only when the expectation names them
        if k in t:
            out[k] = t[k]
    return out


def _i2c_want_acks(t: dict, out: dict) -> list[bool] | None:
    """The ACK expected after each data byte: "acks" as given, else NACK at the bytes "nack_at" names (an index or a
    list) and ACK at the others, else by default every byte ACKed except a read's last (the controller's NACK before
    the STOP). A transaction expected incomplete is compared only when "acks" or "nack_at" is given."""
    n = len(out["bytes"])
    if "acks" in t:
        return [bool(a) for a in t["acks"]]
    if "nack_at" in t:
        at = t["nack_at"]
        at = {at} if isinstance(at, int) else set(at)
        return [i not in at for i in range(n)]
    if not out["complete"] or out["addr"] is None:
        return None
    return [not (out["rw"] == "read" and i == n - 1) for i in range(n)]


def _i2c_bytes(t: dict) -> str:
    acks = t.get("acks")
    return " ".join(f"{b:02x}" + ("" if acks is None or i >= len(acks) or acks[i] else ":NACK")
                    for i, b in enumerate(t["bytes"]))


def _i2c_fmt(t: dict) -> str:
    if t["addr"] is None:
        return f"(cut in the address, bits {t.get('pending_bits', [])})"
    s = (f"{t['start']} " if t.get("start") else "") + \
        f"0x{t['addr']:02x} {t['rw']} [{_i2c_bytes(t)}]" + ("" if t["ack"] else " NACK") + \
        (f" {t['end']}" if t.get("end") else "")
    if not t["complete"]:
        s += (f" not read from a clock lost in the SCL wait at tick {t['clock_lost']} (bits {t.get('pending_bits', [])})"
              if "clock_lost" in t else f" incomplete (pending bits {t.get('pending_bits', [])})")
    return s


def _i2c_read_part(w: dict, g: dict) -> dict:
    """What of an expected transaction a reading cut at a clock lost in an SCL wait can be compared with: the words
    before the cut (the address, the bytes and ACKs read), how it began and ended; not the bytes after it, nor whether
    it is complete."""
    if g.get("addr") is None:
        return {k: w[k] for k in ("start", "end") if k in w}
    n = len(g["bytes"])
    out = {k: v for k, v in w.items() if k not in ("bytes", "acks", "complete", "pending_bits")}
    out["bytes"] = w["bytes"][:n]
    if "acks" in w:
        out["acks"] = w["acks"][:n]
    return out


def _i2c_diff(want: list[dict], got: list[dict]) -> tuple[str, list[str]]:
    """The first transaction that differs, both sides written out ("" if equal), and the transactions neither equal
    nor different: cut where a clock was lost in an SCL wait (clock_lost), their words from there not read, where the
    expectation does not say it is cut (complete False) - each compared on what was read before the cut.
    pending_bits is compared only when the expectation names it."""
    open_ = []
    for i, (w, g) in enumerate(zip(want, got)):
        if "clock_lost" in g and w.get("complete", True):
            r = _i2c_read_part(w, g)
            if r != {k: g.get(k) for k in r}:
                return f"#{i} want {_i2c_fmt(w)}, got {_i2c_fmt(g)}", open_
            open_.append(f"#{i} want {_i2c_fmt(w)}, got {_i2c_fmt(g)}")
            continue
        if w != {k: g.get(k) for k in w}:
            return f"#{i} want {_i2c_fmt(w)}, got {_i2c_fmt(g)}", open_
    if len(want) != len(got):
        extra = f"missing {_i2c_fmt(want[len(got)])}" if len(want) > len(got) else f"extra {_i2c_fmt(got[len(want)])}"
        return f"{len(want)} expected, {len(got)} decoded; #{min(len(want), len(got))} {extra}", open_
    return "", open_


def check_i2c(cap, x):
    scl, sda = _ch(cap, x["scl"]), _ch(cap, x["sda"])
    if scl is None or sda is None:
        return None, {}, "pins not captured"
    # read as an I2C input does: its spike filter leaves out pulses shorter than spike_max_s, and its hysteresis
    # sees a slow edge crossing the threshold more than once as one (the notices see them all)
    read, _ = timing.i2c_input(cap, x["scl"], x["sda"], x.get("spike_max_s", timing.I2C_SPIKE_S), x.get("freq_hz"))
    w = x.get("freq_hz")                             # the slow edges' allowance: from freq_hz, or SCL around each
    # decoded from the lines as captured: the analysis reads them as an input does itself (one pass, with this
    # check's spike_max_s and freq_hz); `read` is for the measures below
    lim = {"spike_max_s": x.get("spike_max_s", timing.I2C_SPIKE_S), **({"freq_hz": w} if w else {})}
    hints = {"protocols": ["i2c"], "pins": {x["scl"]: {"protocol": "i2c", "role": "scl", **lim},
                                            x["sda"]: {"protocol": "i2c", "role": "sda"}}}
    from . import _engines
    foreign = _engines.engine() != "python"
    if foreign:
        # another engine reads the lines as the input sees them (its spike filter, its hysteresis, a clock clipped
        # shorter than a sample restored: timing.i2c_input, again while that changes something), what the Python
        # engine's I2C does itself
        seen = read
        from ._engine.staged import I2C_INPUT_PASSES
        for _ in range(I2C_INPUT_PASSES - 1):
            seen, more = timing.i2c_input(seen, x["scl"], x["sda"], lim["spike_max_s"], w)
            if not more:
                break
        res = _decode(seen, hints, foreign=True)
    else:
        res = _decode(cap, hints)
    n = _best(res, "i2c", {"scl": x["scl"], "sda": x["sda"]})
    got = {"transactions": [_i2c_tx(t) for t in _items(n) if "addr" in t]}
    ok, why = True, []
    if x.get("transactions") is not None:
        diff, open_ = _i2c_diff([_i2c_want(t) for t in x["transactions"]], got["transactions"])
        if diff:
            ok = False
            why.append("transactions differ: " + diff)
            if len(sda.edges) > len(scl.edges):             # on an I2C bus the clock moves the most
                why.append(f"SDA's line changes more than SCL's ({len(sda.edges)} times, {len(scl.edges)}): the two "
                           "may be exchanged")
        elif open_:
            # a clock lost in a wait: the controller and the target may have read the bytes after it apart, and the
            # lines do not tell which - neither a match nor a difference
            ok = None
            why.append("bytes not read where a clock was lost in an SCL wait (a controller that gave up waiting for "
                       "a target stretching the clock): " + "; ".join(open_))
    hz = _burst_hz(read.channel(x["scl"]), cap.rate)   # on the lines as an input sees them, as the bytes are
    got["scl_hz"] = hz
    got["notices"] = _i2c_notices(cap, scl, sda, x.get("spike_max_s", 50e-9), x.get("stretch_min", 2.0), w)
    for t in _items(n):        # a clock clipped shorter than a sample, restored (timing.i2c_restore)
        got["notices"] += [{"kind": "clock_restored", "tick": int(at)} for at in t.get("restored", [])]
    for t in got["transactions"]:      # a clock lost in an SCL wait: the words after it not read (typed._lost_in_wait)
        if "clock_lost" in t:
            got["notices"].append({"kind": "clock_lost", "tick": t["clock_lost"],
                                   "bits": len(t.get("pending_bits", []))})
    if foreign:                # (restored in the input view the other engine read)
        got["notices"] += [{"kind": "clock_restored", "tick": int(at)} for at in seen.meta.get("i2c_restored", [])]
    got["notices"].sort(key=lambda k: k["tick"])
    got["stretches"] = sum(1 for k in got["notices"] if k["kind"] == "scl_stretch")
    got["spikes"] = sum(1 for k in got["notices"] if k["kind"] == "bus_glitch")
    same = [k for k in got["notices"] if k["kind"] == "same_sample"]
    got["same_sample"] = len(same)
    if same and why:                                 # a reading that went wrong: say what the lines did
        k = same[0]
        why.append(f"SDA changed in the same sample as SCL {'rose' if k['scl'] == 'rise' else 'fell'} {len(same)} "
                   f"times (first at tick {k['tick']}): its {'setup' if k['scl'] == 'rise' else 'hold'} time is "
                   f"under a sample ({1e9 / cap.rate:.3g} ns), so the change may read as SDA moving while SCL is "
                   f"high (a START or STOP that is not there): the controller's waveform, or a rate too low for it")
    if x.get("freq_hz") is not None and (hz is None or abs(hz / x["freq_hz"] - 1) > x["freq_rel"]):
        ok = False
        why.append(f"SCL {hz and round(hz)} Hz vs {x['freq_hz']}")
    if x.get("released", True):
        end = {"scl": _level_at(scl, cap.n_samples - 1), "sda": _level_at(sda, cap.n_samples - 1)}
        got["end_levels"] = end
        if end != {"scl": 1, "sda": 1}:
            ok = False
            why.append(f"bus not released at the end (SCL={end['scl']}, SDA={end['sda']})")
    return ok, got, "; ".join(why)


def _i2c_notices(cap, scl, sda, spike_s: float, stretch: float, burst: float | None = None) -> list[dict]:
    """SCL held low more than `stretch` times its usual low (a target stretching the clock, or the controller
    pausing), SDA changing in the same sample as an SCL edge (its setup or hold under a sample), pulses on either
    line shorter than spike_s (I2C's spikes, which inputs suppress: 50 ns), and an edge on either line crossing the
    threshold more than once within a third of SCL's half around it (slow_edge: a slow rise through a weak pull-up, or
    ringing; `burst`: SCL's frequency when given)."""
    out = []
    start, length, level = scl.runs(cap.n_samples)
    inner = slice(1, len(length) - 1)                  # the first and last runs are cut by the window
    lows = length[inner][level[inner] == 0]
    if len(lows) >= 4:
        usual = float(np.median(lows))
        for a, n, lv in zip(start[inner], length[inner], level[inner]):
            if lv == 0 and n > stretch * usual:
                out.append({"kind": "scl_stretch", "tick": int(a), "length_ticks": int(n),
                            "usual_ticks": int(round(usual))})
    # SDA changing in the same sample as an SCL edge: its setup (SCL rising) or hold (SCL falling) under a sample
    for t, edge in timing.i2c_same_sample(scl, sda):
        out.append({"kind": "same_sample", "tick": t, "scl": edge})
    lim = spike_s * cap.rate
    for name, ch in (("scl", scl), ("sda", sda)):
        st, ln, lv = ch.runs(cap.n_samples)
        for a, n, v in zip(st[1:-1], ln[1:-1], lv[1:-1]):
            if n < lim:
                out.append({"kind": "bus_glitch", "tick": int(a), "line": name, "level": int(v), "width_ticks": int(n)})
        e = np.asarray(ch.edges, np.int64)
        for i, j in timing.edge_bursts(ch, timing.i2c_burst_ticks(cap, scl.name, burst, e)):
            out.append({"kind": "slow_edge", "tick": int(e[i]), "line": name, "changes": j - i + 1,
                        "span_ticks": int(e[j] - e[i]), "to": int((ch.initial + j + 1) & 1)})
    return sorted(out, key=lambda k: k["tick"])


def _cs_coarse(cap, x):
    """A CS line sampled coarser than the clock (a slower step, to save a probe's bandwidth): its change to active
    is seen at its next sample, up to a CS sample after it happened, and the clocks in between would fall outside the
    window. SPI clocks only inside CS: the window is taken to start as early as the change could have been (a CS
    sample earlier, less a tick). The capture with that line in place of CS, and the CS sample's length (s) or None."""
    ch = cap.channel(x["cs"])
    act = x.get("cs_active", 0)
    if ch.step <= 1 or not len(ch.edges) or _any(ch) == act:
        # any_low of an active-low CS (any_high of an active-high one) is active from the interval it became active
        # in to the one it went idle in: the window already holds every clock inside CS
        return cap, (ch.step / cap.rate if _any(ch) == act else None)
    e = np.asarray(ch.edges, np.int64).copy()
    lv = ch.initial ^ ((np.arange(len(e)) + 1) & 1)
    to_act = np.flatnonzero(lv == act)
    prev = np.concatenate(([0], e[:-1] + 1))
    e[to_act] = np.maximum(e[to_act] - (ch.step - 1), prev[to_act])
    fine = Channel(ch.name, ch.initial, e, 1, 0, ch.acquisition)
    chans = [fine if c.name == ch.name else c for c in cap.channels]
    from dataclasses import replace
    return replace(cap, channels=chans), ch.step / cap.rate


def check_spi(cap, x):
    pins = {"clk": x["clk"], **{k: x[k] for k in ("mosi", "miso", "cs") if x.get(k)}}
    if any(_ch(cap, p) is None for p in pins.values()):
        return None, {}, "pins not captured"
    cs_sample_s = None
    if x.get("cs"):
        cap, cs_sample_s = _cs_coarse(cap, x)
    res = _decode(cap, {"protocols": ["spi"], "pins": {p: {"protocol": "spi", "role": r} for r, p in pins.items()}},
                  foreign=True)
    need = {"clk": x["clk"], **({"cs": x["cs"]} if x.get("cs") else {})}
    # the mode read from the lines themselves (timing.spi_mode): SCK's level as CS becomes active, the edge MOSI
    # (else MISO) changes after. It picks the sampling edge of the decode; the decoder's own choice is kept as
    # decoded_mode
    m = timing.spi_mode(cap.channel(x["clk"]), [cap.channel(x[r]) for r in ("mosi", "miso") if x.get(r)],
                        cap.n_samples, cap.channel(x["cs"]) if x.get("cs") else None, x.get("cs_active", 0))
    line = next((m["lines"][x[r]] for r in ("mosi", "miso") if x.get(r) and m.get("lines", {}).get(x[r], {}).get(
        "cpha") is not None), None)
    n = _best(res, "spi", need)
    edge = None
    if line is not None:
        edge = "rise" if m["cpol"] == line["cpha"] else "fall"
        n = _best(res, "spi", need, lambda c: c.params.get("sample_edge") == edge) or n
    rev = (lambda b: int(f"{b:08b}"[::-1], 2)) if x.get("bit_order", "msb") == "lsb" else (lambda b: b)
    margins = {}
    if x.get("cs") and edge is None and m.get("cpol") is not None:
        # no data line changes to say the CPHA (all its bits alike): read at the edge of the mode asked for, else at
        # the first mode that reads; the candidate modes below say what else it reads in
        lines0 = [cap.channel(x[r]) for r in ("mosi", "miso") if x.get(r)]
        opts = timing.spi_modes(cap.channel(x["clk"]), lines0, m["cpol"], cap.rate, cap.n_samples,
                                cap.channel(x["cs"]), x.get("cs_active", 0), edge_sample=x.get("edge_sample"))
        pick = x.get("mode") if x.get("mode") in [o["mode"] for o in opts] else \
            next((o["mode"] for o in opts if o["readable"]), None)
        if pick is not None:
            edge = "rise" if (pick >> 1) == (pick & 1) else "fall"
    if x.get("cs") and x.get("mode") is not None:
        # a mode asked for: read at its sampling edge, as a receiver in that mode does. The edge the lines' changes
        # say (the measured mode) may be the other where a data line changes a sample before the launching edge (a
        # probe's lines skewed by a sample): the receiver still reads it, and so does the check
        edge = "rise" if (x["mode"] >> 1) == (x["mode"] & 1) else "fall"
    if x.get("cs") and edge is not None:
        # the roles and the mode are known: every line read at the sampling edges inside each CS window, as given,
        # not as the inference grouped them (a line that also moves outside CS stays a data line here)
        hexes = timing.spi_read(cap.channel(x["clk"]), [cap.channel(x[r]) for r in ("mosi", "miso") if x.get(r)], edge,
                                cap.n_samples, cap.channel(x["cs"]), x.get("cs_active", 0),
                                lsb=x.get("bit_order", "msb") == "lsb")
        lines_ = [cap.channel(x[r]) for r in ("mosi", "miso") if x.get(r)]
        cs_ch, act = cap.channel(x["cs"]), x.get("cs_active", 0)
        other = "fall" if edge == "rise" else "rise"
        here, there = (timing.sampling_margins(cap.channel(x["clk"]), lines_, e, cap.rate, cs_ch, act)
                       for e in (edge, other))
        margins = {p: {**here[p], "other_setup_s": there[p]["setup_s"], "other_hold_s": there[p]["hold_s"]}
                   for p in here}
    elif n is None:
        return False, {}, "nothing decoded as SPI on these pins"
    else:
        hexes = {pin: bytes(rev(int(v) & 0xFF) for fr in frs for v in fr).hex()
                 for pin, frs in _spi_lines(n).items()}
        # a line the test names that the decoder's reading left out (a data line of few changes, such as one held
        # high after a few bytes): read at the sampling edge the lines say, else the asked mode's, as given
        if edge is None and x.get("mode") is not None:
            edge = "rise" if (x["mode"] >> 1) == (x["mode"] & 1) else "fall"
        missing = [cap.channel(x[r]) for r in ("mosi", "miso") if x.get(r) and x[r] not in hexes]
        if missing and edge is not None:
            hexes.update(timing.spi_read(cap.channel(x["clk"]), missing, edge, cap.n_samples,
                                         lsb=x.get("bit_order", "msb") == "lsb"))
    if x.get("cs") and not any(x.get(f"{r}_bytes") == "" for r in ("mosi", "miso")):
        clk_, act_ = np.asarray(cap.channel(x["clk"]).edges, np.int64), x.get("cs_active", 0)
        if not len(clk_) or not np.any(cap.channel(x["cs"]).level_at(clk_) == act_):
            return False, {"bytes": hexes}, "SCK never moved while CS was active: nothing was sent"
    got = {"mode": n.metrics.get("mode") if n is not None else None, "bytes": hexes,
           "sck_hz": _burst_hz(cap.channel(x["clk"]), cap.rate)}
    if cs_sample_s is not None:
        got["cs_sample_s"] = cs_sample_s                # CS sampled coarser: its windows start a CS sample early
    if margins:
        got["margins"] = margins                          # per data line: setup / hold around the sampling edges
        # CPOL as the lines say it, else the asked mode's (no whole CS window in the window: CS already active as it
        # starts)
        cpol = m["cpol"] if m.get("cpol") is not None else x["mode"] >> 1
        got["modes"] = timing.spi_modes(cap.channel(x["clk"]), lines_, cpol, cap.rate, cap.n_samples, cs_ch, act,
                                        lsb=x.get("bit_order", "msb") == "lsb", edge_sample=x.get("edge_sample"))
        for mg in margins.values():                   # a hold under a sample: told as such, with the sample's length
            if mg["hold_s"] is not None and mg["hold_s"] < 1 / cap.rate:
                mg["hold_under_sample"] = True
                mg["sample_s"] = 1 / cap.rate
        got["modes_ok"] = [mm["mode"] for mm in got["modes"] if mm["readable"]]
    ok, why = True, []
    if line is not None:
        got.update(decoded_mode=got["mode"], mode=m["cpol"] * 2 + line["cpha"], cpol=m["cpol"],
                   cpha=line["cpha"], cpha_votes={k: {e: v[e] for e in ("after_leading", "after_trailing",
                                                                        "before_first")}
                                                  for k, v in m["lines"].items()})
        if len(set(m["cpol_votes"])) > 1:
            ok = False
            why.append(f"SCK's level when CS became active was {m['cpol_votes'].count(0)} times 0 and "
                       f"{m['cpol_votes'].count(1)} times 1")
    for role in ("mosi", "miso"):
        want = x.get(f"{role}_bytes")
        if want is not None and hexes.get(x.get(role)) != want.lower():
            ok = False
            why.append(f"{role} {hexes.get(x.get(role))} vs {want}")
    for pin, mg in margins.items():
        for k in ("setup", "hold"):
            lim = x.get(f"{k}_min_s")
            if lim is not None and mg[f"{k}_s"] is not None and mg[f"{k}_s"] < lim:
                ok = False
                why.append(f"{pin} {k} {mg[f'{k}_s'] * 1e9:.0f} ns at the sampling edges, want {lim * 1e9:.0f} ns")
    # a bound with nothing measured to hold to it is not one that holds
    open_ = [f"{k}_min_s: no {k} was measured" + ("" if x.get("cs") else " (it needs cs)") for k in ("setup", "hold")
             if x.get(f"{k}_min_s") is not None and all(mg[f"{k}_s"] is None for mg in margins.values())]
    if "modes" in got:
        # the modes a receiver reads the given bytes in (all the readable ones when no bytes are given): the mode
        # asked for must be one of them; more than one is a notice, not a failure
        want = {x[r]: x.get(f"{r}_bytes") for r in ("mosi", "miso") if x.get(r)}
        cands = [mm["mode"] for mm in got["modes"] if mm["readable"]
                 and all(w is None or mm["bytes"].get(pin) == w.lower() for pin, w in want.items())]
        got["mode_candidates"] = cands
        if len(cands) > 1:
            first = cap.channel(x["cs"]).edges
            got.setdefault("notices", []).append({"kind": "mode_ambiguous", "tick": int(first[0]) if len(first) else 0,
                                                  "candidates": cands})
        if x.get("mode") is not None and x["mode"] not in cands:
            ok = False
            why.append(f"mode {x['mode']} does not read it (it reads in {cands or 'no mode'}; its changes say mode "
                       f"{got['mode']})")
    elif x.get("mode") is not None and got["mode"] != x["mode"]:
        ok = False
        why.append(f"mode {got['mode']} vs {x['mode']}")
    if x.get("freq_hz") is not None and (got["sck_hz"] is None or abs(got["sck_hz"] / x["freq_hz"] - 1) > x["freq_rel"]):
        ok = False
        why.append(f"SCK {got['sck_hz'] and round(got['sck_hz'])} Hz vs {x['freq_hz']}")
    if x.get("cs"):
        cs_end = _level_at(cap.channel(x["cs"]), cap.n_samples - 1)
        got["cs_end"] = cs_end
        if cs_end == x.get("cs_active", 0):
            ok = False
            why.append(f"CS not {'low' if cs_end else 'high'} at the end")
        frames, outside, shortest, half, found = _spi_clocks(cap.channel(x["clk"]), cap.channel(x["cs"]),
                                                             cap.n_samples, x.get("cs_active", 0))
        got.setdefault("notices", []).extend(found)
        got.update(frame_bits=frames, sck_edges_outside_cs=outside, sck_shortest_s=shortest and shortest / cap.rate,
                   sck_half_period_s=half and half / cap.rate)
        want = x.get("bits")
        if want is not None:
            want = [want] * len(frames) if isinstance(want, int) else list(want)
            if frames != want:
                ok = False
                why.append(f"clocks while CS is active {frames}, want {want}")
        if shortest is not None and half and shortest < 0.5 * half:
            ok = False
            why.append(f"SCK held a level {shortest / cap.rate * 1e9:.0f} ns while CS was active, its half period "
                       f"{half / cap.rate * 1e9:.0f} ns: a glitch")
    if ok and open_:
        return None, got, "; ".join(open_)
    return ok, got, "; ".join(why)


def check_protocol(cap, x):
    """A protocol of one's own (declared in a definitions directory: wireskein.plugins) on a bus with the given pins: its messages in order, each
    compared on the keys the expectation gives, and its checks."""
    from . import plugins as P
    from ._engine import export
    if x.get("bus") is None:
        return _declared_protocol(cap, x)
    proto = P.protocols().get(x["name"])
    if proto is None:
        return False, {}, f"no protocol named {x['name']!r} (declare it in a definitions directory: wireskein.plugins.add_definitions)"
    if x["bus"] not in proto.over:
        return False, {}, f"{x['name']} rides on {', '.join(proto.over)}, not {x['bus']}"
    if x["bus"] == "uart_pair":
        return _pair_protocol(cap, x, proto)
    pins = {p: {"protocol": x["bus"], "role": r, **({"baud": x["baud"]} if x.get("baud") else {})}
            for r, p in x["roles"].items()}
    res = _decode(cap, {"protocols": [x["bus"]], "pins": pins}, foreign=True)
    n = _best(res, x["bus"], {r: p for r, p in x["roles"].items()})
    if n is None:
        return False, {}, f"nothing decoded as {x['bus']} on these pins"
    from . import _engines
    m = _engines.upper_of(n, float(cap.rate), res.hints, res.claims).user.get(x["name"]) or {}
    got = {"messages": list(m.get("messages", [])), "checks_passed": m.get("checks_passed", 0),
           "checks_failed": m.get("checks_failed", 0)}
    if "error" in m:
        return False, got, f"{x['name']} failed: {m['error']}"
    return _compare_messages(x, got)


def _pair_protocol(cap, x, proto):
    """A protocol on two UART lines read as a pair (bus "uart_pair", roles {"a": pin, "b": pin}): each line decoded
    as UART, the two paired whatever the pairing's own score (the pins are given), the protocol read on them."""
    from ._engine import duplex
    roles = x["roles"]
    if set(roles) != {"a", "b"}:
        return False, {}, f"uart_pair takes roles a and b, not {sorted(roles)}"
    pins = {p: {"protocol": "uart", "role": "data", **({"baud": x["baud"]} if x.get("baud") else {})}
            for p in roles.values()}
    res = _decode(cap, {"protocols": ["uart"], "pins": pins}, foreign=True)
    na, nb = (_uart_node(_best(res, "uart", {"data": roles[k]}), float(cap.rate)) for k in ("a", "b"))
    if na is None or nb is None:
        return False, {}, "nothing decoded as uart on " + ", ".join(roles[k] for k, n in (("a", na), ("b", nb)) if n is None)
    ma, mb = duplex.messages(na), duplex.messages(nb)
    d = duplex.Duplex(roles["a"], roles["b"], sorted(ma + mb, key=lambda m: m.t0))
    host = duplex.Node("uart_duplex", {}, dict(roles), None, {})
    (child,) = duplex.user_protocols(d, host, float(cap.rate), only=x["name"]) or (None,)
    msgs = list(child.output.items) if child is not None else []
    m = child.metrics if child is not None else {"checks_passed": 0, "checks_failed": 0}
    got = {"messages": msgs, "checks_passed": m.get("checks_passed", 0), "checks_failed": m.get("checks_failed", 0)}
    if "error" in m:
        return False, got, f"{x['name']} failed: {m['error']}"
    return _compare_messages(x, got)


def _compare_messages(x, got):
    """check_protocol's verdict on the messages and checks a protocol gave."""
    msgs = got["messages"]
    ok, why = True, []
    if got["checks_failed"] > x.get("checks_failed_max", 0):
        ok = False
        why.append(f"{got['checks_failed']} of its checks failed (at most {x.get('checks_failed_max', 0)})")
    want = x.get("messages")
    if want is not None:
        for i, w in enumerate(want):
            g = msgs[i] if i < len(msgs) else None
            if g is None or any(g.get(k) != v for k, v in w.items()):
                ok = False
                why.append(f"message #{i}: want {w}, got " + (str({k: g.get(k) for k in w}) if g else "none"))
                break
        if ok and len(msgs) != len(want):
            ok = False
            why.append(f"{len(msgs)} messages, want {len(want)}")
    elif not msgs:
        ok = False
        why.append(f"no {x['name']} message")
    return ok, got, "; ".join(why)


def _declared_protocol(cap, x):
    """A protocol of its own on the wire, declared (WireSkein's decl/): the pins
    decoded as it, its frames (each frame's own checks counted) compared as check_protocol's messages."""
    from ._engine import export
    pins = {p: {"protocol": x["name"], "role": r, **({"baud": x["baud"]} if x.get("baud") else {})}
            for r, p in x["roles"].items()}
    res = _decode(cap, {"protocols": [x["name"]], "pins": pins})
    n = _best(res, x["name"], dict(x["roles"]))
    if n is None:
        return False, {}, f"nothing decoded as {x['name']} on these pins (is its definition added?)"
    recs = [r for r in (n.output.items or []) if isinstance(r, dict)]
    frames = [f for f in export.layers_of(n).get("frames", export.layers_of(n).get("packets", []))]
    got = {"messages": frames, "checks_passed": sum(bool(r.get("ok")) for r in recs),
           "checks_failed": sum(not r.get("ok", True) for r in recs)}
    return _compare_messages(x, got)


def _spi_clocks(sck, cs, n: int, active: int) -> tuple:
    """Per window of CS active: the clocks in it (SCK edges / 2); SCK edges while CS is inactive; the shortest SCK
    level inside the windows (from one SCK edge to the next) and the median of those levels (the half period); the
    notices (sck_outside_cs at the first edge of each inactive stretch that has some, empty_cs_window)."""
    marks = np.concatenate(([0], cs.edges, [n]))
    lv = cs.initial
    frames, outside, levels, found = [], 0, [], []
    for a, b in zip(marks[:-1], marks[1:]):
        e = sck.edges[(sck.edges > a) & (sck.edges < b)]
        if lv == active:
            frames.append(int(len(e) // 2))
            if len(e) > 1:
                levels.append(np.diff(e))
            if not len(e) and a > 0:
                found.append({"kind": "empty_cs_window", "tick": int(a), "length_ticks": int(b - a)})
        elif len(e):
            outside += int(len(e))
            found.append({"kind": "sck_outside_cs", "tick": int(e[0]), "count": int(len(e))})
        lv ^= 1
    if not levels:
        return frames, outside, None, None, found
    allv = np.concatenate(levels)
    return frames, outside, int(allv.min()), float(np.median(allv)), found


def _verdicts(parts: list[tuple[bool | None, str]]) -> tuple[bool | None, str]:
    """One verdict from several: any broken limit fails, else any undecided one leaves the check unchecked."""
    bad = [w for v, w in parts if v is False]
    if bad:
        return False, "; ".join(bad)
    open_ = [w for v, w in parts if v is None]
    return (None, "; ".join(open_)) if open_ else (True, "")


def _limit_of(name: str, ticks: list[tuple[int, int]], res: int, lo: float | None, hi: float | None, rate: float):
    """Every instance of a time (tick, length) against [lo, hi] seconds: the worst one decides."""
    v = np.array([d for _, d in ticks], np.float64)
    at = np.array([t for t, _ in ticks], np.float64)
    out = []
    if lo is not None:
        k = int(np.argmin(v))
        j = timing.judge(v[k], res, lo=lo * rate)
        out.append((j, f"{name} {_si(v[k] / rate)} {'<' if j is False else 'near'} {_si(lo)} at {_si(at[k] / rate)}"))
    if hi is not None:
        k = int(np.argmax(v))
        j = timing.judge(v[k], res, hi=hi * rate)
        out.append((j, f"{name} {_si(v[k] / rate)} {'>' if j is False else 'near'} {_si(hi)} at {_si(at[k] / rate)}"))
    return out


def _not_before(name: str, ticks: list[tuple[int, int]], slack: float, rate: float):
    """A time that is to be 0 or more: the two ends of 0 in one sample, as a UART that switches DE itself has them, are
    in order (nothing on the lines says otherwise); more than `slack` ticks the other way round are not."""
    t, v = min(ticks, key=lambda q: q[1])
    return v >= -slack, f"{name} {_si(v / rate)} < {_si(0.0)} at {_si(t / rate)}"


def _bits_of(name: str, frames: list[dict], key: str, least: float, res: int, rate: float):
    """A length a UART counts in whole bits, in the frame's own (its sync field's): one a quarter of a bit short of
    the count, or less than the samples tell, has it (edges move by that much on a bus; no UART sends 12.8 bits)."""
    n = [f[key] / f["bit_ticks"] for f in frames]
    k = min(range(len(n)), key=n.__getitem__)
    margin = max(0.25, res * (1 + n[k] / 8) / frames[k]["bit_ticks"])
    return n[k] >= least - margin, f"{name} {n[k]:.4g} bits < {least:.4g} at {_si(frames[k]['t'] / rate)}"


def _si(s: float) -> str:
    a = abs(s)
    for unit, f in (("s", 1), ("ms", 1e3), ("us", 1e6), ("ns", 1e9)):
        if a >= 1 / f or unit == "ns":
            return f"{s * f:.4g} {unit}"


def _times(ticks: list[tuple[int, int]], rate: float) -> dict:
    v = np.array([d for _, d in ticks], np.float64)
    if len(v) == 0:
        return {"count": 0}
    return {"count": int(len(v)), "min_s": float(v.min()) / rate, "max_s": float(v.max()) / rate,
            "median_s": float(np.median(v)) / rate}


def check_phase(cap, x):
    a, b = _ch(cap, x["a"]), _ch(cap, x["b"])
    if a is None or b is None:
        return None, {}, "pins not captured"
    p = timing.phase(a, b, cap.rate, x.get("edge", "rise"))
    deg = p.pop("deg", None)
    if not p["pairs"]:
        return False, p, f"no {x['b']} edge within a period after {x['a']}'s"
    parts = []
    if x.get("phase_deg") is not None:
        dev = np.abs([timing.circular_diff(float(d), x["phase_deg"]) for d in deg])
        k = int(np.argmax(dev))
        j = timing.judge(float(dev[k]), p["resolution_deg"], hi=x["phase_abs_deg"])
        parts.append((j, f"phase {deg[k]:.2f} deg vs {x['phase_deg']} +- {x['phase_abs_deg']} "
                         f"(resolution {p['resolution_deg']:.2f} deg)"))
    if x.get("freq_hz") is not None:
        for k in ("freq_hz", "freq_b_hz"):
            err = p[k] / x["freq_hz"] - 1
            parts.append((abs(err) <= x["freq_rel"], f"{x['a' if k == 'freq_hz' else 'b']} {p[k]:.2f} Hz is "
                                                     f"{err * 100:+.2f}% off"))
    if not parts:
        return MEASURED, p, ""
    ok, why = _verdicts(parts)
    return ok, p, why


def check_skew(cap, x):
    a, b = _ch(cap, x["a"]), _ch(cap, x["b"])
    if a is None or b is None:
        return None, {}, "pins not captured"
    r = timing.skew(a, b, cap.rate, x.get("edge", "both"), cap.n_samples)
    d = r["delays"].astype(np.float64)
    res = timing.res_of(a, b)
    got = {"pairs": int(len(d)), "unpaired_a": r["unpaired_a"], "unpaired_b": r["unpaired_b"],
           "resolution_s": res / cap.rate}
    if len(d):
        got.update(min_s=float(d.min()) / cap.rate, max_s=float(d.max()) / cap.rate,
                   median_s=float(np.median(d)) / cap.rate)
    if not len(d):
        return False, got, f"no edge of {x['b']} near {x['a']}'s"
    parts = []
    if r["unpaired_a"] or r["unpaired_b"]:
        parts.append((False, f"{r['unpaired_a']} edges of {x['a']} and {r['unpaired_b']} of {x['b']} without a partner"))
    want = x.get("delay_s", 0.0) * cap.rate
    dev = np.abs(d - want)
    k = int(np.argmax(dev))
    parts.append((timing.judge(float(dev[k]), res, hi=x["delay_abs_s"] * cap.rate),
                  f"{x['b']} {_si(d[k] / cap.rate)} after {x['a']} vs {_si(x.get('delay_s', 0.0))} +- {_si(x['delay_abs_s'])}"))
    ok, why = _verdicts(parts)
    return ok, got, why


def check_dead_time(cap, x):
    hi, lo = _ch(cap, x["hi"]), _ch(cap, x["lo"])
    if hi is None or lo is None:
        return None, {}, "pins not captured"
    r = timing.dead_time(hi, lo, cap.n_samples, x.get("active", 1))
    res = timing.res_of(hi, lo)
    got = {"hi_to_lo": _times(r["hi_to_lo"], cap.rate), "lo_to_hi": _times(r["lo_to_hi"], cap.rate),
           "overlaps": _times(r["overlaps"], cap.rate), "resolution_s": res / cap.rate}
    if not r["hi_to_lo"] and not r["lo_to_hi"] and not r["overlaps"]:
        return False, got, "the outputs never switched from one to the other"
    parts = []
    if r["overlaps"] and not x.get("allow_overlap"):
        t, ln = max(r["overlaps"], key=lambda o: o[1])
        parts.append((False, f"both on {len(r['overlaps'])} times, longest {_si(ln / cap.rate)} at {_si(t / cap.rate)}"))
    for side in ("hi_to_lo", "lo_to_hi"):
        if r[side]:
            # both directions' limits and this direction's own (an asymmetric dead time) apply alike
            parts += _limit_of(side, r[side], res, x.get("dead_min_s"), x.get("dead_max_s"), cap.rate)
            parts += _limit_of(side, r[side], res, x.get(f"{side}_min_s"), x.get(f"{side}_max_s"), cap.rate)
        elif x.get(f"{side}_min_s") is not None or x.get(f"{side}_max_s") is not None:
            parts.append((None, f"{side}: never switched that way, its limits are not judged"))
    if not parts:
        return MEASURED, got, ""
    ok, why = _verdicts(parts)
    return ok, got, why


def check_i2c_timing(cap, x):
    scl, sda = _ch(cap, x["scl"]), _ch(cap, x["sda"])
    if scl is None or sda is None:
        return None, {}, "pins not captured"
    lim = {k: list(v) for k, v in (timing.I2C_MODES[x["mode"]] if x.get("mode") else {}).items()}
    for k, v in (x.get("limits") or {}).items():          # "t_low_min_s", "t_vd_dat_max_s", "f_scl_max_hz"
        name, side, _ = k.rsplit("_", 2)
        lim.setdefault(name, [None, None])[side == "max"] = v
    r = timing.i2c_times(scl, sda, cap.n_samples)
    res = timing.res_of(scl, sda)
    got = {k: _times(r[k], cap.rate) for k in timing.I2C_TIMES}
    got["resolution_s"] = res / cap.rate
    per = np.array([d for _, d in r["periods"]], np.float64)
    if len(per):
        got["f_scl"] = {"count": int(len(per)), "max_hz": cap.rate / float(per.min()),
                        "median_hz": cap.rate / float(np.median(per))}
    if not r["t_low"]:
        return None, got, "no clock pulse inside a transaction"
    parts = []
    for k, (lo, hi) in lim.items():
        if k == "f_scl":
            if hi is not None and len(per):
                at = r["periods"][int(np.argmin(per))][0]
                j = timing.judge(float(per.min()), res, lo=cap.rate / hi)
                parts.append((j, f"SCL {cap.rate / float(per.min()) / 1e3:.4g} kHz {'>' if j is False else 'near'} "
                                 f"{hi / 1e3:.4g} kHz at {_si(at / cap.rate)}"))
        elif r.get(k):
            parts += _limit_of(k, r[k], res, lo, hi, cap.rate)
        elif any(v is not None and q[:-6] == k for q, v in (x.get("limits") or {}).items()):
            parts.append((None, f"{k}: none on the bus, its limit is not judged"))
    ok, why = _verdicts(parts)
    return ok, got, why


def _hexes(v) -> list[str] | None:
    if v is None:
        return None
    return [h.lower() for h in ([v] if isinstance(v, str) else v)]


def _seq_diff(name: str, want: list, got: list) -> tuple[bool, str]:
    if want == got:
        return True, ""
    i = next((k for k, (a, b) in enumerate(zip(want, got)) if a != b), min(len(want), len(got)))
    return False, (f"{name}: {len(want)} expected, {len(got)} read; #{i} want "
                   f"{want[i] if i < len(want) else '-'}, got {got[i] if i < len(got) else '-'}")


def check_rgb_led(cap, x):
    ch = _ch(cap, x["pin"])
    if ch is None:
        return None, {}, "pin not captured"
    rate = float(cap.rate)
    limits = [tuple(None if x.get(f"{k}_{m}_s") is None else x[f"{k}_{m}_s"] * rate for m in ("min", "max"))
              for k in ("t0h", "t1h")]
    r = pulsecode.rgb_led(ch, cap.n_samples, cap.rate, limits)
    res = ch.step
    got = {"frames": [f["data"] for f in r["frames"]], "bits": [f["bits"] for f in r["frames"]],
           **{k: _times(r[k], cap.rate) for k in ("t0h", "t1h", "period", "resets", "pauses")},
           "resolution_s": res / cap.rate}
    if not r["frames"]:
        return False, got, "no pulses"
    parts = []
    want = _hexes(x.get("data"))
    if want is not None:
        parts.append(_seq_diff("frames", want, got["frames"]))
    cut = [i for i, f in enumerate(r["frames"]) if f["leftover_bits"]]
    if cut:
        parts.append((False, f"frames {cut} end {[r['frames'][i]['leftover_bits'] for i in cut]} bits after a byte"))
    for k in ("t0h", "t1h", "period"):
        lo, hi = x.get(f"{k}_min_s"), x.get(f"{k}_max_s")
        if r[k] and (lo is not None or hi is not None):
            parts += _limit_of(k.upper() if k != "period" else "bit period", r[k], res, lo, hi, cap.rate)
    if x.get("reset_min_s") is not None:
        if r["resets"]:
            parts += _limit_of("reset", r["resets"], res, x["reset_min_s"], None, cap.rate)
        tail = r.get("tail_low")
        if tail is None or timing.judge(tail[1], res, lo=x["reset_min_s"] * cap.rate) is not True:
            parts.append((None, f"the window ends {_si((tail[1] if tail else 0) / cap.rate)} after the last frame, "
                                f"before a reset of {_si(x['reset_min_s'])} latched it"))
    safe = x.get("latch_safe_s", 280e-6)
    got["notices"] = [{"kind": "latch_short", "tick": t, "length_ticks": n, "safe_ticks": int(round(safe * cap.rate))}
                      for t, n in r["resets"] if safe and n < safe * cap.rate
                      and (x.get("reset_min_s") is None or n >= x["reset_min_s"] * cap.rate)]
    ok, why = _verdicts(parts)
    return ok, got, why


def check_onewire(cap, x):
    ch = _ch(cap, x["pin"])
    if ch is None:
        return None, {}, "pin not captured"
    sp = pulsecode.ONEWIRE[x.get("speed", "standard")]
    r = pulsecode.onewire(ch, cap.n_samples, cap.rate, x.get("speed", "standard"))
    res = ch.step
    rs = r["resets"]
    got = {"data": [z["data"] for z in rs], "presence": [z["presence"] for z in rs],
           **{k: _times(r[k], cap.rate) for k in ("low_0", "low_1", "slot", "recovery")},
           "reset": _times([(z["t"], z["reset"]) for z in rs], cap.rate),
           "wait": _times([(z["t"], z["wait"]) for z in rs if z["presence"]], cap.rate),
           "presence_low": _times([(z["t"], z["presence_low"]) for z in rs if z["presence"]], cap.rate),
           "slots_before_reset": r["before_reset"], "resolution_s": res / cap.rate}
    if not rs:
        return False, got, "no reset pulse"
    parts = []
    want = _hexes(x.get("data"))
    if want is not None:
        parts.append(_seq_diff("data after each reset", want, got["data"]))
    cut = [i for i, z in enumerate(rs) if z["leftover_bits"]]
    if cut:
        parts.append((False, f"after resets {cut}, {[rs[i]['leftover_bits'] for i in cut]} bits after a byte"))
    if x.get("presence") is not None:
        bad = [i for i, z in enumerate(rs) if z["presence"] != x["presence"]]
        if bad:
            parts.append((False, f"resets {bad} {'without' if x['presence'] else 'with'} a presence pulse"))
    parts += _limit_of("reset", [(z["t"], z["reset"]) for z in rs], res, *sp["reset"], cap.rate)
    pres = [z for z in rs if z["presence"]]
    if pres:
        parts += _limit_of("presence wait", [(z["t"], z["wait"]) for z in pres], res, *sp["wait"], cap.rate)
        parts += _limit_of("presence", [(z["t"], z["presence_low"]) for z in pres], res, *sp["presence"], cap.rate)
    for k, name in (("slot", "slot"), ("recovery", "recovery"), ("low_0", "0 low"), ("low_1", "1 low")):
        if r[k]:
            parts += _limit_of(name, r[k], res, *sp[k], cap.rate)
    ok, why = _verdicts(parts)
    return ok, got, why


def _ir_frame(f: dict) -> dict:
    return {"repeat": True} if f.get("repeat") else {k: f.get(k) for k in ("addr", "cmd")}


def check_ir(cap, x):
    ch = _ch(cap, x["pin"])
    if ch is None:
        return None, {}, "pin not captured"
    if x.get("protocol", "nec") != "nec":
        return None, {}, f"IR protocol {x['protocol']!r} not known (nec)"
    r = pulsecode.nec(ch, cap.n_samples, cap.rate)
    res = ch.step
    keys = ("leader", "space", "repeat_space", "mark", "space_0", "space_1")
    got = {"frames": [_ir_frame(f) for f in r["frames"]], "carrier_hz": r.get("carrier_hz"),
           "carrier_duty": r.get("carrier_duty"), **{k: _times(r[k], cap.rate) for k in keys},
           "resolution_s": res / cap.rate}
    if not r["frames"]:
        return False, got, "no NEC frame"
    parts = []
    if x.get("frames") is not None:
        want = [{"repeat": True} if f.get("repeat") else {"addr": f["addr"], "cmd": f["cmd"]} for f in x["frames"]]
        parts.append(_seq_diff("frames", want, got["frames"]))
    bad = [i for i, f in enumerate(r["frames"]) if not f.get("repeat") and not f.get("cmd_ok", False)]
    if bad:
        parts.append((False, f"frames {bad}: the command's inverse does not match (or fewer than 32 bits)"))
    if x.get("carrier_hz") is not None:
        c = r.get("carrier_hz")
        parts.append((c is not None and abs(c / x["carrier_hz"] - 1) <= x["carrier_rel"],
                      f"carrier {c and round(c)} Hz vs {x['carrier_hz']}" if c else "no carrier (a demodulated line?)"))
    tol = x.get("timing_rel")
    if tol is not None:
        for k in keys:
            if r[k]:
                nom = pulsecode.NEC[k]
                parts += _limit_of(k, r[k], res, nom * (1 - tol), nom * (1 + tol), cap.rate)
    ok, why = _verdicts(parts)
    return ok, got, why


LIN_CLASSIC_IDS = (0x3C, 0x3D)          # diagnostic frames keep the classic checksum in LIN 2.x


def check_lin(cap, x):
    ch = _ch(cap, x["pin"])
    if ch is None:
        return None, {}, "pin not captured"
    r = periph.lin(ch, cap.n_samples, cap.rate, x["baud"], min(11.0, x["break_min_bits"]))
    u0 = cap.rate / x["baud"]
    fr = [f for f in r["frames"] if "pid" in f]
    got = {"frames": [{"id": f["id"], "data": f.get("data")} for f in fr],
           "baud": [cap.rate / f["bit_ticks"] for f in fr],
           "break_bits": [f["break"] / f["bit_ticks"] for f in fr],
           "delimiter_bits": [f["delimiter"] / f["bit_ticks"] for f in fr],
           "checksum_model": [f.get("checksum_model") for f in fr]}
    if not fr:
        return False, got, "no LIN frame (a break and two characters)"
    parts = []
    if x.get("frames") is not None:
        want = [{"id": f["id"], "data": f["data"].lower()} for f in x["frames"]]
        parts.append(_seq_diff("frames", want, got["frames"]))
    for i, f in enumerate(fr):
        bad = []
        if f["sync"] != 0x55:
            bad.append(f"sync 0x{f['sync']:02x}")
        if not f["pid_ok"]:
            bad.append(f"identifier 0x{f['pid']:02x} with wrong parity")
        if not f["framing_ok"]:
            bad.append("a framing error")
        if "checksum" in f:
            model = x.get("checksum", "auto")
            if model == "auto":
                model = "classic" if f["id"] in LIN_CLASSIC_IDS else "enhanced"
            if f["checksum_model"] != model:
                bad.append(f"checksum 0x{f['checksum']:02x} is not the {model} one")
        if bad:
            parts.append((False, f"frame #{i} (id 0x{f['id']:02x}): " + ", ".join(bad)))
    res = ch.step
    parts.append(_bits_of("break", fr, "break", x["break_min_bits"], res, cap.rate))
    parts.append(_bits_of("break delimiter", fr, "delimiter", 1, res, cap.rate))
    if x.get("baud_rel") is not None:
        for f in fr:
            err = f["bit_ticks"] / u0 - 1
            j = timing.judge(abs(err), res / (8 * f["bit_ticks"]), hi=x["baud_rel"])
            if j is not True:
                parts.append((j, f"frame at {_si(f['t'] / cap.rate)}: {cap.rate / f['bit_ticks']:.1f} baud "
                                 f"({err * 100:+.2f}%) from its sync field"))
    ok, why = _verdicts(parts)
    return ok, got, why


def check_i2s(cap, x):
    chs = [_ch(cap, x[k]) for k in ("bclk", "ws", "sd")]
    if any(c is None for c in chs):
        return None, {}, "pins not captured"
    r = periph.i2s(*chs, cap.n_samples, cap.rate, x.get("format", "i2s"), x.get("bits"), x.get("left_ws"))
    got = {k: r.get(k) for k in ("slot_bits", "fs_hz", "bclk_hz", "ws_changes_bclk_low", "sd_changes_bclk_low")}
    got["frames"] = len(r["frames"])
    got["first"] = [[f["left"], f["right"]] for f in r["frames"][:8]]
    if not r["frames"]:
        return False, got, "no whole left / right pair"
    parts = []
    if x.get("slot_bits") is not None and r["slot_bits"] != x["slot_bits"]:
        parts.append((False, f"{r['slot_bits']} BCLKs a slot, want {x['slot_bits']}"))
    if x.get("fs_hz") is not None:
        fs = r.get("fs_hz")
        parts.append((fs is not None and abs(fs / x["fs_hz"] - 1) <= x["fs_rel"],
                      f"sample rate {fs and round(fs, 1)} Hz vs {x['fs_hz']}"))
    if x.get("samples") is not None:
        want = [list(v) for v in x["samples"]]
        seq = [[f["left"], f["right"]] for f in r["frames"]]
        hit = next((i for i in range(len(seq) - len(want) + 1) if seq[i:i + len(want)] == want), None)
        if hit is None:
            parts.append((False, f"the {len(want)} samples are not in the {len(seq)} read (first read {seq[:4]})"))
        else:
            got["samples_at"] = hit
    ok, why = _verdicts(parts)
    asked = any(x.get(k) is not None for k in ("slot_bits", "fs_hz", "samples"))
    return (ok if asked or ok is not True else MEASURED), got, why


def check_spdif(cap, x):
    """S/PDIF on one line (runlog.spdif): the subframes in order, the audio and channel status expected, the rate."""
    from ._engine import spdif
    ch = _ch(cap, x["pin"])
    if ch is None:
        return None, {}, "pin not captured"
    sf = spdif.subframes(np.asarray(ch.edges, np.int64))
    got = {"subframes": len(sf)}
    if len(sf) < 2:
        return False, got, "no S/PDIF subframes read"
    span = float(np.median([f["e"] - f["s"] for f in sf]))
    got["fs_hz"] = float(cap.rate) / (2 * span)
    chan = ["B" if f["preamble"] == "W" else "A" for f in sf]
    # the order: by turns, none missing (one subframe's time apart), B every 192 frames; parity
    errors = []
    for i in range(1, len(sf)):
        gap = (sf[i]["s"] - sf[i - 1]["s"]) / span
        if abs(gap - 1) > 0.25:
            errors.append(("missing", sf[i]["s"]))
        elif chan[i] == chan[i - 1]:
            errors.append(("out of turn", sf[i]["s"]))
    starts = [i for i, f in enumerate(sf) if f["preamble"] == "B"]
    for a, b in zip(starts, starts[1:]):
        frames = sum(1 for c in chan[a:b] if c == "A")
        if frames != 192:
            errors.append((f"a block of {frames} frames", sf[a]["s"]))
    errors += [("parity", f["s"]) for f in sf if not f["ok"]]
    got.update(blocks=len(starts), errors=len(errors), parity_errors=sum(1 for e in errors if e[0] == "parity"),
               first_errors=[{"kind": k, "t_s": t / float(cap.rate)} for k, t in errors[:5]])
    parts = []
    if len(errors) > x.get("errors_max", 0):
        k, t = errors[0]
        parts.append((False, f"{len(errors)} subframes out of order or failing parity (at most "
                             f"{x.get('errors_max', 0)}): first {k} at {_si(t / float(cap.rate))}"))
    vals = {c: [f["audio"] for f, cc in zip(sf, chan) if cc == c and f["ok"]] for c in ("A", "B")}
    got["audio"] = {c: v[:4] for c, v in vals.items()}
    for c, want in (x.get("audio") or {}).items():
        have = vals.get(c, [])
        if isinstance(want, (list, tuple)):
            want = list(want)
            hit = any(have[i:i + len(want)] == want for i in range(len(have) - len(want) + 1))
            if not hit:
                parts.append((False, f"channel {c}: {want[:4]}... not in a row among the {len(have)} read"))
        else:
            bad = [v for v in have if v != want]
            if not have or bad:
                parts.append((False, f"channel {c}: {len(bad)} of {len(have)} samples not {want:#x}"
                                     + (f" (first {bad[0]:#x})" if bad else "")))
    # the channel status: the C bits of each whole block's first 32 frames, per channel
    status = {"A": [], "B": []}
    for a in starts:
        bits = {"A": [], "B": []}
        for f, c in zip(sf[a:], chan[a:]):
            if len(bits[c]) < 32:
                bits[c].append(f["c"])
            if len(bits["A"]) >= 32 and len(bits["B"]) >= 32:
                break
        for c in ("A", "B"):
            if len(bits[c]) == 32:
                status[c].append(sum(b << k for k, b in enumerate(bits[c])))
    got["status"] = {c: [f"{v:#010x}" for v in sorted(set(v))] for c, v in status.items()}
    for c, want in (("A", x.get("status")), ("B", x.get("status_b") if x.get("status_b") is not None else x.get("status"))):
        if want is None:
            continue
        have = status[c]
        if not have:
            parts.append((False, f"channel {c}: no whole block's channel status read"))
        elif any(v != want for v in have):
            bad = next(v for v in have if v != want)
            parts.append((False, f"channel {c}: channel status {bad:#010x}, want {want:#010x}"))
    if x.get("fs_hz") is not None:
        parts.append((abs(got["fs_hz"] / x["fs_hz"] - 1) <= x.get("fs_rel", 0.01),
                      f"frame rate {got['fs_hz']:.1f} Hz vs {x['fs_hz']}"))
    ok, why = _verdicts(parts)
    asked = any(x.get(k) is not None for k in ("audio", "status", "status_b", "fs_hz"))
    return (ok if asked or ok is not True else MEASURED), got, why


def check_quadrature(cap, x):
    a, b = _ch(cap, x["a"]), _ch(cap, x["b"])
    if a is None or b is None:
        return None, {}, "pins not captured"
    r = periph.quadrature(a, b, cap.n_samples)
    got = {**r, "min_step_s": r["min_step_ticks"] / cap.rate if r["min_step_ticks"] is not None else None}
    got["error_at"] = [t / cap.rate for t in r["error_at"]]
    parts = []
    if x.get("errors_max") is not None and r["errors"] > x["errors_max"]:
        parts.append((False, f"{r['errors']} times both lines changed at once (first at {_si(got['error_at'][0])})"))
    if x.get("steps") is not None and r["steps"] != x["steps"]:
        parts.append((False, f"{r['steps']} steps, want {x['steps']}"))
    if x.get("cycles") is not None and r["steps"] != 4 * x["cycles"]:
        parts.append((False, f"{r['steps'] / 4:g} cycles, want {x['cycles']}"))
    if x.get("direction") == "forward" and (r["backward"] or not r["forward"]):
        parts.append((False, f"{r['backward']} steps backward, {r['forward']} forward"))
    if x.get("direction") == "backward" and (r["forward"] or not r["backward"]):
        parts.append((False, f"{r['forward']} steps forward, {r['backward']} backward"))
    ok, why = _verdicts(parts)
    asked = any(x.get(k) is not None for k in ("steps", "cycles", "direction", "errors_max"))
    return (ok if asked or ok is not True else MEASURED), got, why


def _sd_row(c: dict) -> dict:
    out = {"cmd": c["cmd"], "acmd": c["acmd"], "arg": c["arg"], "r1": c.get("r1")}
    if "resp" in c:
        out["resp"] = c["resp"]
    if "blocks" in c:
        out["data"] = [b.get("data") for b in c["blocks"]]
    return out


def _sd_name(c: dict) -> str:
    return f"{'ACMD' if c.get('acmd') else 'CMD'}{c.get('cmd')}"


def check_sd_spi(cap, x):
    pins = {k: _ch(cap, x[k]) for k in ("clk", "mosi", "miso") if x.get(k)}
    cs = _ch(cap, x["cs"]) if x.get("cs") else None
    if len(pins) < 3 or (x.get("cs") and cs is None):
        return None, {}, "pins not captured"
    mode = x.get("mode")
    if mode is None:
        m = timing.spi_mode(pins["clk"], [pins["mosi"], pins["miso"]], cap.n_samples, cs, x.get("cs_active", 0))
        line = next((v for v in m.get("lines", {}).values() if v["cpha"] is not None), None)
        if line is None:
            return None, {}, "the SPI mode is not on the lines: give mode="
        mode = m["cpol"] * 2 + line["cpha"]
    rows = periph.spi_bytes(pins["clk"], pins["mosi"], pins["miso"], cap.n_samples, mode, cs, x.get("cs_active", 0))
    r = periph.sd_spi(rows)
    cmds = r["commands"]
    got = {"mode": mode, "bytes": len(rows), "commands": [{**_sd_row(c), "t_s": c["t"] / cap.rate,
                                                           **{k: c[k] for k in ("ncr", "crc_ok", "busy_bytes")
                                                              if k in c}} for c in cmds]}
    if not cmds:
        return False, got, "no SD command on MOSI"
    parts = []
    if x.get("commands") is not None:
        want = [{"acmd": False, **w} if "cmd" in w else w for w in x["commands"]]
        rows_ = [_sd_row(c) for c in cmds]
        parts.append(_seq_diff("commands", want, [{k: g.get(k) for k in w} for w, g in zip(want, rows_)]
                               + rows_[len(want):]))
    for c in cmds:
        at = f"{_sd_name(c)} at {_si(c['t'] / cap.rate)}"
        if c.get("r1") is None:
            parts.append((False, f"{at}: no R1 within {x.get('ncr_max_bytes', 8)} bytes"))
        elif c.get("ncr", 0) > x.get("ncr_max_bytes", 8):
            parts.append((False, f"{at}: R1 after {c['ncr']} bytes"))
        if not c["end_bit"]:
            parts.append((False, f"{at}: the end bit is 0"))
        if c["cmd"] in (0, 8) and not c["acmd"] and not c["crc_ok"]:
            parts.append((False, f"{at}: a wrong CRC7 (CMD0 and CMD8 need it)"))
        for b in c.get("blocks", []):
            if c["cmd"] not in periph.SD_WRITE and b.get("crc_ok") is False:
                parts.append((False, f"{at}: the card's block at {_si(b['t'] / cap.rate)} has a wrong CRC16"))
    ok, why = _verdicts(parts)
    return ok, got, why


def _uart_rx(ch: Channel, n: int, u: float, idle: int, bits: int, parity: str, stop: float) -> dict:
    """A receiver at a given bit time: each character starts at the first edge
    leaving idle after the middle of the previous one's first stop bit, and its
    bits are sampled at their middles.

    The window may open inside a character, so reading starts only once the
    receiver is in step: after an idle gap of a whole character; or, when no
    such gap comes later in the window (a back-to-back stream with little idle
    at the start), at a start edge from which the characters that follow keep
    valid stop (and parity) bits (LOOKAHEAD of them, or all up to the end of
    the window). A gap is preferred because regular data can keep valid stop
    bits for a while from a wrong edge. Characters
    before that are lead-in, a character the window ends inside is cut; neither
    counts as an error. After a framing error the receiver gets in step again
    the same way, so one disturbance counts once (characters skipped meanwhile
    are resync_skipped)."""
    e = ch.edges
    after = ch.initial ^ ((np.arange(len(e)) + 1) & 1)          # level after each edge
    act = e[after != idle]
    npar = 0 if parity == "none" else 1
    L = 1 + bits + npar + int(np.ceil(stop))
    first_stop = 1 + bits + npar
    gap = L * u

    def frame(st: int):
        b = ch.level_at((st + (np.arange(L) + 0.5) * u).astype(np.int64)).astype(np.int64)
        if idle == 0:
            b = 1 - b
        value = int((b[1:1 + bits] << np.arange(bits)).sum())
        stop_ok = bool(b[0] == 0 and b[first_stop] == 1 and (stop < 2 or b[first_stop + 1] == 1))
        par_ok = True
        if npar:
            ones = int(b[1:1 + bits].sum()) + int(b[1 + bits])
            par_ok = (ones % 2 == 0) if parity == "even" else (ones % 2 == 1)
        return value, stop_ok, par_ok

    def next_start(i: int, st: int) -> int:
        return int(np.searchsorted(act, st + (first_stop + 0.5) * u))

    def in_step(i: int) -> bool:
        """The characters from start edge i on keep valid stop / parity bits."""
        good = 0
        while i < len(act) and good < LOOKAHEAD:
            st = int(act[i])
            if st + L * u > n:
                return good >= 3               # the window ends: all it held were good
            _, stop_ok, par_ok = frame(st)
            if not (stop_ok and par_ok):
                return False
            good += 1
            i = next_start(i, st)
        return good >= LOOKAHEAD or good >= 3

    # an idle gap of a whole character before start edge k, and whether one comes at k or later
    j = np.searchsorted(e, act)
    prev = np.where(j > 0, e[np.maximum(j - 1, 0)], 0)
    quiet = np.where(j > 0, act - prev, act if ch.initial == idle else 0)
    gap_at = quiet >= gap
    gap_later = np.flip(np.logical_or.accumulate(np.flip(gap_at))) if len(act) else gap_at

    def active_until(st: int) -> int:
        """Where the line leaves the active level after st (n when it never does)."""
        k = int(np.searchsorted(e, st, side="right"))
        return int(e[k]) if k < len(e) else n

    def short_in_step(i: int) -> bool:
        """A few characters from start edge i on keep valid stop / parity bits (to get in step again)."""
        good = 0
        while i < len(act) and good < 3:
            st = int(act[i])
            if st + L * u > n:
                return good >= 1
            _, stop_ok, par_ok = frame(st)
            if not (stop_ok and par_ok):
                return False
            good += 1
            i = next_start(i, st)
        return good >= 3 or (good >= 1 and i >= len(act))

    out = {"frames": [], "lead_in": 0, "resync_skipped": 0, "cut_at_end": False, "glitches": [], "breaks": []}
    synced, lost, i, err_at = False, False, 0, None
    while i < len(act):
        st = int(act[i])
        mid = int(st + 0.5 * u)
        if mid < n and ch.level_at(np.array([mid]))[0] == idle:
            # not low at the middle of its start bit: a receiver takes no character here (a glitch)
            out["glitches"].append({"tick": st, "width_ticks": active_until(st) - st})
            i += 1
            continue
        if not synced:
            # in step after an idle gap of a whole character, or (at the window's start, no gap to come) a long run
            # of good characters, or after an error as below
            # after an error: at once when this start is where the next character of the stream would begin (a
            # character later, give or take a parity and a longer stop bit) after a bit of idle - characters in
            # error one after another each count, as a receiver's; else where a few good characters follow
            boundary = err_at is not None and (L - 0.5) * u <= st - err_at <= (L + 2.5) * u
            synced = (bool(gap_at[i]) or (lost and quiet[i] >= 0.75 * u and (boundary or short_in_step(i)))
                      or (not gap_later[i] and in_step(i)))
        if st + L * u > n:
            out["cut_at_end"] = True
            break
        value, stop_ok, par_ok = frame(st)
        end = active_until(st)
        if synced and value == 0 and not stop_ok and end - st > (L + 0.5) * u:
            # the line held active longer than a whole character - still active half a bit past its stop bit: a
            # break, not a character (a character's worth exactly is a framing error with data 0, as a 16550's)
            out["breaks"].append({"tick": st, "length_ticks": end - st})
            i = int(np.searchsorted(act, end))
            continue
        if synced:
            out["frames"].append((st, value, stop_ok, par_ok))
            if not stop_ok:
                synced, lost, err_at = False, True, st
        else:
            out["resync_skipped" if lost else "lead_in"] += 1
        i = next_start(i, st)
    return out


LOOKAHEAD = 16          # characters in a row with valid stop bits that put the receiver in step


def _uart_idle(ch: Channel, n: int, u: float, idle: int, bits: int, parity: str, stop: float, rx: dict) -> int | None:
    """The level the line rests at, judged by reading: the idle level whose
    reading gives clearly more good characters. The longest run decides only
    when neither reads (a burst of zeros can outlast a short idle). Before
    either, the line resting: the time in runs of two characters or more, when
    nearly all of it is at one level (characters in error one after another
    read better the other way round, from the bits between them)."""
    _, length, level = ch.runs(n)
    L = 1 + bits + (parity != "none") + stop
    rest = length >= 2 * L * u
    t1, t0 = int(length[rest & (level == 1)].sum()), int(length[rest & (level == 0)].sum())
    if max(t0, t1) and min(t0, t1) * 4 <= max(t0, t1):
        return 1 if t1 > t0 else 0
    good = sum(f[2] and f[3] for f in rx["frames"])
    other = _uart_rx(ch, n, u, 1 - idle, bits, parity, stop)
    good_other = sum(f[2] and f[3] for f in other["frames"])
    if good_other > 2 * good + 2:
        return 1 - idle
    if good:
        return idle
    return int(level[np.argmax(length)]) if len(length) else None


def _uart_bit_time(ch: Channel, frames: list, u0: float, idle: int, span_bits: int) -> float | None:
    """Bit time from edges of the same direction inside good characters (so a
    difference between rise and fall delays cancels): least squares on
    d = k * u, first with short distances, then with all of them. When no
    character is good (the rate is far off), all of them are used."""
    e = ch.edges
    after = ch.initial ^ ((np.arange(len(e)) + 1) & 1)
    good = [f for f in frames if f[2] and f[3]] or frames
    ds = []
    for st, *_ in good:
        a, b = np.searchsorted(e, st), np.searchsorted(e, st + (span_bits + 0.5) * u0)
        fe, fl = e[a:b], after[a:b]
        for lv in (0, 1):
            x = fe[fl == lv]
            if len(x) > 1:
                ds.append((x[1:] - x[0]).astype(np.float64))
    if not ds:
        return None
    d = np.concatenate(ds)
    u = u0
    for kmax in (4, None):
        k = np.round(d / u)
        sel = (k >= 1) & ((k <= kmax) if kmax else True)
        if sel.any():
            u = float((d[sel] * k[sel]).sum() / (k[sel] ** 2).sum())
    return u


def _uart_edge_offsets(ch: Channel, frames: list, u: float, span_bits: int) -> list[float]:
    """Per character: the largest distance (in bits) of an edge inside it from
    the bit grid anchored at its start edge. A transmitter keeps its edges on the
    grid, so a large offset in one character points at the capture's time base
    (a sampler that stalls) rather than at the line."""
    e = ch.edges
    out = []
    for st, *_ in frames:
        d = (e[(e > st) & (e < st + (span_bits + 0.5) * u)] - st) / u
        out.append(float(np.abs(d - np.round(d)).max()) if len(d) else 0.0)
    return out


def _uart_measure(ch: Channel, n: int, runs: np.ndarray, u_hint: float | None, idle: int, bits: int, parity: str,
                  stop: float) -> float | None:
    from ._engine.features import estimate_units
    cands = estimate_units(runs[1:-1])
    if not cands:
        return None
    u = (min(cands, key=lambda c: abs(np.log(c.samples / u_hint))) if u_hint else cands[0]).samples
    for _ in range(3):
        rx = _uart_rx(ch, n, u, idle, bits, parity, stop)
        u = _uart_bit_time(ch, rx["frames"], u, idle, 1 + bits + (parity != "none")) or u
    return u


SHOWN = 16              # bytes of a difference shown


def _shown(parts: list[bytes]) -> list[str]:
    """Bytes for a reason, some from the first: as text where all of them are text, else in hex."""
    text = all(32 <= b < 127 or b in b"\r\n\t" for p in parts for b in p[:SHOWN])

    def one(p: bytes) -> str:
        t = p[:SHOWN]
        if text:
            t = '"' + "".join({"\r": "\\r", "\n": "\\n", "\t": "\\t", '"': '\\"', "\\": "\\\\"}.get(c, c)
                              for c in t.decode("ascii")) + '"'
        else:
            t = t.hex(" ")
        return t + ("..." if len(p) > SHOWN else "")
    return [one(p) for p in parts]


def _data_differs(want: str, got: str | None) -> str:
    """Where the bytes read are not those wanted (both in hex), and what is there."""
    if got is None:
        return "data differs (characters of over 8 bits are not compared)"
    if not re.fullmatch("(?:[0-9a-f]{2})*", want):
        return "data differs (what is wanted is not in hex, two digits a byte)"
    w, g = bytes.fromhex(want), bytes.fromhex(got)
    k = next((i for i, (a, b) in enumerate(zip(w, g)) if a != b), min(len(w), len(g)))
    if k == len(g):
        return f"data differs: {k} of {len(w)} bytes, then none; want {_shown([w[k:]])[0]} next"
    if k == len(w):
        return f"data differs: {len(g) - k} bytes more than the {k} wanted: {_shown([g[k:]])[0]}"
    a, b = _shown([w[k:], g[k:]])
    return f"data differs from byte {k}: want {a}, got {b}"


def check_uart(cap, x):
    ch = _ch(cap, x["pin"])
    if ch is None:
        return None, {}, "pin not captured"
    idle, bits, parity, stop = x.get("idle", 1), x.get("bits", 8), x.get("parity", "none"), x.get("stop", 1)
    sent = x.get("data")            # the bytes sent: in hex, or as the text they are
    if sent is None and x.get("text") is not None:
        sent = x["text"].encode().hex()
    start, length, level = ch.runs(cap.n_samples)
    # the measured bit time does not depend on the expectation: candidates from
    # the runs (the expected rate only picks the nearest), refined by reading
    u = _uart_measure(ch, cap.n_samples, length, cap.rate / x["baud"] if x.get("baud") else None,
                      idle, bits, parity, stop)
    if not x.get("baud") and u is None:
        return None, {"edges": int(len(ch.edges))}, "measure only: too few edges to find a bit time"
    # characters, errors and data: read as a receiver at the expected rate would
    u0 = cap.rate / x["baud"] if x.get("baud") else u
    rx = _uart_rx(ch, cap.n_samples, u0, idle, bits, parity, stop)
    frames = rx["frames"]
    rest = _uart_idle(ch, cap.n_samples, u0, idle, bits, parity, stop, rx)     # the level the line rests at
    if not frames:
        got = {"idle": rest, "lead_in": rx["lead_in"], "cut_at_end": rx["cut_at_end"], "samples_per_bit": u0 / ch.step}
        if not len(ch.edges):
            return False, got, f"no activity (constant {ch.initial})"
        if rest != idle:
            return False, got, f"idle level {rest}, not {idle}"
        why = "no UART character (neither an idle gap of a whole character nor a run of valid characters)"
        if not x.get("baud"):
            return None, got, "measure only: " + why
        real = _uart_measure(ch, cap.n_samples, length, None, idle, bits, parity, stop)     # another baud's?
        if real and any(f[2] and f[3] for f in _uart_rx(ch, cap.n_samples, real, idle, bits, parity, stop)["frames"]):
            why += f"; at {cap.rate / real:.0f} baud there are"
        return False, got, why
    frame_err = sum(not f[2] for f in frames)
    par_err = sum(f[2] and not f[3] for f in frames)
    # characters in error one after another are one disturbance (a receiver re-arming mid-stream errs on)
    bad_seq = [not (f[2] and f[3]) for f in frames]
    error_runs = sum(1 for k, b in enumerate(bad_seq) if b and (k == 0 or not bad_seq[k - 1]))
    data = bytes(f[1] & 0xFF for f in frames if f[2] and f[3]).hex() if bits <= 8 else None
    ref = cap.rate / x["baud"] if x.get("baud") else None
    got = {"baud": cap.rate / u if u else None, "baud_error": (ref / u - 1) if u and ref else None,
           "samples_per_bit": (u if u else u0) / ch.step,       # samples of this channel
           "chars": len(frames), "frame_errors": frame_err, "parity_errors": par_err, "error_runs": error_runs,
           "lead_in": rx["lead_in"], "resync_skipped": rx["resync_skipped"], "cut_at_end": rx["cut_at_end"], "data": data,
           "glitches": len(rx["glitches"]), "breaks": len(rx["breaks"])}
    got["notices"] = ([{"kind": "glitch", **g} for g in rx["glitches"]] + [{"kind": "break", **b} for b in rx["breaks"]])
    got["idle"] = rest
    off = _uart_edge_offsets(ch, frames, u or u0, 1 + bits + (parity != "none") + 1)
    got["edge_offset_max"] = max(off)
    got["edge_offset_p99"] = float(np.percentile(off, 99))
    bad = [(f[0], o) for f, o in zip(frames, off) if not (f[2] and f[3])]
    got["errors_at"] = [{"sample": int(t), "edge_offset": round(o, 3)} for t, o in bad[:8]]
    ok, why = True, []
    if not x.get("baud"):
        pass            # measure only: the rate is what is reported
    elif u is None:
        ok = False
        why.append("no edges to measure the bit time")
    elif abs(got["baud_error"]) > x.get("baud_rel", 0.03) / 2 and abs(got["baud_error"]) <= x.get("baud_rel", 0.03):
        got["notices"] += [{"kind": "baud_near_limit", "tick": int(ch.edges[0]) if len(ch.edges) else 0,
                           "value": round(got["baud_error"], 5),
                           "limit": x.get("baud_rel", 0.03)}]
    if x.get("baud") and got.get("baud_error") is not None and abs(got["baud_error"]) > x.get("baud_rel", 0.03):
        ok = False
        why.append(f"baud {got['baud']:.0f} is {got['baud_error'] * 100:+.2f}% off {x['baud']:.0f}")
    want = x.get("errors")
    if want is None and x.get("baud"):
        want = {}                                   # a framing or parity error breaks the protocol: none expected
    unknown = sorted(set(want or {}) - {"framing", "parity"})
    if unknown:
        ok = False
        why.append(f"errors: unknown kind {', '.join(unknown)} (framing, parity)")
    elif want is not None and (frame_err, par_err) != (want.get("framing", 0), want.get("parity", 0)):
        ok = False
        msg = (f"{frame_err} framing and {par_err} parity errors, not "
               f"{want.get('framing', 0)} and {want.get('parity', 0)}")
        skewed = [o for _, o in bad if o > max(0.2, 2 * got["edge_offset_p99"])]
        if bad and len(skewed) == len(bad):
            msg += (f" (each in a character whose edges are up to {max(skewed):.2f} bit off the bit grid,"
                    f" elsewhere {got['edge_offset_p99']:.2f} at p99: suspect the capture time base)")
        why.append(msg)
    if sent is not None and data != sent.lower():
        ok = False
        why.append(_data_differs(sent.lower(), data))
    if got["idle"] != idle:
        ok = False
        why.append(f"idle level {got['idle']}")
    if not x.get("baud") and ok and sent is None and x.get("errors") is None:
        # nothing was expected: a measurement (status "measured", not a failure)
        return MEASURED, got, (f"measured {got['baud']:.0f} baud, " if got["baud"] else "") + \
            f"{got['chars']} chars, {frame_err} framing / {par_err} parity errors"
    return ok, got, "; ".join(why)


CAN_ERRORS = ("stuff", "form", "crc")


def check_can(cap, x):
    from ._engine import canbus
    ch = _ch(cap, x["pin"])
    if ch is None:
        return None, {}, "pin not captured"
    idle = x.get("idle", 1)
    want_rate = x.get("bitrate")
    if want_rate:
        u0 = cap.rate / want_rate
    else:
        from ._engine.features import estimate_units
        cands = estimate_units(ch.runs(cap.n_samples)[1][1:-1])
        if not cands:
            return None, {"edges": int(len(ch.edges))}, "measure only: too few edges to find a bit time"
        u0 = cands[0].samples
    u = canbus.bit_time(ch, u0, idle)
    rx = canbus.read(ch, cap.n_samples, u or u0, idle, x.get("sample_point", 0.75))
    frames = rx["frames"]
    count = {k: sum(e["kind"] == k for e in rx["errors"]) for k in CAN_ERRORS}
    got = {"bitrate": cap.rate / u if u else None,
           "bitrate_error": (u0 / u - 1) if u and want_rate else None,
           "samples_per_bit": (u or u0) / ch.step,
           "frames": [{k: f[k] for k in ("id", "ext", "rtr", "dlc", "data", "ack")} for f in frames],
           "frame_count": len(frames), "unacked": sum(not f["ack"] for f in frames),
           "stuff_errors": count["stuff"], "form_errors": count["form"], "crc_errors": count["crc"],
           "errors_at": rx["errors"][:8], "error_flags": rx["error_flags"], "overloads": len(rx["overloads"]),
           "lead_in": rx["lead_in"], "cut_at_end": rx["cut_at_end"]}
    got["notices"] = [{"kind": "overload", **o} for o in rx["overloads"]]
    if not len(ch.edges):
        return False, got, f"no activity (constant {ch.initial})"
    parts = []
    rel = x.get("bitrate_rel", 0.01)
    if want_rate:
        if u is None:
            parts.append((False, "no edges to measure the bit time"))
        elif abs(got["bitrate_error"]) > rel:
            parts.append((False, f"bitrate {got['bitrate']:.0f} is {got['bitrate_error'] * 100:+.2f}% off {want_rate:.0f}"))
        elif abs(got["bitrate_error"]) > rel / 2:
            got["notices"].append({"kind": "bitrate_near_limit", "tick": int(ch.edges[0]),
                                   "value": round(got["bitrate_error"], 5), "limit": rel})
    want = x.get("errors")
    if want is None and want_rate:
        want = {}                                   # an error breaks the protocol: none expected
    unknown = sorted(set(want or {}) - set(CAN_ERRORS))
    if unknown:
        parts.append((False, f"errors: unknown kind {', '.join(unknown)} ({', '.join(CAN_ERRORS)})"))
    elif want is not None and any(count[k] != want.get(k, 0) for k in CAN_ERRORS):
        parts.append((False, ", ".join(f"{count[k]} {k}" for k in CAN_ERRORS) + " errors, not " +
                      ", ".join(f"{want.get(k, 0)}" for k in CAN_ERRORS)))
    if x.get("frames") is not None:
        def norm(f):
            return {"id": int(f["id"]), "ext": bool(f.get("ext", f["id"] > 0x7FF)), "rtr": bool(f.get("rtr", False)),
                    "data": str(f.get("data", "")).lower()}
        parts.append(_seq_diff("frames", [norm(f) for f in x["frames"]],
                               [{k: f[k] for k in ("id", "ext", "rtr", "data")} for f in got["frames"]]))
    ack = x.get("ack", True)
    if ack is True and got["unacked"]:
        parts.append((False, f"{got['unacked']} of {len(frames)} frames not acknowledged (a recessive ACK slot)"))
    elif ack is False and len(frames) - got["unacked"]:
        parts.append((False, f"{len(frames) - got['unacked']} of {len(frames)} frames acknowledged"))
    if not frames and not rx["errors"]:
        parts.append((False if want_rate else None, "no CAN frame (a start of frame after 11 recessive bits)"))
    ok, why = _verdicts(parts)
    if not want_rate and ok is not False and x.get("frames") is None and x.get("errors") is None:
        return MEASURED, got, (f"measured {got['bitrate']:.0f} bit/s, " if got["bitrate"] else "") + \
            f"{len(frames)} frames, " + ", ".join(f"{count[k]} {k}" for k in CAN_ERRORS) + " errors"
    return ok, got, why


def check_rs485(cap, x):
    """UART on TX (as uart) and the driver enable around its characters: every character inside a window of DE
    active, each window's lead (DE active to the first start bit) and tail (the last stop bit's end to DE inactive)."""
    tx, de = _ch(cap, x["tx"]), _ch(cap, x["de"])
    if tx is None or de is None:
        return None, {}, "pin not captured"
    ux = {**x, "kind": "uart", "pin": x["tx"]}
    ok, got, why = check_uart(cap, ux)
    if not got.get("baud") and not x.get("baud"):
        return ok, got, why
    idle, bits, parity, stop = x.get("idle", 1), x.get("bits", 8), x.get("parity", "none"), x.get("stop", 1)
    u = cap.rate / (got.get("baud") or x["baud"])
    rx = _uart_rx(tx, cap.n_samples, u, idle, bits, parity, stop)
    span = (1 + bits + (parity != "none") + stop) * u
    active = x.get("de_active", 1)
    start, length, level = de.runs(cap.n_samples)
    win = [(int(a), int(a + n)) for a, n, lv in zip(start, length, level) if lv == active]
    chars = [(float(f[0]), float(f[0]) + span) for f in rx["frames"]]
    a_of = np.array([w[0] for w in win], np.int64)
    inside = {}
    outside = []
    res = max(tx.step, de.step)
    for c0, c1 in chars:
        k = int(np.searchsorted(a_of, c0 + res, side="right")) - 1       # DE and the start bit in one sample: with it
        if k >= 0 and c0 < win[k][1]:                       # its start bit sent (a cut stop bit is the tail's)
            inside.setdefault(k, []).append((c0, c1))
        else:
            outside.append(c0)
    rows, notices = [], got.setdefault("notices", [])
    for k, (a, b) in enumerate(win):
        cs = inside.get(k)
        if not cs:
            if a > 0 and b < cap.n_samples:
                notices.append({"kind": "empty_de_window", "tick": a, "length_ticks": b - a})
            continue
        rows.append({"tick": a, "chars": len(cs),
                     "lead": (a, cs[0][0] - a) if a > 0 else None,            # DE active before the window opened
                     "tail": (int(cs[-1][1]), b - cs[-1][1]) if b < cap.n_samples else None})
    leads = [(r["tick"], r["lead"][1]) for r in rows if r["lead"]]
    tails = [r["tail"] for r in rows if r["tail"]]
    got["de_windows"] = [{"tick": r["tick"], "chars": r["chars"],
                          "lead_s": r["lead"][1] / cap.rate if r["lead"] else None,
                          "tail_s": r["tail"][1] / cap.rate if r["tail"] else None} for r in rows[:16]]
    got["de_lead"], got["de_tail"] = _times(leads, cap.rate), _times(tails, cap.rate)
    got["chars_outside_de"] = len(outside)
    parts = [(ok, why)] if ok is not MEASURED else []
    if outside:
        parts.append((False, f"{len(outside)} characters with DE inactive (the first at {_si(outside[0] / cap.rate)})"))
    for name, times, slack in (("lead", leads, res), ("tail", tails, 2 * res)):     # a tail: from a bit time read
        if times:
            lo = x.get(f"{name}_min_s", 0.0)
            if lo == 0:
                parts.append(_not_before(f"DE {name}", times, slack, cap.rate))
            parts += _limit_of(f"DE {name}", times, res, lo or None, x.get(f"{name}_max_s"), cap.rate)
    if ok is MEASURED and all(v is not False for v, _ in parts):
        return MEASURED, got, why
    v, w = _verdicts(parts)
    return v, got, w


def _qspi_phases(clocks: np.ndarray, phases: list[dict]) -> tuple[list, int]:
    """A window's clocks (rows: one sampling edge, columns: the io lines) read phase by phase: (each phase's hex,
    or None for a dummy one; the clocks left over, negative when the window ended early)."""
    out, pos = [], 0
    for k, ph in enumerate(phases):
        if ph.get("dummy") is not None:
            out.append(None)
            pos += int(ph["dummy"])
            continue
        w = int(ph.get("width", 1))
        lines = list(ph.get("lines", range(w - 1, -1, -1)))          # MSB first: io[w-1] .. io[0]
        if ph.get("bits") is not None:
            n = int(ph["bits"]) // len(lines)
        elif ph.get("hex") is not None:
            n = len(str(ph["hex"])) * 4 // len(lines)
        elif k == len(phases) - 1:
            n = max(len(clocks) - pos, 0)                            # the last phase reads the rest
        else:
            raise ValueError("a qspi phase needs hex or bits unless it is the last one")
        got = clocks[pos:pos + n][:, lines].reshape(-1) if n else np.zeros(0, np.int64)
        pos += n
        bits = "".join(map(str, got.tolist()))
        bits += "0" * (-len(bits) % 4)
        out.append(f"{int(bits, 2):0{len(bits) // 4}x}" if bits else "")
    return out, len(clocks) - pos


def check_qspi(cap, x):
    """Multi-line SPI (dual / quad / octal) per window of CS active, phase by phase (command, address, dummy clocks,
    data), each phase on its own lines."""
    clk, cs = _ch(cap, x["clk"]), _ch(cap, x["cs"])
    io = [_ch(cap, p) for p in x["io"]]
    if clk is None or cs is None or any(c is None for c in io):
        return None, {}, "pin not captured"
    mode, active = int(x.get("mode", 0)), x.get("cs_active", 0)
    cpol = mode >> 1
    edge = "rise" if mode in (0, 3) else "fall"
    lv = clk.initial ^ ((np.arange(len(clk.edges)) + 1) & 1)
    t = clk.edges[lv == (1 if edge == "rise" else 0)]
    marks = np.concatenate(([0], cs.edges, [cap.n_samples]))
    windows, lv_cs = [], cs.initial
    for a, b in zip(marks[:-1], marks[1:]):
        if lv_cs == active and a > 0 and b < cap.n_samples:          # whole windows only
            ts = t[(t > a) & (t < b)]
            windows.append((int(a), int(b), ts))
        lv_cs ^= 1
    got = {"windows": len(windows)}
    if not windows:
        return False, got, "no whole window of CS active"
    allt = np.concatenate([w[2] for w in windows])
    gaps = np.concatenate([np.diff(w[2]) for w in windows if len(w[2]) > 1] or [np.zeros(0)])
    got["freq_hz"] = float(cap.rate / np.median(gaps)) if len(gaps) else None
    got["clocks"] = [int(len(w[2])) for w in windows]
    idle_bad = [w[0] for w in windows if int(clk.level_at(np.array([w[0]]))[0]) != cpol]
    parts = []
    if idle_bad:
        parts.append((False, f"SCK not at CPOL {cpol} as CS becomes active ({len(idle_bad)} windows; mode {mode})"))
    rows = []
    for a, b, ts in windows:
        m = np.stack([c.level_at(np.maximum(ts - 1, 0)).astype(np.int64) for c in io], axis=1) if len(ts) else \
            np.zeros((0, len(io)), np.int64)
        rows.append(m)
    want = x.get("transfers")
    if want is None:
        w = len(io)
        got["data"] = [_qspi_phases(m, [{"width": w, "lines": list(range(w - 1, -1, -1))}])[0][0] for m in rows]
    else:
        reads = []
        for i, m in enumerate(rows[:len(want)]):
            phases = want[i]
            hexes, left = _qspi_phases(m, phases)
            reads.append(hexes)
            for k, (ph, h) in enumerate(zip(phases, hexes)):
                if ph.get("hex") is not None and h != str(ph["hex"]).lower():
                    parts.append((False, f"window #{i} phase #{k}: {h}, not {str(ph['hex']).lower()}"))
            if left > 0:
                parts.append((False, f"window #{i}: {left} clocks after its phases"))
            elif left < 0:
                parts.append((False, f"window #{i}: {-left} clocks short of its phases"))
        got["phases"] = reads
        if len(rows) != len(want):
            parts.append((False, f"{len(rows)} windows of CS active, {len(want)} expected"))
    if x.get("freq_hz") is not None and got["freq_hz"] is not None:
        err = got["freq_hz"] / x["freq_hz"] - 1
        if abs(err) > x.get("freq_rel", 0.1):
            parts.append((False, f"SCK {got['freq_hz']:.0f} Hz is {err * 100:+.1f}% off {x['freq_hz']:.0f}"))
    ok, why = _verdicts(parts)
    return ok, got, why


def _analog(cap: Capture, pin: str) -> AnalogTrace | None:
    return next((a for a in cap.analog if a.name == pin), None)


def check_voltage(cap, x):
    """Mean, range and ripple in volts. Samples clipped at an end of the converter (OEP capture §1.2) are not
    voltages: they say only "at or below the low end" / "at or above the high end". A range check they decide
    either way still counts (below a low end that is already under min_v is NG); what they leave open is
    unchecked, with the reason."""
    a = _analog(cap, x["pin"])
    if a is None:
        return None, {}, "not an analog channel in this capture" if _ch(cap, x["pin"]) else "pin not captured"
    got = analog.levels(a)
    if got is None:
        return None, {"samples": int(len(a.values))}, "no conversion to volts in the file"
    c_lo, c_hi = got.get("clipped_low", 0), got.get("clipped_high", 0)
    lo_v, hi_v = got.get("range_v", [None, None])
    if not got["samples"] and not (c_lo or c_hi):
        return False, got, "no samples"
    ok, why, open_ = True, [], []
    if x.get("level_min_v") is not None:
        if c_lo and lo_v < x["level_min_v"]:
            ok = False
            why.append(f"{c_lo} samples clipped at the low end (<= {lo_v:.3f} V) < {x['level_min_v']:g} V")
        elif c_lo:
            open_.append(f"{c_lo} samples clipped at <= {lo_v:.3f} V: level_min_v {x['level_min_v']:g} V cannot be told")
        elif got["samples"] and got["min_v"] < x["level_min_v"]:
            ok = False
            why.append(f"min {got['min_v']:.4f} V < {x['level_min_v']:g} V")
        if c_hi and hi_v < x["level_min_v"]:                  # >= the high end, but the high end is under min_v
            open_.append(f"{c_hi} samples clipped at >= {hi_v:.3f} V: level_min_v {x['level_min_v']:g} V cannot be told")
    if x.get("level_max_v") is not None:
        if c_hi and hi_v > x["level_max_v"]:
            ok = False
            why.append(f"{c_hi} samples clipped at the high end (>= {hi_v:.3f} V) > {x['level_max_v']:g} V")
        elif c_hi:
            open_.append(f"{c_hi} samples clipped at >= {hi_v:.3f} V: level_max_v {x['level_max_v']:g} V cannot be told")
        elif got["samples"] and got["max_v"] > x["level_max_v"]:
            ok = False
            why.append(f"max {got['max_v']:.4f} V > {x['level_max_v']:g} V")
        if c_lo and lo_v > x["level_max_v"]:                  # <= the low end, but the low end is over max_v
            open_.append(f"{c_lo} samples clipped at <= {lo_v:.3f} V: level_max_v {x['level_max_v']:g} V cannot be told")
    if x.get("level_v") is not None or x.get("ripple_max_v") is not None:
        if c_lo or c_hi:
            open_.append(f"{c_lo + c_hi} samples clipped at an end of {lo_v:.3f}..{hi_v:.3f} V: "
                         "mean and ripple cannot be told")
        else:
            if x.get("level_v") is not None and abs(got["mean_v"] - x["level_v"]) > x["level_abs_v"]:
                ok = False
                why.append(f"mean {got['mean_v']:.4f} V vs {x['level_v']:.4f} +- {x['level_abs_v']:g} V")
            if x.get("ripple_max_v") is not None and got["p2p_v"] > x["ripple_max_v"]:
                ok = False
                why.append(f"peak-to-peak {got['p2p_v']:.4f} V > {x['ripple_max_v']:g} V")
    if not ok:
        return False, got, "; ".join(why + open_)
    if open_:
        return None, got, "; ".join(open_)
    return True, got, ""


def _pulse_rows(ch) -> np.ndarray:
    """Every whole pulse of a line: (rise, high, period to the next rise) in ticks; the last rise has no period."""
    e = ch.edges
    rises = e[0::2] if ch.initial == 0 else e[1::2]
    falls = e[1::2] if ch.initial == 0 else e[0::2]
    if len(rises) < 2:
        return np.zeros((0, 3), np.int64)
    j = np.searchsorted(falls, rises[:-1])
    ok = j < len(falls)
    r = rises[:-1][ok]
    return np.stack([r, falls[j[ok]] - r, rises[1:][ok] - r], axis=1)


def check_becomes(cap, x):
    """The line ends the window in the state asked for (a level, or a periodic wave of a period and high time),
    reached by at most one change from the state it was in when the window began (read from what came before the
    window when the window was cut from a longer capture): at the change at most `irregular_max` pulses of neither
    state (a timer cut mid-period), after it every whole period in tolerance, at least `min_periods` of them."""
    if _ev(cap, x["pin"]) is not None:
        return None, {}, f"{x['pin']} kept as changes: the states need every edge"
    ch = _ch(cap, x["pin"])
    if ch is None:
        return None, {}, "pin not captured"
    rate, q, n = cap.rate, ch.step + 1, cap.n_samples
    parent, s0 = getattr(cap, "parent", (None, 0))
    pch = _ch(parent, x["pin"]) if parent is not None else None
    if pch is not None:
        rows_all = _pulse_rows(pch)
        rows_all = rows_all - np.array([s0, 0, 0]) if len(rows_all) else rows_all
        ed_before = pch.edges[pch.edges <= s0] - s0
    else:
        rows_all, ed_before = _pulse_rows(ch), np.zeros(0, np.int64)
    rows = rows_all[(rows_all[:, 0] >= 0) & (rows_all[:, 0] + rows_all[:, 2] <= n)] if len(rows_all) else rows_all
    e = ch.edges
    got: dict = {}

    def similar(rs, ref) -> np.ndarray:                  # pulses like ref: period and high each within 2 % (or 2 samples)
        return (np.abs(rs[:, 2] - ref[2]) <= max(2 * q, 0.02 * ref[2])) & \
               (np.abs(rs[:, 1] - ref[1]) <= max(2 * q, 0.02 * ref[1]))

    # the state the line was in as the window began: the last pulses before it, or the level it sat at
    prior = None
    if pch is not None:
        # whole periods that ended before the window (one that runs into it may span a stop and a restart)
        pre = rows_all[rows_all[:, 0] + rows_all[:, 2] <= 0][-3:] if len(rows_all) else rows_all
        # and the wave still ran at the window's start: the period after the last whole one (it runs into the
        # window) ends in it, within the tolerance of a period (a rise in the window's first sample or two is the
        # same wave as one just before it: the verdict must not turn on where the bounds fall, 2026-11-22 V203)
        running = len(pre) >= 2 and bool(np.all(similar(pre, pre[-1]))) and \
            pre[-1, 0] + 2 * pre[-1, 2] + max(2 * q, 0.02 * pre[-1, 2]) > 0
        prior = ({"period_s": float(pre[-1, 2]) / rate, "high_s": float(pre[-1, 1]) / rate, "row": pre[-1]}
                 if running else {"level": _level_at(pch, s0)})
    if x.get("level") is not None:
        v = int(x["level"])
        end = int(ch.initial ^ (len(e) & 1))
        t = int(e[-1]) if len(e) else 0                  # the change: the last edge
        got.update(level_after=end, hold_s=(n - t) / rate)
        if end != v:
            return False, got, f"ends at {end}, not {v}"
        if prior is not None and "row" in prior and len(e) and n - t < 2 * prior["row"][2]:
            return False, got, (f"at {v} for the last {(n - t) / rate * 1e6:.1f} us only: not told from the wave "
                                f"(period {prior['row'][2] / rate * 1e6:.1f} us) going on")
        before = rows[rows[:, 0] + rows[:, 2] <= t] if len(rows) else rows
        changed = bool(len(e)) or (prior is not None and prior.get("level", v) != v)
        got["change_s"] = t / rate if len(e) else None
        if not len(e) and prior is not None and "row" in prior and pch is not None:
            # a wave that stopped between its pulses: the change is where its next pulse did not come
            rises = pch.edges[0::2] if pch.initial == 0 else pch.edges[1::2]
            last = rises[rises < s0]
            due = int(last[-1]) + int(prior["row"][2]) - s0 if len(last) else None
            if due is not None and 0 <= due < n:
                got["change_s"] = due / rate
                got["missed"] = True                       # the change is a pulse that did not come
        last_high = int(e[-1] - e[-2]) if v == 0 and len(e) >= 2 and (not len(before) or e[-2] > before[-1, 0]) else None
    else:
        per = rate / x["freq_hz"] if x.get("freq_hz") else x["period_s"] * rate
        high = (x["duty"] * per if x.get("duty") is not None else
                x["high_s"] * rate if x.get("high_s") is not None else None)
        ptol = x["freq_rel"] * per + q
        htol = max(x["duty_abs"] * per if x.get("duty") is not None else (x.get("high_abs_s") or 0) * rate,
                   (x.get("high_rel") or 0) * (high or 0)) + q     # absolute, or a share of the high time
        if not len(rows):
            return False, {"edges": int(len(e))}, "no whole period"
        m = np.abs(rows[:, 2] - per) <= ptol
        # a duty is each period's own (its high against its period, the period within freq_rel); a high time is a time
        want_high = x["duty"] * rows[:, 2] if x.get("duty") is not None else high
        if high is not None:
            htol = (np.maximum(x["duty_abs"] * rows[:, 2], (x.get("high_rel") or 0) * want_high) + q
                    if x.get("duty") is not None else htol)
            m &= np.abs(rows[:, 1] - want_high) <= htol
        k = len(m)
        while k > 0 and m[k - 1]:
            k -= 1                                       # rows[k:] all match: the state reached
        tail = rows[k:]
        got["periods"] = int(len(tail))
        if len(tail):
            got.update(period_s=float(np.median(tail[:, 2])) / rate,
                       freq_hz=rate / float(np.median(tail[:, 2])), high_s=float(np.median(tail[:, 1])) / rate,
                       duty=float(np.median(tail[:, 1] / tail[:, 2])),
                       worst_period_rel=float(np.max(np.abs(tail[:, 2] - per)) / per),
                       worst_high_s=(float(np.max(np.abs(tail[:, 1] - (x["duty"] * tail[:, 2] if x.get("duty") is not None
                                                                      else high)))) / rate
                                     if high is not None else None))
        if len(tail) < x["min_periods"]:
            bad = rows[k - 1] if k else None
            return False, got, (f"{len(tail)} whole periods in the state at the end, want {x['min_periods']}"
                                + (f" (last other pulse: high {bad[1] / rate * 1e6:.1f} us, period "
                                   f"{bad[2] / rate * 1e6:.1f} us)" if bad is not None else ""))
        rest_ = n - int(tail[-1, 0] + tail[-1, 2])
        if rest_ > per + ptol:
            return False, got, f"the wave stopped: none in the last {rest_ / rate * 1e3:.3f} ms"
        t = int(tail[0, 0])
        before = rows[:k]
        last_high = None
        if prior is not None:
            was = "row" in prior and bool(similar(tail[:1], prior["row"])[0])
            changed = bool(k) or not was
        else:
            changed = bool(k) or t > per + ptol             # no context: a long level first means it started here
        got["change_s"] = t / rate if changed else None
    # before the change: the prior state, then at most irregular_max pulses of neither
    if prior is None and len(before):                    # no context: the window's own first run is the prior state
        lead = int(np.argmin(similar(before, before[0]))) if not np.all(similar(before, before[0])) else len(before)
        prior = {"period_s": float(before[0, 2]) / rate, "high_s": float(before[0, 1]) / rate, "row": before[0]} \
            if lead >= 2 else None
    if prior is not None and "row" in prior and len(before):
        old = similar(before, prior["row"])
        lead = len(old) if np.all(old) else int(np.argmin(old))
        rest = before[lead:]
    else:
        rest = before
    if len(rest) >= 2 and np.sum(similar(rest, rest[0])) >= 2 and len(rest) > x["irregular_max"]:
        got["before"] = _state_text(prior, rate)
        return False, got, "more than one change in the window"
    odd = [{"high_s": float(r[1]) / rate, "period_s": float(r[2]) / rate} for r in rest]
    if last_high is not None and prior is not None and "row" in prior and not len(rest) \
            and abs(last_high - prior["row"][1]) > max(2 * q, 0.02 * prior["row"][1]):
        odd.append({"high_s": last_high / rate, "period_s": None})          # the last pulse, cut by the stop
    irregular = len(odd)
    got.update(before=_state_text(prior, rate), irregular=irregular, irregular_pulses=odd)
    if got.get("change_s") is not None:                  # where in the capture part, for a viewer to go to
        got["change_tick"] = int(round(got["change_s"] * rate)) + int((cap.meta.get("window") or [0])[0])
    if irregular > x["irregular_max"]:
        return False, got, f"{irregular} pulses of neither state at the change (at most {x['irregular_max']})"
    if irregular < x.get("irregular_min", 0):
        return False, got, f"{irregular} pulses of neither state at the change (at least {x['irregular_min']})"
    if x.get("within_s") is not None and got.get("change_s") is not None and got["change_s"] > x["within_s"]:
        return False, got, f"changed {got['change_s'] * 1e3:.3f} ms into the window, want within {x['within_s'] * 1e3:g} ms"
    return True, got, ""


def _state_text(prior, rate) -> dict | None:
    """The state before, as measured: {"level": v} or {"period_s", "high_s"}."""
    if prior is None:
        return None
    if "level" in prior:
        return {"level": prior["level"]}
    return {"period_s": prior["period_s"], "high_s": prior["high_s"]}


# Notices: what a protocol allows but a test may want to see, found by the checks, each at its tick. They never fail
# a check by themselves; an expectation's notices={kind: n or "ng"} limits them in its segment. Per check, the kinds
# it finds (docs/capture-test-guide.md §4.9).
NOTICES = {
    "rgb_led": {"latch_short": "a reset long enough for reset_min_s but shorter than latch_safe_s, which later "
                               "parts need (WS2812B-V5 and the like: 280 us; length_ticks, safe_ticks)"},
    "i2c": {"scl_stretch": "SCL held low longer than its usual low (a target stretching the clock, or the controller "
                           "pausing; length_ticks, usual_ticks)",
            "same_sample": "SDA changed in the same sample as an SCL edge: which came first is not seen (scl: rise, "
                           "its setup under a sample; fall, its hold)",
            "bus_glitch": "a pulse on SCL or SDA shorter than spike_max_s, which inputs suppress (line, width_ticks)",
            "clock_restored": "a transaction a clock short, its clock restored where one reading is left: a clock "
                              "clipped shorter than a sample by a slow rise (tick: where it was put)",
            "clock_lost": "a transaction a clock short with SCL held low in it: a controller that gave up waiting "
                          "for a target stretching the clock clocked on unseen, the words from the wait on not read "
                          "(tick: the wait's start; bits: those clocked from there)",
            "slow_edge": "an edge on SCL or SDA crossing the threshold more than once within a third of SCL's half and t_r (1 us): the "
                         "line's own problem, a slow rise through a weak pull-up or ringing, read as one edge at its "
                         "last change as an input with hysteresis does (line, changes, span_ticks, to: 1 a rise)"},
    "spi": {"sck_outside_cs": "SCK moved while CS was inactive (count: its edges in that stretch)",
            "empty_cs_window": "a window of CS active with no clock",
            "mode_ambiguous": "the bytes read the same in more than one mode (candidates: those modes)"},
    "uart": {"baud_near_limit": "the bit rate within its tolerance but more than half of it off (value: the error)",
             "glitch": "a pulse off idle that is not low at the middle of a start bit: no character (width_ticks)",
             "break": "the line held active longer than a whole character (length_ticks)"},
    "rs485": {"baud_near_limit": "the bit rate within its tolerance but more than half of it off (value: the error)",
              "glitch": "a pulse off idle that is not low at the middle of a start bit: no character (width_ticks)",
              "break": "the line held active longer than a whole character (length_ticks)",
              "empty_de_window": "DE active with no character inside (length_ticks)"},
    "can": {"bitrate_near_limit": "the bit rate within its tolerance but more than half of it off (value: the error)",
            "overload": "an overload frame: dominant at the last bit of an end of frame or in the intermission"},
}


LEAST_SAMPLES = 5      # samples in T, the shortest length a check looks at, below which it is not answered: a
BEST_SAMPLES = 10      # time read from edges is sure to a sample, 1 / k of T (eval/rates.py; docs/capturing.md §2)


def _sps(r: float) -> str:
    for unit, f in (("GS/s", 1e9), ("MS/s", 1e6), ("kS/s", 1e3), ("S/s", 1)):
        if r >= f * 0.9995 or unit == "S/s":
            return f"{r / f:.3g} {unit}"


def _short_half(cap, pin: str) -> float | None:
    """The shorter of a line's median high and median low, in seconds (its first and last runs left out), or None."""
    ch = _ch(cap, pin)
    h = timing.short_half(ch, cap.n_samples) if ch is not None else None
    return h / float(cap.rate) if h else None


def _lengths(cap, x: dict, got: dict) -> list[tuple]:
    """The lengths a check looks at: (what, T in s, whole, notice kind). whole: the check answers on it (below the
    least it is unchecked); otherwise a part of it (below the least, told as a notice; unchecked when the
    expectation limits that notice kind)."""
    k = x["kind"]
    rows = []

    def half(pin, what):
        h = _short_half(cap, pin) if pin else None
        if h:
            rows.append((what, h, True, None))

    if k == "i2c":
        half(x["scl"], "SCL's shorter half")
        rows.append(("a spike (spike_max_s)", float(x.get("spike_max_s") or 50e-9), False, "bus_glitch"))
    elif k in ("spi", "sd_spi", "qspi"):
        half(x["clk"], "SCK's shorter half")
        for key, what in (("setup_min_s", "the setup bound"), ("hold_min_s", "the hold bound")):
            if x.get(key):
                rows.append((f"{what} ({key})", float(x[key]), False, None))
    elif k in ("uart", "rs485"):
        baud = x.get("baud") or got.get("baud")
        if baud:
            rows.append(("a bit", 1 / float(baud), True, None))
    elif k == "lin" and x.get("baud"):
        rows.append(("a bit", 1 / float(x["baud"]), True, None))
    elif k == "can" and (x.get("bitrate") or got.get("bitrate")):
        rows.append(("a bit", 1 / float(x.get("bitrate") or got["bitrate"]), True, None))
    elif k == "i2s":
        half(x["bclk"], "BCLK's shorter half")
    elif k == "spdif" and (x.get("fs_hz") or got.get("fs_hz")):
        rows.append(("half a cell", 1 / (128 * float(x.get("fs_hz") or got["fs_hz"])), True, None))
    elif k == "square":
        if x.get("duty") is not None and x.get("freq_hz"):
            d = float(x["duty"])
            if 0 < d < 1:
                rows.append(("the wave's shorter half", min(d, 1 - d) / float(x["freq_hz"]), True, None))
        else:
            half(x["pin"], "the wave's shorter half")
    elif k == "pulses":
        half(x["pin"], "the pulses' shorter half")
    elif k == "i2c_timing":
        lim = {n: list(v) for n, v in (timing.I2C_MODES[x["mode"]] if x.get("mode") else {}).items()}
        for key, v in (x.get("limits") or {}).items():
            name, side, _ = key.rsplit("_", 2)
            lim.setdefault(name, [None, None])[side == "max"] = v
        for name, (lo, hi) in sorted(lim.items()):
            if name != "f_scl":
                for side, v in (("min", lo), ("max", hi)):
                    if v:
                        rows.append((f"{name} {side}", float(v), False, None))
    return rows


UNDER_RATE = ("a length the check looks at under 5 samples, or within the probe's glitch filter: what it read there "
              "is not sure (what, t_s, interval_s, samples, whole: the check answers on it, least_rate_hz, "
              "best_rate_hz, glitch_filter_s)")


def _sampling(ok, why: str, got: dict, x: dict, cap) -> tuple:
    """Each length the check looks at against the capture's sample interval (the coarsest of its pins'), kept in
    got["sampling"]. The check is always made and its verdict kept: one under LEAST_SAMPLES (or within a probe's
    glitch filter) is the notice under_rate, with the rate to capture at, so a verdict on a capture too coarse for it
    is never silent; an expectation that wants it to fail says notices={"under_rate": "ng"}."""
    rows = _lengths(cap, x, got)
    if not rows:
        return ok, why
    pins = [p for p in _pins_of(x) if _ch(cap, p) is not None]
    d = max((_ch(cap, p).step for p in pins), default=1) / float(cap.rate)
    gf = (cap.meta.get("probe") or {}).get("glitch_filter_ns")
    gf = float(gf) * 1e-9 if gf else None
    out, under = [], []
    for what, T, is_whole, kind in rows:
        n = T / d
        r = {"what": what, "t_s": T, "samples": round(n, 2), "whole": is_whole}
        if gf and T <= gf:
            r["glitch_filter_s"] = gf
        out.append(r)
        if n < LEAST_SAMPLES or "glitch_filter_s" in r:
            under.append((r, kind))
    got["sampling"] = {"interval_s": d, "lengths": out, "least": LEAST_SAMPLES}

    def say(r):
        if "glitch_filter_s" in r:
            return (f"{r['what']} is {_si(r['t_s'])}, within the probe's glitch filter of {_si(r['glitch_filter_s'])}: "
                    f"not seen")
        return (f"{r['what']} is {_si(r['t_s'])}, {r['samples']:g} samples of {_si(d)}: under {LEAST_SAMPLES}, not "
                f"sure at this rate (capture at {_sps(LEAST_SAMPLES / r['t_s'])} or more, "
                f"{_sps(BEST_SAMPLES / r['t_s'])} best)")
    for r, kind in under:
        got.setdefault("notices", []).append({
            "kind": "under_rate", "tick": 0, "what": r["what"], "t_s": r["t_s"], "interval_s": d,
            "samples": r["samples"], "whole": r["whole"],
            "least_rate_hz": float(f"{LEAST_SAMPLES / r['t_s']:.6g}"), "best_rate_hz": float(f"{BEST_SAMPLES / r['t_s']:.6g}"),
            **({"glitch_filter_s": r["glitch_filter_s"]} if "glitch_filter_s" in r else {})})
        if ok is False and r["whole"]:                  # a failure read at a rate too low for it: may be the rate's
            why = "; ".join(filter(None, [why, say(r)]))
    return ok, why


def _notices(ok, why: str, got: dict, x: dict, cap) -> tuple:
    """The notices a check found (window ticks in got["notices"]) at their ticks in the capture part, and the
    verdict with the expectation's limits on them: (ok, why, notices)."""
    from ._engine.fileio import locate
    found = got.pop("notices", [])
    base = (cap.meta.get("window") or [0])[0]
    out = []
    for n in found:
        part, tick = locate(cap.meta, int(n["tick"]) + base)     # the file's part, joined parts told apart
        out.append({**n, "tick": tick, "part": part})
    if got.get("change_tick") is not None:
        got["change_part"], got["change_tick"] = locate(cap.meta, got["change_tick"])
    limits = x.get("notices") or {}
    known = {**NOTICES.get(x["kind"], {}), "under_rate": UNDER_RATE}      # under_rate: any check (_sampling)
    bad = sorted(set(limits) - set(known))
    if bad:
        return False, "; ".join(filter(None, [why, f"no notice {', '.join(bad)} in {x['kind']} (it finds: "
                                               f"{', '.join(known) or 'none'})"])), out
    for kind, lim in limits.items():
        most = 0 if lim == "ng" else int(lim)
        n = sum(int(m.get("count", 1)) for m in out if m["kind"] == kind)
        if n > most:
            ok = False
            why = "; ".join(filter(None, [why, f"{n} {kind}" + (f" (at most {most})" if lim != "ng" else "")
                                          + f", first at tick {next(m['tick'] for m in out if m['kind'] == kind)}"]))
    return ok, why, out


LOGIC = {"protocol", "becomes", "square", "level", "ends", "starts", "pulses", "i2c", "spi", "uart", "phase", "skew", "dead_time",
         "i2c_timing", "rgb_led", "onewire", "ir", "lin", "i2s", "quadrature", "sd_spi", "spdif",
         "can", "rs485", "qspi"}   # checks that read logic levels


def _as_logic(cap: Capture, x: dict) -> tuple[Capture | None, str]:
    """For a logic check naming analog channels: the capture with those read as
    logic at x["threshold"] (None and why when there is no threshold)."""
    if x["kind"] not in LOGIC:
        return cap, ""
    names = {c.name for c in cap.channels}
    wanted = [a for a in cap.analog if a.name in _pins_of(x) and a.name not in names]
    if not wanted:
        return cap, ""
    if x.get("threshold") is None:
        return None, (", ".join(a.name for a in wanted) + " analog: give threshold= (volts) to read it as logic")
    try:
        extra = [analog.to_logic(a, cap.meta.get("tick_hz", cap.rate), x["threshold"]) for a in wanted]
    except ValueError as e:
        return None, str(e)
    return Capture(cap.rate, cap.n_samples, cap.channels + extra, cap.meta, cap.analog, cap.events), ""


EVENT_CHECKS = {"level", "ends", "starts", "pulses", "only_moving"}   # what a line whose quanta hide changes answers
CHECKS = {"protocol": check_protocol, "becomes": check_becomes, "square": check_square, "level": check_level, "ends": check_ends, "starts": check_starts,
          "only_moving": check_only_moving, "pulses": check_pulses, "i2c": check_i2c, "spi": check_spi,
          "uart": check_uart, "voltage": check_voltage, "phase": check_phase, "skew": check_skew,
          "dead_time": check_dead_time, "i2c_timing": check_i2c_timing, "rgb_led": check_rgb_led,
          "onewire": check_onewire, "ir": check_ir, "lin": check_lin, "i2s": check_i2s, "spdif": check_spdif,
          "quadrature": check_quadrature, "sd_spi": check_sd_spi, "can": check_can, "rs485": check_rs485, "qspi": check_qspi}


def _pins_of(x: dict) -> set[str]:
    out = set()
    for k in ("pin", "scl", "sda", "clk", "mosi", "miso", "cs", "a", "b", "hi", "lo", "bclk", "ws", "sd", "tx", "de"):
        if x.get(k):
            out.add(x[k])
    out |= set(x.get("levels", {}))
    out |= set(x.get("pins", []) if x["kind"] != "only_moving" else [])   # a check from elsewhere names its pins
    out |= set((x.get("roles") or {}).values()) if x["kind"] == "protocol" else set()
    out |= set(x.get("io") or []) if x["kind"] == "qspi" else set()
    return out


def _in_segment(c: dict, t: int, path: str, seg) -> bool:
    """A capture belongs to the section it was taken in (its recorded path) and that section's ancestors;
    one without a path (another recorder) to the section its start falls in."""
    if "path" in c:
        return c["path"] == path or c["path"].startswith(path + "/")
    return seg.begin <= t < (seg.end if seg.end is not None else 1 << 62)


EMPTY = object()                  # a section shorter than its bounds' uncertainty: no inner window


def with_defaults(x: dict) -> dict:
    """A check with the keys it leaves out taken as its builder in wireskein.runlog gives them (run format §2.3: a
    check written by hand, or by another tool, need not name every key); the keys given kept as they are."""
    import inspect
    f = getattr(runlog, str(x.get("kind")), None)
    if not callable(f):
        return x
    args = {}
    for n, p in inspect.signature(f).parameters.items():
        if p.default is p.empty and p.kind in (p.POSITIONAL_OR_KEYWORD, p.KEYWORD_ONLY):
            if n not in x:
                return x                         # a key it cannot go without: the check says so
            args[n] = x[n]
    # (`becomes` takes one of several: its builder goes by all that is given)
    params = inspect.signature(f).parameters
    for given in (args, {k: v for k, v in x.items() if k in params}):
        try:
            full = f(**given)
            break
        except Exception:                        # noqa: BLE001 (values the builder refuses: the check judges them)
            continue
    else:
        return x
    if not isinstance(full, dict) or full.get("kind") != x["kind"]:
        return x
    # (a key given as null where its builder takes no None is one left out)
    left = {n for n, v in x.items() if v is None and full.get(n) is not None and n in params
            and "None" not in str(params[n].annotation)}
    return {**full, **{n: v for n, v in x.items() if n not in left}}


# the keys any check takes beside its own (runlog.trim's, the notices' limits, and a note, read by nobody)
ANY_CHECK = ("kind", "threshold", "trim_s", "trim_periods", "notices", "note")


@functools.cache
def _check_keys() -> dict:
    """The keys each kind of check needs and takes, as its builder in wireskein.runlog names them (the Rust verify's
    too; tests/test_verify.py holds the file to the builders)."""
    return json.loads((Path(__file__).parent / "decl/check_keys.json").read_text(encoding="utf-8"))


def _wrong_keys(x: dict) -> str | None:
    """What is wrong with a check's keys, or None: one it does not take (a slip of the pen would otherwise leave that
    part of the check out, and the rest OK), or one it cannot go without."""
    of = _check_keys().get(x["kind"]) if isinstance(x["kind"], str) else None
    if of is None:
        return None
    odd = [k for k in x if k not in of["takes"] and k not in ANY_CHECK]
    if odd:
        return f"no key {', '.join(odd)} in {x['kind']} (it takes: {', '.join(of['takes'])})"
    miss = [k for k in of["needs"] if x.get(k) is None]
    return f"{x['kind']} needs {', '.join(miss)}" if miss else _wrong_values(x)


@functools.cache
def _check_types() -> dict[str, tuple[str, list | None]]:
    """By key ("kind.key" where a kind takes another): (what its value is, the words it may be). The Rust verify's too;
    tests/test_verify.py holds every key of every check to be in it."""
    doc = json.loads((Path(__file__).parent / "decl/check_types.json").read_text(encoding="utf-8"))
    out: dict[str, tuple[str, list | None]] = {k: ("words", w) for k, w in doc.pop("words").items()}
    return {**{k: (what, None) for what, keys in doc.items() for k in keys}, **out}


def _is_number(v) -> bool:
    return isinstance(v, (int, float)) and not isinstance(v, bool) and v == v


def _is_whole(v) -> bool:
    return isinstance(v, int) and not isinstance(v, bool)


def _is_level(v) -> bool:
    return isinstance(v, int) and v in (0, 1)


# what a value is to be, in words, and whether one is
_VALUES = {
    "number": ("a number", _is_number),
    "positive": ("a number above 0", lambda v: _is_number(v) and v > 0),
    "share": ("a share from 0 to 1", lambda v: _is_number(v) and 0 <= v <= 1),
    "whole": ("a whole number, 0 or more", lambda v: _is_whole(v) and v >= 0),
    "integer": ("a whole number", _is_whole),
    "level": ("0 or 1", _is_level),
    "flag": ("true or false", lambda v: isinstance(v, bool)),
    "text": ("text", lambda v: isinstance(v, str)),
    "texts": ("a list of names", lambda v: isinstance(v, list) and all(isinstance(p, str) for p in v)),
    "list": ("a list", lambda v: isinstance(v, list)),
    "object": ("an object", lambda v: isinstance(v, dict)),
    "levels": ("an object of a 0 or 1 by pin",
               lambda v: isinstance(v, dict) and bool(v) and all(map(_is_level, v.values()))),
    "pair": ("two numbers", lambda v: isinstance(v, list) and len(v) == 2 and all(map(_is_number, v))),
}


def _wrong_values(x: dict) -> str | None:
    """What is wrong with a check's values, or None: one of another kind than its key takes ("1000" for 1000) is no
    limit to judge by, and would leave that part of the check out."""
    kind = x["kind"]
    for k, v in x.items():
        what, words = _check_types().get(f"{kind}.{k}") or _check_types().get(k, ("any", None))
        if v is None or what == "any":
            continue
        if what == "words":
            if isinstance(v, bool) or v not in words:
                return f"{kind}: {k} is {v!r}, not one of {', '.join(map(str, words))}"
        elif not _VALUES[what][1](v):
            return f"{kind}: {k} is {v!r}, not {_VALUES[what][0]}"
    if kind == "becomes" and (x.get("level") is None) == (x.get("freq_hz") is None and x.get("period_s") is None):
        return "becomes: a level, or a wave (freq_hz or period_s), one of the two"
    if kind == "i2c_timing":
        for k, v in (x.get("limits") or {}).items():
            if k != "f_scl_max_hz" and (k[:-6] not in timing.I2C_TIMES or k[-6:] not in ("_min_s", "_max_s")):
                return (f"i2c_timing: no limit {k} (there are f_scl_max_hz, and _min_s and _max_s of "
                        f"{', '.join(timing.I2C_TIMES)})")
            if v is not None and not _is_number(v):
                return f"i2c_timing: {k} is {v!r}, not a number"
    return _wrong_phases(x) if kind == "qspi" else None


def _wrong_phases(x: dict) -> str | None:
    """What is wrong with the phases of a qspi check's transfers, or None."""
    n = len(x.get("io") or [])
    for i, phases in enumerate(x.get("transfers") or []):
        if not isinstance(phases, list):
            return f"qspi: transfer #{i} is {phases!r}, not a list of phases"
        for k, ph in enumerate(phases):
            at = f"qspi: transfer #{i} phase #{k}"
            if not isinstance(ph, dict):
                return f"{at} is {ph!r}, not an object"
            if odd := [q for q in ph if q not in ("dummy", "width", "lines", "bits", "hex")]:
                return f"{at} has no key {', '.join(odd)} (it takes: dummy, width, lines, bits, hex)"
            for q in ("dummy", "bits", "width"):
                if ph.get(q) is not None and not (_is_whole(ph[q]) and ph[q] >= 0):
                    return f"{at}: {q} is {ph[q]!r}, not a whole number, 0 or more"
            if ph.get("hex") is not None and not isinstance(ph["hex"], str):
                return f"{at}: hex is {ph['hex']!r}, not text"
            if ph.get("dummy") is not None:
                continue
            w = ph.get("width", 1)
            lines = ph["lines"] if "lines" in ph else list(range(w or 0))
            if not isinstance(lines, list) or not lines or not all(_is_whole(v) and 0 <= v < n for v in lines):
                return f"{at}: its lines are not among the {n} of io"
            if ph.get("hex") is None and ph.get("bits") is None and k < len(phases) - 1:
                return f"{at} needs hex or bits, as it is not the last one"
    return None


def _judge(cap: Capture, x: dict, pins: set[str]):
    x = with_defaults(x)
    """(ok, measured, why) of one check on one capture."""
    if x["kind"] not in CHECKS:
        there = sorted(CHECKS)
        return False, {}, (f"no check named {x['kind']!r}{meant(str(x['kind']), there)} (those there are: "
                           f"{', '.join(there)})")
    cap, why = _as_logic(cap, x)
    if cap is None:
        return None, {}, why
    hid = [t for t in cap.events if t.name in pins and t.hidden]
    if hid and x["kind"] not in EVENT_CHECKS:
        return None, {}, "; ".join(events.describe(t) for t in hid) + f": {x['kind']} needs every edge"
    if x.get("trim_s") or x.get("trim_periods"):
        head, tail = x.get("trim_s") or (0.0, 0.0)
        if x.get("trim_periods"):
            per = 1 / x["freq_hz"] if x.get("freq_hz") else x.get("period_s")
            if not per:
                return None, {}, f"trim by periods: {x['kind']} names no period (freq_hz / period_s)"
            head, tail = head + x["trim_periods"][0] * per, tail + x["trim_periods"][1] * per
        s0, s1 = round(head * cap.rate), cap.n_samples - round(tail * cap.rate)
        if s1 <= s0:
            return None, {}, (f"the window is {cap.n_samples / cap.rate * 1e3:.3f} ms: trimming {head * 1e3:g} ms and "
                              f"{tail * 1e3:g} ms leaves nothing")
        ok, got, why = CHECKS[x["kind"]](_window(cap, s0, s1), x)
        return ok, {**got, "trimmed": [s0, s1]}, why          # ticks of the segment's window that were judged
    return CHECKS[x["kind"]](cap, x)


def checks_run(capture: str | Path, checks: list, into: str | Path) -> Path:
    """A run (in the directory `into`) that checks one capture file against a list of checks (run format §2.3): one
    section named after the file's stem, the capture in it (by its absolute path, so `mark` writes into the file
    itself). `verify` on it, then `as_capture`, gives `wireskein verify CAPTURE --checks`."""
    capture, into = Path(capture), Path(into)
    stem = capture.stem
    doc = {"format": "wireskein-run/1", "meta": {},
           "log": [{"host_ns": 0, "src": "marker", "text": f"# {stem}"},
                   {"host_ns": 2, "src": "marker", "text": "#"}],
           "captures": [{"file": str(capture.resolve()), "host_ns": 1, "channels": [], "path": stem}],
           "expect": {stem: {"checks": checks}}}
    (into / "run.json").write_text(json.dumps(doc, ensure_ascii=False, indent=1), encoding="utf-8")
    return into


def as_capture(rep: dict, capture: str | Path) -> dict:
    """A report of `checks_run`'s run told of the capture as it was given: `run` and each result's capture."""
    full, given = str(Path(capture).resolve()), str(Path(capture))
    rep["run"] = given
    for r in rep["results"]:
        if r.get("capture") and r["capture"].startswith(full):
            r["capture"] = given + r["capture"][len(full):]
    return rep


def _run_doc(run_dir: Path) -> dict:
    """A run's run.json."""
    try:
        return json.loads((run_dir / "run.json").read_text(encoding="utf-8"))
    except FileNotFoundError:
        if not run_dir.is_dir():
            raise FileNotFoundError(f"{run_dir}: no such file") from None
        raise FileNotFoundError(f"{run_dir}: no run.json in it (a directory is read as a test run; for a recording, "
                                "name its file)") from None


def verify(run_dir: str | Path, mark: bool = False, step=None) -> dict:
    """The report of a run (docs/run-format.ja.md §3). mark=True also writes what the checks found into each
    capture file's markers (by "verify", wireskein-format §5.2): every notice, and every change becomes found, at
    its tick, so a viewer shows them on the waveform; the markers of others are kept, verify's earlier ones replaced.

    step: called as step(done, total) before the first expected section (0, total) and after each (its captures
    loaded and its checks judged; total the sections of `expect`, then (total, total) once more), by either engine
    (the Rust one's `verify_with`); a false answer stops it (`Cancelled`). The report is the same with it or not
    (where the Rust report is left to Python's, the count starts again from 0)."""
    from . import _rust
    rep = None
    if _rust.verifies():                                 # WIRESKEIN_RUST=verify (wireskein._rust)
        rep = _rust.verify(run_dir, step)
        if _rust.left_to_python(rep):                    # (a check it leaves unchecked that Python's reads)
            rep = None
    if rep is None:
        try:
            rep = _verify(Path(run_dir), step)
        finally:
            _LOADED.clear()                              # the captures are read once per verify, then let go
    if mark:
        if _rust.on("mark"):                             # WIRESKEIN_RUST=mark: written by wireskein-verify
            _rust.mark(run_dir, rep)
        else:
            _mark(Path(run_dir), rep)
    return rep


def _mark(run_dir: Path, rep: dict) -> None:
    from . import _fileformat as fileformat
    per: dict[str, list] = {}
    for r in rep["results"]:
        if not r["capture"]:
            continue
        f = r["capture"].split("#")[0].split("@")[0]
        for m in r.get("notices") or []:
            per.setdefault(f, []).append({"t": m["tick"], "part": m["part"], "label": f"{m['kind']}: {r['path']}",
                                          "by": "verify"})
        got = r["measured"].get("outer", r["measured"])
        if r["check"] == "becomes" and got.get("change_tick") is not None:
            part = got.get("change_part", 0)
            per.setdefault(f, []).append({"t": got["change_tick"], "part": part, "label": f"change: {r['path']}",
                                          "by": "verify"})
    verdicts = verdicts_of(run_dir, rep)
    for f in {c["file"] for c in json.loads((run_dir / "run.json").read_text(encoding="utf-8"))["captures"]}:
        p = run_dir / f
        keep = [m for m in fileformat.markers(p) if m.get("by") != "verify"]
        fileformat.set_markers(p, keep + per.get(f, []))
        if f in verdicts or fileformat.get(p, fileformat.VERDICTS) is not None:
            fileformat.put(p, fileformat.VERDICTS, json.dumps(
                {"format": fileformat.VERDICTS_FORMAT, "by": "verify", "verdicts": verdicts.get(f, [])},
                ensure_ascii=False, indent=1))


_WORST = {"measured": 1, "ok": 2, "unchecked": 3, "ng": 4}


def _pieces(meta: dict, s0: int, s1: int) -> list[tuple[int, int, int]]:
    """Ticks [s0, s1] of a capture that load_runs may have joined, as (the file's part, from, to) in each part."""
    from ._engine.fileio import locate
    if s1 <= s0:
        k, t = locate(meta, s0)
        return [(k, t, t)]
    starts = meta.get("part_starts") or [[meta.get("part", 0), 0]]
    out = []
    for i, (k, off) in enumerate(starts):
        a = max(s0, off)
        b = min(s1, starts[i + 1][1]) if i + 1 < len(starts) else s1
        if a < b:
            out.append((int(k), int(a - off), int(b - off)))
    return out


def verdicts_of(run_dir: str | Path, rep: dict) -> dict[str, list[dict]]:
    """A report's verdicts by capture file (wireskein-format §5.8, `verify/verdicts.json`): each section on each
    capture that holds it, with results there (those of no capture of their own count on each), as its span in the
    capture's part (t, end, part; a section across joined parts one in each), its path, its worst status (ng,
    unchecked, ok, measured) and its checks (check, status, reason when there is one), in the sections' order."""
    out: dict[str, list[dict]] = {}
    for s in sections(run_dir):
        f = s["file"]
        if f is None:
            continue
        rs = [r for r in rep["results"] if r["path"] == s["path"]
              and (not r["capture"] or r["capture"].split("#")[0].split("@")[0] == f)]
        if not rs:
            continue
        status = max((r["status"] for r in rs), key=lambda x: _WORST.get(x, 0))
        checks = [{"check": r["check"], "status": r["status"], **({"reason": r["reason"]} if r["reason"] else {})}
                  for r in rs]
        cap = s["capture"]
        s0, s1 = s["window"] if s["window"] else (0, cap.n_samples)
        for k, a, b in _pieces(cap.meta, int(s0), int(s1)):
            out.setdefault(f, []).append({"t": a, "end": b, "part": k, "path": s["path"], "status": status,
                                          "checks": checks})
    return out


def _segment_captures(run_dir: Path, doc: dict, caps: list, path: str, seg) -> tuple[list, str]:
    """[(capture entry, the Capture to judge, the inner window or None or EMPTY, clipped)] of a segment, or ([], why)."""
    if _probe_section(seg):
        # opened and closed on the probe's clock: the part of every capture that holds it, cut to the section
        loaded, whys = [], set()
        for c in doc["captures"]:
            for cap in load_capture(run_dir, c):
                w, why = _on_probe_clock(seg, cap)
                if w is None:
                    whys.add(why)
                    continue
                inner, outer, clipped = w
                win = _window(cap, *outer)
                win.meta["label"] = f"{cap.meta['label']}@{outer[0]}:{outer[1]}"
                loaded.append((c, win, _window(cap, *inner) if inner else EMPTY, clipped))
        return loaded, ("" if loaded else "no capture holds the section on the probe's clock ("
                        + "; ".join(sorted(whys)) + ")")
    # a capture belongs to the section it was taken in (recorded path), or else to the one its start falls in
    inside = [c for c, t in caps if _in_segment(c, t, path, seg)]
    if not inside:
        return [], "no capture inside the segment"
    return [(c, cap, None, []) for c in inside for cap in load_capture(run_dir, c)], ""


def sections(run_dir: str | Path, doc: dict | None = None, step=None) -> list[dict]:
    """Every segment of a run with the captures that hold it, cut to it, for analysis without expectations (states,
    decode, a test's own judgement): [{"path", "file", "label", "window" (ticks of the capture part, or None for a
    capture assigned whole), "part", "capture" (the Capture of that stretch), "why" (when no capture holds it)}].
    step: called as step(done, total) before each segment (the root's excepted) and once after the last, as the Rust
    `sections_with` calls it; a false answer stops it (`Cancelled`). The sections are the same with it or not."""
    run_dir = Path(run_dir)
    doc = doc if doc is not None else _run_doc(run_dir)   # doc: a run not written yet
    if doc.get("format") != FORMAT:
        raise ValueError(f"{run_dir}: format {doc.get('format')!r}, expected {FORMAT!r}")
    tree = segment_tree(doc)
    caps = [(c, c["host_ns"] // 1000) for c in doc["captures"]]
    out = []
    walk = [seg for seg in tree.walk() if seg.kind != "root"]
    try:
        for done, seg in enumerate(walk):
            _go(step, done, len(walk))
            path = seg.path()
            loaded, why = _segment_captures(run_dir, doc, caps, path, seg)
            if not loaded:
                out.append({"path": path, "file": None, "label": None, "window": None, "part": None,
                            "capture": None, "why": why})
            for c, cap, _, clipped in loaded:
                span = cap.meta.get("parts")
                out.append({"path": path, "file": c["file"], "label": cap.meta.get("label", c["file"]),
                            "window": cap.meta.get("window"), "part": span[0] if span else cap.meta.get("part", 0),
                            "clipped": clipped, "capture": cap, "why": ""})
        _go(step, len(walk), len(walk))
    finally:
        _LOADED.clear()
    return out


def _verify(run_dir: Path, step=None) -> dict:
    doc = _run_doc(run_dir)
    if doc.get("format") != FORMAT:
        raise ValueError(f"{run_dir}: format {doc.get('format')!r}, expected {FORMAT!r}")
    if not isinstance(doc.get("expect") or {}, dict):
        raise ValueError(f"{run_dir}/run.json: expect is not an object (of a section's checks by its path)")
    tree = segment_tree(doc)
    segs = {s.path(): s for s in tree.walk() if s.kind != "root"}
    caps = [(c, c["host_ns"] // 1000) for c in doc["captures"]]
    results: list[Result] = []
    expect = list((doc.get("expect") or {}).items())
    _go(step, 0, len(expect))
    for done, (path, spec) in enumerate(expect):
        if done:
            _go(step, done, len(expect))
        seg = segs.get(path)
        if seg is None:
            results.append(Result(path, None, "segment", False, reason="no segment with this path in the log"))
            continue
        # (what is not a list of checks would check nothing, and say nothing)
        checks = spec.get("checks") if isinstance(spec, dict) and set(spec) <= {"checks"} else None
        if not isinstance(checks, list):
            results.append(Result(path, None, "expect", False,
                                  reason="not {\"checks\": [...]}: nothing of it is checked"))
            continue
        loaded, why = _segment_captures(run_dir, doc, caps, path, seg)
        if not loaded:
            results.append(Result(path, None, "capture", False, reason=why))
            continue
        for c in dict.fromkeys(c["file"] for c, *_ in loaded):    # a loss fails the capture, whatever its parts say
            first = next(cap for cc, cap, *_ in loaded if cc["file"] == c)
            if not first.meta.get("complete", True):
                results.append(Result(path, c, "capture", False, reason=_lost(first)))
        for x in checks:
            if not isinstance(x, dict) or not isinstance(x.get("kind"), str):
                results.append(Result(path, None, "expect", False,
                                      reason=f"not a check (an object with a kind): {x!r}"))
                continue
            if (wrong := _wrong_keys(x)) is not None:
                results.append(Result(path, None, x["kind"], False, x, reason=wrong))
                continue
            pins = _pins_of(x)
            hit = [(c, cap, alt, clipped) for c, cap, alt, clipped in loaded
                   if pins <= {ch.name for ch in cap.channels} | {a.name for a in cap.analog}
                   | {t.name for t in cap.events}] or (loaded if x["kind"] == "only_moving" else [])
            if not hit:
                skipped = {c["name"]: c["encoding"] for _, cap, *_ in loaded
                           for c in cap.meta.get("skipped_channels", [])}
                why = "pins not in any capture: " + ", ".join(sorted(pins))
                if pins & set(skipped):
                    why += " (" + ", ".join(f"{p} has encoding {skipped[p]!r}, not read by this version"
                                            for p in sorted(pins & set(skipped))) + ")"
                else:
                    there = {t.name for _, cap, *_ in loaded for t in (*cap.channels, *cap.analog, *cap.events)}
                    why += f" (those there are: {', '.join(sorted(there))})"
                results.append(Result(path, None, x["kind"], None, x, reason=why))
                continue
            for c, cap, alt, clipped in hit:
                label = cap.meta.get("label", c["file"])
                ok, got, why = _judge(cap, x, pins)
                if alt is EMPTY:
                    ok, why = None, "the section is shorter than its bounds' uncertainty"
                elif alt is not None:
                    # the bounds are known within their uncertainty: the verdict must not depend on where
                    ok2, got2, why2 = _judge(alt, x, pins)
                    if ok2 != ok:
                        st = lambda v: Result("", None, "", v).status      # noqa: E731
                        got = {"outer": got, "inner": got2}
                        why = (f"the verdict depends on where the section's bounds fall: {st(ok)} on "
                               f"{cap.meta['window']} ({why or 'no reason'}), {st(ok2)} on {alt.meta['window']} "
                               f"({why2 or 'no reason'})")
                        ok = None
                if alt is not None:
                    got = {**got, "window": cap.meta["window"]}
                if clipped:
                    got = {**got, "clipped": clipped}
                    if ok is False:
                        why = (why + "; " if why else "") + "the section " + " and ".join(
                            {"begin": "began before", "end": "ended after"}[k] for k in clipped) + " the capture"
                ok, why = _sampling(ok, why, got.get("outer", got), x, cap)
                ok, why, found = _notices(ok, why, got.get("outer", got), x, cap)
                if cap.meta.get("time_base_slipped"):
                    # the probe says some samples were taken late: the verdict
                    # stands (it may still read fine), a failure names it
                    got = {**got, "time_base_slipped": True}
                    if ok is False:
                        why = (why + "; " if why else "") + "the probe reported a time base slip in this capture"
                results.append(Result(path, label, x["kind"], ok, x, got, why, notices=found))
    if expect:
        _go(step, len(expect), len(expect))
    for t in doc.get("results", []):      # verdicts the test made itself (Recorder.result): reported as verify's
        ok = {"ok": True, "ng": False, "unchecked": None, "measured": None}[t["status"]]
        why = t.get("reason", "")
        if t["path"] not in segs:
            ok, why = False, "; ".join(filter(None, [why, "no segment with this path in the log"]))
        results.append(Result(t["path"], t.get("capture"), t["check"], ok, {"by": "test"}, t.get("measured", {}), why,
                              status="ng" if ok is False else t["status"], notices=list(t.get("notices", []))))
    for e in doc["log"]:                 # what the probe dropped of its own lines: the sections are not known
        if e["src"] == "lost":
            results.append(Result("", None, "probe_log", False, reason=e["text"]))
    # marker problems anywhere in the tree fail the run: a wrong structure means
    # captures may be checked against the wrong expectations
    for path, seg in segs.items():
        for issue in seg.issues:
            results.append(Result(path, None, "markers", False, reason=json.dumps(issue)))
    for issue in tree.issues:
        results.append(Result("", None, "markers", False, reason=json.dumps(issue)))
    ev = [{k: e[k] for k in ("host_ns", "src", "text", "probe_ns") if k in e} for e in doc["log"]]
    count = {k: sum(r.status == k for r in results) for k in STATUSES}
    return {"format": REPORT_FORMAT, "run": str(run_dir), "meta": doc.get("meta", {}),
            "results": [r.__dict__ for r in results],
            "summary": {**count, "notices": sum(len(r.notices) for r in results),
                        "segments": len(segs), "captures": len(caps)},
            "tree_issues": tree.issues, "log": ev}


def dumps(report: dict) -> str:
    """The report as JSON (numpy values converted)."""
    from ._engine.export import dumps as _dumps
    return _dumps(report)


def failed(report: dict, allow_unchecked: bool = False) -> bool:
    """Whether the run fails: an NG, or (unless allowed) a check that could not be made."""
    s = report["summary"]
    return bool(s["ng"] or (s["unchecked"] and not allow_unchecked))


MARKS = {"ok": "OK", "ng": "NG", "unchecked": "--", "measured": "ME"}


def lines(report: dict, ok: bool = False, notices: bool = False) -> list[str]:
    """One line per result, as `wireskein verify` prints them, for people (the form is not promised:
    programs read the JSON report); only the ones that are not "ok" unless ok=True. A result's notices are counted
    on its line, and with notices=True listed one a line under it."""
    out = []
    for r in report["results"]:
        ns = r.get("notices") or []
        if r["status"] == "ok" and not ok and not (notices and ns):
            continue
        tail = f"  [{len(ns)} notice{'s' if len(ns) != 1 else ''}]" if ns else ""
        sm = (r.get("measured") or {}).get("sampling") if isinstance(r.get("measured"), dict) else None
        if sm and sm.get("lengths"):                    # how finely it was seen: the shortest length it answers on
            whole = [v for v in sm["lengths"] if v.get("whole", True)]
            s = min(whole or sm["lengths"], key=lambda v: v["samples"])
            low = f": under {sm['least']}, not sure" if s["samples"] < sm["least"] else ""
            tail = f"  [{s['what']} {_si(s['t_s'])}: {s['samples']:g} samples of {_si(sm['interval_s'])}{low}]" + tail
        out.append(f"{MARKS[r['status']]}  {r['path']}  {r['check']}  {r['capture'] or ''}  {r['reason']}".rstrip() + tail)
        if notices:
            for m in ns:
                extra = ", ".join(f"{k} {v}" for k, v in m.items() if k not in ("kind", "tick", "part"))
                out.append(f"      notice {m['kind']} at tick {m['tick']}" + (f" (part {m['part']})" if m["part"] else "")
                           + (f": {extra}" if extra else ""))
    return out


def summary_line(report: dict) -> str:
    s = report["summary"]
    return (f"{s['ok']} ok, {s['ng']} ng, {s['unchecked']} unchecked, {s['measured']} measured"
            + (f", {s['notices']} notice{'s' if s['notices'] != 1 else ''}" if s.get("notices") else "")
            + f" ({s['segments']} segments, {s['captures']} captures)")


def suite_name(report: dict) -> str:
    """The JUnit test suite's default name: `wireskein verify NAME`, NAME the run's directory's (or the capture's)
    own name, not the path it was given by (an absolute path says nothing in a CI's report)."""
    return "wireskein verify " + (Path(report["run"]).name or report["run"])


def junit(report: dict, allow_unchecked: bool = False, suite: str | None = None) -> str:
    """JUnit XML: ng -> failure; unchecked -> failure (skipped when allowed); measured -> passed, with the values.
    suite: the test suite's name (default: `suite_name`)."""
    from xml.sax.saxutils import escape, quoteattr
    rs = report["results"]
    fail = [r for r in rs if r["status"] == "ng" or (r["status"] == "unchecked" and not allow_unchecked)]
    skip = [r for r in rs if r["status"] == "unchecked" and allow_unchecked]
    out = [f'<testsuite name={quoteattr(suite_name(report) if suite is None else suite)} tests="{len(rs)}" '
           f'failures="{len(fail)}" skipped="{len(skip)}">']
    for r in rs:
        name = f'{r["check"]} [{r["capture"] or "-"}]'
        out.append(f'  <testcase classname={quoteattr(r["path"])} name={quoteattr(name)}>')
        values = escape(json.dumps(r["measured"], default=str))
        if r in fail:
            why = r["reason"] if r["status"] == "ng" else f"unchecked: {r['reason']}"
            out.append(f'    <failure message={quoteattr(why)}>{values}</failure>')
        elif r in skip:
            out.append(f'    <skipped message={quoteattr(r["reason"])}/>')
        elif r["status"] == "measured":
            out.append(f'    <system-out>{values}</system-out>')
        out.append("  </testcase>")
    out.append("</testsuite>")
    return "\n".join(out)
