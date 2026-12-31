"""Value Change Dump (.vcd) <-> the edge-list model.

A VCD holds only the changes, so channels at different rates need no
padding: GTKWave shows each one as it is. What VCD cannot say (the exact tick
clock, each channel's step and phase, the capture metadata, an analog
channel's rate and start) goes into a `$comment wireskein {...} $end` block
that other tools ignore and read_vcd uses to restore them. Attachments and
notes have no place in a VCD.

Reading a VCD from elsewhere (Saleae, DSView, simulators): the tick is the
greatest common divisor of the change times, so a 100 MHz export at a 1 ns
timescale gives 100 MHz ticks. A simulator's times are exact, not samples, and
the divisor may be a whole bit: its tick is a part of it, by which no level is
shorter than FINE ticks. 1-bit variables become logic channels,
vectors one channel per bit (NAME[k]); x and z read as 0 (counted in the
metadata). `real` variables become analog channels only when their changes
are evenly spaced (a sampled signal); others are skipped and named, since
anything else would need samples that were never taken.
"""

from __future__ import annotations

import json
import math
import re
from fractions import Fraction
from pathlib import Path

import numpy as np

from .. import _fileformat as fileformat, _rust
from .fileio import sound
from .model import AnalogTrace, Capture, Channel

MARK = "wireskein "
WIDTH_MAX = 4096        # the widest vector read as lines, a line a bit (a memory dumped whole is named as not read)
FINE = 10               # the ticks in the shortest level of a simulator's VCD
# words of a simulator's $version (one that names itself otherwise is known by its scopes and kinds)
SIMULATORS = ("icarus", "verilat", "verilog", "ghdl", "modelsim", "questa", "vivado", "xcelium", "hardcaml", "myhdl",
              "wokwi", "simulat")
UNITS = [("s", Fraction(1)), ("ms", Fraction(1, 10**3)), ("us", Fraction(1, 10**6)), ("ns", Fraction(1, 10**9)),
         ("ps", Fraction(1, 10**12)), ("fs", Fraction(1, 10**15))]


def _timescale(tick_hz: Fraction) -> tuple[str, Fraction]:
    """The largest VCD unit (1/10/100 x s..fs) the tick period is a whole multiple of."""
    period = 1 / Fraction(tick_hz)
    for name, unit in UNITS:
        for m in (100, 10, 1):
            u = unit * m
            if (period / u).denominator == 1:
                return f"{m} {name}", u
    return "1 fs", Fraction(1, 10**15)               # not exact: times are rounded to fs


def _ids():
    """VCD identifiers: printable ASCII 33..126, then two characters, ..."""
    n = 0
    while True:
        k, s = n, ""
        while True:
            s = chr(33 + k % 94) + s
            k = k // 94 - 1
            if k < 0:
                break
        yield s
        n += 1


def _ticks_to_units(e: np.ndarray, per: Fraction) -> np.ndarray:
    """Ticks as timescale units, each rounded half to even as round(Fraction) does, in integers only (a Fraction array
    has no rint for np.round: a rate such as 60 MHz whose tick is no whole number of units)."""
    num, den = per.numerator, per.denominator
    if den == 1:
        return e * num
    if len(e) and int(e.max()) > (2**62) // max(num, 1):     # e * num past int64: Python's integers
        return np.array([round(Fraction(int(x) * num, den)) for x in e], dtype=np.int64)
    q, r = np.divmod(e * num, den)
    up = (2 * r > den) | ((2 * r == den) & (q % 2 == 1))
    return q + up


def _plain(name: str) -> str:
    """A name as a VCD can hold it: no space in it, and no `$end`."""
    if "$end" in name:
        name = name.replace("$", "_")
    return "".join("_" if fileformat.spaced(c) else c for c in name) or "_"


def write_vcd(path: Path, cap: Capture, **meta) -> Path:
    if _rust.on("write"):                       # WIRESKEIN_RUST=write (wireskein._rust)
        return _rust.write(path, cap, meta, "vcd")
    tick = Fraction(cap.meta.get("tick_hz", cap.rate)).limit_denominator(10**9)
    scale_name, unit = _timescale(tick)
    per_tick = (1 / tick) / unit                     # timescale units per tick (a whole number when exact)
    ids = _ids()
    logic = [(next(ids), c) for c in cap.channels]
    analog = []
    for a in cap.analog:
        v = a.volts()
        analog.append((next(ids), a, v if v is not None else a.values.astype(np.float64), v is not None))
    meta.pop("capture_id", None)
    extra = {"format": "wireskein-vcd-extra/1", "id": cap.meta.get("capture_id"),
             "tick_hz": [tick.numerator, tick.denominator], "ticks": cap.n_samples,
             "channels": {c.name: {"step": c.step, "phase": c.phase, **({"acquisition": c.acquisition} if c.acquisition else {})}
                          for _, c in logic},
             "analog": {a.name: {"rate_hz": [a.rate_hz.numerator, a.rate_hz.denominator],
                                 "t0_ticks": [a.t0_ticks.numerator, a.t0_ticks.denominator],
                                 "unit": a.unit if volts else "raw", "acquisition": a.acquisition}
                        for _, a, _, volts in analog},
             "meta": meta}
    names = [c.name for _, c in logic] + [a.name for _, a, *_ in analog]
    written = fileformat.plain(names, _plain)
    if not all(re.fullmatch(r"[A-Za-z0-9_]+(\[[0-9]+\])?", n) for n in names):     # (else: read back as they are)
        extra["names"] = names
    if cap.meta.get("lost"):
        extra["lost"] = cap.meta["lost"]
    # every change as (time in timescale units, order, text)
    times, texts = [], []
    for vid, c in logic:
        e = c.edges
        lv = c.initial ^ ((np.arange(len(e)) + 1) & 1)
        times.append(_ticks_to_units(np.asarray(e, np.int64), per_tick))
        texts.append(np.array([f"{int(x)}{vid}" for x in lv], dtype=object))
    for vid, a, vals, _ in analog:
        t_ticks = float(a.t0_ticks) + np.arange(len(vals)) * float(Fraction(tick) / a.rate_hz)
        t = np.round(t_ticks * float(per_tick)).astype(np.int64)
        keep = t >= 0
        # (a VCD begins at 0: the samples before it have no place there, and the first one kept is where it starts)
        if len(keep) and keep.any() and not keep[0]:
            first = Fraction(a.t0_ticks) + int(np.argmax(keep)) * Fraction(tick) / a.rate_hz
            extra["analog"][a.name]["t0_ticks"] = [first.numerator, first.denominator]
        times.append(t[keep])
        texts.append(np.array([f"r{x:.9g} {vid}" for x in vals[keep]], dtype=object))
    allt = np.concatenate(times) if times else np.zeros(0, np.int64)
    allx = np.concatenate(texts) if texts else np.zeros(0, object)
    order = np.argsort(allt, kind="stable")
    # (no `$end` inside it: a name or a note may have one)
    own = json.dumps(extra, default=str, ensure_ascii=False).replace("$", "\\u0024")
    with fileformat.whole_or_not(path) as at, open(at, "w", encoding="utf-8", newline="\n") as f:
        f.write("$version wireskein $end\n")
        f.write(f"$comment {MARK}{own} $end\n")
        f.write(f"$timescale {scale_name} $end\n$scope module capture $end\n")
        for (vid, _), n in zip(logic, written):
            f.write(f"$var wire 1 {vid} {n} $end\n")
        for (vid, *_), n in zip(analog, written[len(logic):]):
            f.write(f"$var real 64 {vid} {n} $end\n")
        f.write("$upscope $end\n$enddefinitions $end\n#0\n$dumpvars\n")
        for vid, c in logic:
            f.write(f"{c.initial}{vid}\n")
        f.write("$end\n")
        last = 0
        for i in order:
            t = int(allt[i])
            if t != last:
                f.write(f"#{t}\n")
                last = t
            f.write(allx[i] + "\n")
        end = round(cap.n_samples * per_tick)
        if end > last:
            f.write(f"#{end}\n")
    return path


_TS = re.compile(r"\s*(\d+)\s*(s|ms|us|ns|ps|fs)\s*")


_RANGE = re.compile(r"(.*?)\[(-?\d+):(-?\d+)\]")


def _variables(head: str, extra: dict) -> dict:
    """The variables in order (the same id under another name: the first kept): id -> (kind, width, name, a vector's
    range as written, [first:last], else width - 1 down to 0). Those of one name in several scopes are told apart by
    their scopes, from where these part (clk and dut.clk); the names WireSkein kept (extra) where a VCD holds none
    of such."""
    out, scopes, scope = {}, {}, []
    for tok in re.finditer(r"\$(scope|upscope|var|comment)\b(.*?)\$end", head, re.S):
        kind, rest = tok.group(1), tok.group(2).split()
        if kind == "scope":
            scope = [*scope, rest[1] if len(rest) > 1 else ""]
        elif kind == "upscope":
            scope = scope[:-1]
        elif kind == "var" and len(rest) >= 4 and rest[2] not in out:
            if not (rest[1].isascii() and rest[1].isdigit()):
                raise ValueError(f"{rest[3]}: a width of {rest[1]!r}")
            vtype, width, vid = rest[0], int(rest[1]), rest[2]
            # NAME[7:0] or NAME [7:0]; a bit of a vector declared alone: NAME[3], NAME [3]
            name = "".join(rest[3:])
            m = _RANGE.fullmatch(name)
            a, b = (int(m.group(2)), int(m.group(3))) if m else (width - 1, 0)
            if m and abs(a - b) + 1 != width:
                m, a, b = None, width - 1, 0
            if width == 1:
                name = f"{m.group(1)}[{a}]" if m else name
            elif vtype != "real" and name.endswith("]") and "[" in name:
                name = name[:name.index("[")]
            out[vid] = (vtype, width, name, (a, b))
            scopes[vid] = scope
    of = {}
    for vid, v in out.items():
        of.setdefault(v[2], []).append(vid)
    for name, same in of.items():
        if len(same) > 1:
            shared = 0
            for level in zip(*(scopes[v] for v in same)):
                if len(set(level)) > 1:
                    break
                shared += 1
            for v in same:
                out[v] = (*out[v][:2], ".".join([*scopes[v][shared:], name]), out[v][3])
    names = fileformat.own_names([v[2] for v in out.values()], extra)
    return {vid: (*v[:2], n, v[3]) for (vid, v), n in zip(out.items(), names)}


def _simulated(head: str) -> bool:
    """Whether a simulator wrote it: named in its $version, or its variables a design's, not an instrument's lines (in
    scopes in one another, or of a kind other than wire and real)."""
    version = "".join(re.findall(r"\$version\b(.*?)\$end", head, re.S)).lower()
    if any(s in version for s in SIMULATORS):
        return True
    depth = 0
    for tok in re.finditer(r"\$(scope|upscope|var|comment)\b(.*?)\$end", head, re.S):
        kind, rest = tok.group(1), tok.group(2).split()
        if kind == "scope":
            depth += 1
        elif kind == "upscope":
            depth = max(depth - 1, 0)
        elif kind == "var" and len(rest) >= 4 and (depth > 1 or rest[0] not in ("wire", "real")):
            return True
    return False


def read_vcd(path: Path) -> Capture:
    if _rust.on("io"):                          # WIRESKEIN_RUST=io (wireskein._rust)
        return _rust.read_vcd(path)
    with fileformat.readable(path):
        return sound(_read_vcd(path), path)


def _read_vcd(path: Path) -> Capture:
    text = Path(path).read_text(encoding="utf-8", errors="replace")
    head, sep, body = text.partition("$enddefinitions")
    if not sep:
        raise ValueError(f"{path}: no $enddefinitions: not a VCD")
    extra = {}
    for m in re.finditer(r"\$comment\s+(.*?)\$end", head, re.S):
        c = m.group(1).strip()
        if c.startswith(MARK):
            try:
                extra = json.loads(c[len(MARK):])
            except ValueError:
                extra = {}
    if extra.get("format") != "wireskein-vcd-extra/1":
        extra = {}                                       # another version's, or none: read as a plain VCD
    ts = re.search(r"\$timescale\s+(.*?)\$end", head, re.S)
    unit = Fraction(1, 10**9)
    if ts:
        m = _TS.fullmatch(ts.group(1).replace("\n", " "))
        if not m:
            raise ValueError(f"{path}: timescale {ts.group(1).strip()!r}")
        if not 1 <= int(m.group(1)) <= 1_000_000:        # (the standard's are 1, 10 and 100)
            raise ValueError(f"{path}: timescale {ts.group(1).strip()!r}")
        unit = int(m.group(1)) * dict(UNITS)[m.group(2)]
    vars_ = _variables(head, extra)                             # id -> (kind, width, name, (first, last))
    changes = {vid: [] for vid in vars_}                 # id -> [(time, value text)]
    t = 0
    xz = 0
    words = body.split()
    i = 1 if words and words[0] == "$end" else 0
    while i < len(words):
        w = words[i]
        i += 1
        c = w[0]
        if c == "#":
            if not w[1:].isdecimal() or not t <= int(w[1:]) < 1 << 63:
                raise ValueError(f"{path}: its time goes from {t} to {w[1:]}")
            t = int(w[1:])
        elif c in "01xXzZ" and len(w) > 1:
            if w[1:] in changes:
                changes[w[1:]].append((t, c))
        elif c in "bB":
            vid = words[i]
            i += 1
            if vid in changes:
                changes[vid].append((t, w[1:]))
        elif c in "rR":
            vid = words[i]
            i += 1
            if vid in changes:
                changes[vid].append((t, w[1:]))
        # $dumpvars / $end / $comment ... and others: skipped
    all_t = [x for ch in changes.values() for x, _ in ch]
    if extra.get("tick_hz"):
        tick = Fraction(*extra["tick_hz"])
        per_tick = (1 / tick) / unit
    else:
        g = 0
        for x in all_t:
            g = math.gcd(g, x)
        g = max(g, 1)
        k = 1
        if _simulated(head):                             # k ticks in the divisor
            gaps = (b - a for ch in changes.values() for (a, _), (b, _) in zip(ch, ch[1:]))
            shortest = min((d for d in gaps if d > 0), default=FINE * g) // g
            k = -(-FINE // shortest)
        per_tick = Fraction(g, k)
        tick = 1 / (per_tick * unit)
    # the recording lasts past its last change, and to the last time written: one with no change after it says how long
    # the lines stayed so (sigrok's, a simulator's) - the stop bit of a last character
    n_ticks = int(extra.get("ticks") or max(math.ceil(max(all_t, default=0) / per_tick) + 1, math.ceil(t / per_tick)))
    if math.ceil(t / per_tick) >= fileformat.TICKS_MAX:
        raise ValueError(f"{path}: its times are past any a recording can have")
    channels, analog, skipped = [], [], []

    def to_ticks(times):
        return np.array([int(Fraction(x) / per_tick) if (Fraction(x) / per_tick).denominator == 1
                         else round(Fraction(x) / per_tick) for x in times], dtype=np.int64)

    def logic(name, seq):
        nonlocal xz
        lv = []
        for x, v in seq:
            if v not in ("0", "1"):                      # x, z (and VHDL's u, w, -)
                xz += 1
                v = "0"
            lv.append((x, int(v)))
        # (the last of those at time 0: what is dumped first, then what the first step makes of it)
        initial = next((v for x, v in reversed(lv) if x == 0), 0)
        e, cur = [], initial
        for x, v in lv:
            if x and v != cur:
                e.append(x)
                cur = v
        own = extra.get("channels", {}).get(name, {})
        at = []
        for x in to_ticks(e).tolist():
            if at and at[-1] == x:                       # there and back at one time (a simulator's steps of no time)
                at.pop()
            else:
                at.append(x)
        channels.append(Channel(name, initial, np.array(at, np.int64), int(own.get("step", 1)), int(own.get("phase", 0)),
                                own.get("acquisition", {})))

    for vid, (vtype, width, name, (first, last)) in vars_.items():
        seq = changes[vid]
        if vtype == "real":
            info = extra.get("analog", {}).get(name)
            ts_ = np.array([x for x, _ in seq], dtype=np.int64)
            vals = np.array([float(v) for _, v in seq])
            if info:
                rate, t0 = Fraction(*info["rate_hz"]), Fraction(*info["t0_ticks"])
            elif len(ts_) >= 2 and len(set(np.diff(ts_).tolist())) == 1:
                rate = 1 / (Fraction(int(ts_[1] - ts_[0])) * unit)
                t0 = Fraction(int(ts_[0])) / per_tick
            else:
                skipped.append({"name": name, "encoding": "vcd real, not evenly spaced"})
                continue
            unit_v = info.get("unit", "V") if info else "V"
            if unit_v == "raw":                          # written from raw values without a conversion
                analog.append(AnalogTrace(name, vals, rate, t0, "analog-f32", unit="raw",
                                          acquisition=info.get("acquisition", {})))
            else:
                analog.append(AnalogTrace(name, vals.astype(np.float32), rate, t0, "analog-f32", unit=unit_v,
                                          acquisition=(info or {}).get("acquisition", {})))
        elif width == 1:
            logic(name, seq)
        elif width > WIDTH_MAX:
            skipped.append({"name": name, "encoding": f"vcd vector of {width} bits"})
        else:
            for k in range(width):
                bits = []
                for x, v in seq:                         # (a value shorter than the vector goes on to the left)
                    v = v.rjust(k + 1, "0" if v[:1] in ("0", "1", "") else v[:1])
                    bits.append((x, v[len(v) - 1 - k]))
                logic(f"{name}[{last + k if first >= last else last - k}]", bits)
    meta = {"vcd_file": str(path), "tick_hz": tick, **extra.get("meta", {})}
    if extra.get("lost"):                 # a failed capture still (wireskein-format §3.4)
        meta.update(lost=extra["lost"], complete=False)
    if extra.get("id"):
        meta["capture_id"] = extra["id"]
    if xz:
        meta["vcd_x_or_z"] = xz
    if skipped:
        meta["vcd_not_read"] = skipped                   # named, not refused: the VCD itself keeps them
    return Capture(float(tick), n_ticks, channels, meta=meta, analog=analog)
