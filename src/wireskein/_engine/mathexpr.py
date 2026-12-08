"""The expressions of math lines (wireskein-format §5.5's `math`), the same as wireskein-io's `mathexpr` to the bit:
analog lines by name, numbers, `+ - * /`, brackets and the functions `abs(x)`, `sqrt(x)`, `integ(x)`, `deriv(x)`,
`avg(x, W)`, `lowpass(x, F)`, `highpass(x, F)` and `median(x, W)`, worked out over the samples of the line named
first, every step in float64 in the order written there (docs/interface.md §2).

parse reads one (ValueError when it does not); eval_lines works it out; unit gives its unit from the lines'."""

from __future__ import annotations

import math
from dataclasses import dataclass

import numpy as np

FUNCS = ("abs", "sqrt", "integ", "deriv", "avg", "lowpass", "highpass", "median")
# the functions of two values: the second a number above 0 (a window in seconds, a corner in Hz)
TWO = {"avg": "a window above 0 seconds", "lowpass": "a corner above 0 Hz", "highpass": "a corner above 0 Hz",
       "median": "a window above 0 seconds"}


@dataclass
class Expr:
    """An expression read: its tree and the lines it names, in the order they first come. A node is ("num", v),
    ("line", i), ("neg", a), ("bin", op, a, b) or ("call", f, a, w) (`w` the second value of a function of two, else
    None)."""
    node: tuple
    lines: list[str]


def _tokens(text: str) -> list:
    out: list = []
    i, n = 0, len(text)
    while i < n:
        c = text[i]
        if c.isspace():
            i += 1
        elif c in "+-*/(),":
            out.append(("op", c))
            i += 1
        elif c.isdigit() and c.isascii() or c == ".":
            s = i
            i += 1
            while i < n:
                d = text[i]
                exp_sign = d in "+-" and text[i - 1] in "eE"
                if d.isascii() and d.isdigit() or d in ".eE" or exp_sign:
                    i += 1
                else:
                    break
            t = text[s:i]
            try:
                v = float(t)
            except ValueError:
                raise ValueError(f"not a number: {t}") from None
            out.append(("num", v))
        elif c in '"`':
            end = text.find(c, i + 1)
            if end < 0:
                raise ValueError(f"{c} not closed")
            out.append(("name", text[i + 1:end]))
            i = end + 1
        elif c.isalnum() or c == "_":
            s = i
            while i < n and (text[i].isalnum() or text[i] in "_."):
                i += 1
            out.append(("name", text[s:i]))
        else:
            raise ValueError(f"not read: {c}")
    return out


class _Parser:
    def __init__(self, toks: list):
        self.toks, self.at, self.lines = toks, 0, []

    def peek(self):
        return self.toks[self.at] if self.at < len(self.toks) else None

    def expect(self, c: str) -> None:
        if self.peek() != ("op", c):
            raise ValueError(f"{c} missing")
        self.at += 1

    def sum(self):
        a = self.product()
        while (t := self.peek()) is not None and t[0] == "op" and t[1] in "+-":
            self.at += 1
            a = ("bin", t[1], a, self.product())
        return a

    def product(self):
        a = self.unary()
        while (t := self.peek()) is not None and t[0] == "op" and t[1] in "*/":
            self.at += 1
            a = ("bin", t[1], a, self.unary())
        return a

    def number(self) -> float:
        neg = self.peek() == ("op", "-")
        if neg:
            self.at += 1
        t = self.peek()
        if t is None or t[0] != "num":
            raise ValueError("a number wanted")
        self.at += 1
        return -t[1] if neg else t[1]

    def unary(self):
        t = self.peek()
        if t is None:
            raise ValueError("a value missing at the end")
        if t == ("op", "-"):
            self.at += 1
            return ("neg", self.unary())
        if t == ("op", "+"):
            self.at += 1
            return self.unary()
        if t == ("op", "("):
            self.at += 1
            n = self.sum()
            self.expect(")")
            return n
        if t[0] == "num":
            self.at += 1
            return ("num", t[1])
        if t[0] == "name" and self.at + 1 < len(self.toks) and self.toks[self.at + 1] == ("op", "("):
            if t[1] not in FUNCS:
                raise ValueError(f"no function {t[1]}")
            self.at += 2
            x = self.sum()
            w = None
            if t[1] in TWO:
                self.expect(",")
                w = self.number()
                if not (math.isfinite(w) and w > 0):
                    raise ValueError(f"{t[1]}: {TWO[t[1]]} wanted")
            self.expect(")")
            return ("call", t[1], x, w)
        if t[0] == "name":
            self.at += 1
            if t[1] not in self.lines:
                self.lines.append(t[1])
            return ("line", self.lines.index(t[1]))
        raise ValueError(f"{t[1]} where a value was wanted")


def parse(text: str) -> Expr:
    p = _Parser(_tokens(text))
    if not p.toks:
        raise ValueError("empty")
    node = p.sum()
    if p.at < len(p.toks):
        raise ValueError("more after the end of the expression")
    if not p.lines:
        raise ValueError("no analog line named")
    return Expr(node, p.lines)


def _join(a: str, sep: str, b: str) -> str:
    if not a and not b:
        return ""
    if not b:
        return a
    if not a:
        return f"1/{b}" if sep == "/" else b
    return f"{a}{sep}{b}"


def unit(node: tuple, units: list[str]) -> str | None:
    """Its unit from the lines' (None: a number, no unit), as wireskein-io's `Node::unit`."""
    k = node[0]
    if k == "num":
        return None
    if k == "line":
        return units[node[1]]
    if k == "neg":
        return unit(node[1], units)
    if k == "call":
        u = unit(node[2], units)
        f = node[1]
        if f in ("abs", "avg", "lowpass", "highpass", "median"):
            return u
        if f == "sqrt":
            return None if u is None else (f"√{u}" if u else u)
        return _join(u or "", "·" if f == "integ" else "/", "s")
    op, ua, ub = node[1], unit(node[2], units), unit(node[3], units)
    if ua is None and ub is None:
        return None
    if op in "+-":
        if ua is None or ub is None:
            return ua if ua is not None else ub
        return ua if ua == ub else "?"
    if ub is None:
        return ua
    if ua is None:
        return ub if op == "*" else (f"1/{ub}" if ub else ub)
    if op == "*":
        return _join(ua, "·", ub)
    return "" if ua == ub else _join(ua, "/", ub)


def _integ(x: np.ndarray, dt: float) -> np.ndarray:
    s = (x[:-1] + x[1:]) / 2.0 * dt
    s = np.where(np.isfinite(s), s, 0.0)
    return np.add.accumulate(np.concatenate([[0.0], s]))[: len(x)] if len(x) else x.copy()


def _deriv(x: np.ndarray, dt: float) -> np.ndarray:
    n = len(x)
    if n < 2:
        return np.full(n, np.nan)
    out = np.empty(n)
    out[1:-1] = (x[2:] - x[:-2]) / (2.0 * dt)
    out[0] = (x[1] - x[0]) / dt
    out[-1] = (x[-1] - x[-2]) / dt
    return out


def window(w: float, dt: float) -> int:
    """The samples a window of `w` seconds takes at `dt` seconds a sample (`avg`)."""
    k = w / dt + 0.5
    return int(math.floor(k)) if math.isfinite(k) and math.floor(k) >= 1 else 1


def _avg(x: np.ndarray, dt: float, w: float) -> np.ndarray:
    k = window(w, dt)
    fin = np.isfinite(x)
    c = np.add.accumulate(np.concatenate([[0.0], np.where(fin, x, 0.0)]))
    bad = np.concatenate([[0], np.cumsum(~fin)])
    i = np.arange(len(x))
    lo = np.maximum(i + 1 - k, 0)
    out = (c[i + 1] - c[lo]) / (i + 1 - lo).astype(np.float64)
    return np.where(bad[i + 1] > bad[lo], np.nan, out)


def _lowpass(x: np.ndarray, dt: float, fc: float) -> np.ndarray:
    rc = 1.0 / (2.0 * math.pi * fc)
    a = dt / (rc + dt)
    out = np.empty(len(x))
    y = None
    for i, v in enumerate(x.tolist()):
        if not math.isfinite(v):
            out[i] = math.nan
            continue
        y = v if y is None else y + a * (v - y)
        out[i] = y
    return out


#: the widest window `median` sorts a block of windows at a time (numpy's): wider ones go through the two heaps
MEDIAN_SORTED_MAX = 32


def _median(x: np.ndarray, dt: float, w: float) -> np.ndarray:
    k = window(w, dt)
    return _median_heaps(x, k) if k > MEDIAN_SORTED_MAX else _median_sorted(x, k)


def _median_sorted(x: np.ndarray, k: int) -> np.ndarray:
    n = len(x)
    out = np.empty(n)
    for i in range(min(k - 1, n)):
        out[i] = np.median(x[: i + 1])
    if n >= k:
        # the full windows a block at a time (np.median copies them: about 4 M values a block)
        view = np.lib.stride_tricks.sliding_window_view(x, k)
        step = max(1, (1 << 22) // k)
        for a in range(0, len(view), step):
            out[k - 1 + a:k - 1 + a + step] = np.median(view[a:a + step], axis=1)
    return out + 0.0                                    # a zero 0.0, never -0.0 (wireskein-io's `median`)


def _median_heaps(x: np.ndarray, k: int) -> np.ndarray:
    """`median` without sorting each window (wireskein-io's `median`): the window's values that are numbers in two
    heaps, the lower half (the most on top) and the upper (the least on top), the lower one as many or one more; a
    value that leaves the window counted out at once and taken out of its heap when it comes to the top."""
    import heapq
    xs = x.tolist()
    n = len(xs)
    lo: list = []                                       # (-value, sample)
    hi: list = []                                       # (value, sample)
    in_lo = bytearray(n)
    n_lo = n_hi = nan = 0
    out = np.empty(n)
    for i, v in enumerate(xs):
        start = i + 1 - k
        if start > 0:
            j = start - 1
            if xs[j] != xs[j]:
                nan -= 1
            elif in_lo[j]:
                n_lo -= 1
            else:
                n_hi -= 1
        while lo and lo[0][1] < start:
            heapq.heappop(lo)
        while hi and hi[0][1] < start:
            heapq.heappop(hi)
        if v != v:
            nan += 1
        else:
            v = v + 0.0
            if (v <= -lo[0][0]) if n_lo else (not n_hi or v <= hi[0][0]):
                heapq.heappush(lo, (-v, i))
                in_lo[i] = 1
                n_lo += 1
            else:
                heapq.heappush(hi, (v, i))
                n_hi += 1
        while n_lo > n_hi + 1:
            while lo[0][1] < start:
                heapq.heappop(lo)
            nv, j = heapq.heappop(lo)
            in_lo[j] = 0
            heapq.heappush(hi, (-nv, j))
            n_lo -= 1
            n_hi += 1
        while n_hi > n_lo:
            while hi[0][1] < start:
                heapq.heappop(hi)
            pv, j = heapq.heappop(hi)
            in_lo[j] = 1
            heapq.heappush(lo, (-pv, j))
            n_hi -= 1
            n_lo += 1
        if len(lo) > 2 * n_lo + 64:
            lo = [h for h in lo if h[1] >= start]
            heapq.heapify(lo)
        if len(hi) > 2 * n_hi + 64:
            hi = [h for h in hi if h[1] >= start]
            heapq.heapify(hi)
        if nan or not n_lo:
            out[i] = math.nan
            continue
        while lo[0][1] < start:
            heapq.heappop(lo)
        a = -lo[0][0]
        if n_lo > n_hi:
            out[i] = a + 0.0
        else:
            while hi[0][1] < start:
                heapq.heappop(hi)
            out[i] = (a + hi[0][0]) / 2.0 + 0.0
    return out


def _eval(node: tuple, cols: list[np.ndarray], n: int, dt: float) -> np.ndarray:
    k = node[0]
    if k == "num":
        return np.full(n, node[1], dtype=np.float64)
    if k == "line":
        return cols[node[1]].copy()
    if k == "neg":
        return -_eval(node[1], cols, n, dt)
    if k == "bin":
        x, y = _eval(node[2], cols, n, dt), _eval(node[3], cols, n, dt)
        return {"+": np.add, "-": np.subtract, "*": np.multiply, "/": np.divide}[node[1]](x, y)
    x = _eval(node[2], cols, n, dt)
    f = node[1]
    if f == "abs":
        return np.abs(x)
    if f == "sqrt":
        return np.sqrt(x)
    if f == "integ":
        return _integ(x, dt)
    if f == "deriv":
        return _deriv(x, dt)
    w = node[3] if node[3] is not None else dt
    if f == "lowpass":
        return _lowpass(x, dt, w)
    if f == "highpass":
        return x - _lowpass(x, dt, w)
    if f == "median":
        return _median(x, dt, w)
    return _avg(x, dt, w)


def value_at(values: np.ndarray, t0: float, dt: float, t: np.ndarray) -> np.ndarray:
    """A line's values at the times `t`, read between its samples (linearly); not a number outside them
    (wireskein-io's `mathexpr::value_at`)."""
    n = len(values)
    if n == 0:
        return np.full(len(t), np.nan)
    x = (t - t0) / dt
    bad = np.isnan(x) | (x < -1e-9) | (x > (n - 1) + 1e-9)
    xs = np.where(bad, 0.0, x)
    i = np.minimum(np.maximum(np.floor(xs), 0.0).astype(np.int64), n - 1)
    f = xs - i.astype(np.float64)
    v0 = values[i]
    nxt = values[np.minimum(i + 1, n - 1)]
    out = np.where((f <= 1e-9) | (i + 1 >= n), v0, v0 + (nxt - v0) * f)
    return np.where(bad, np.nan, out)


def eval_lines(e: Expr, src: list[tuple[np.ndarray, float, float]], dt_s: float) -> np.ndarray:
    """The values of `e` over the samples of its first line; `src` each line's (values, first sample's time, time
    between two) in ticks, `dt_s` the seconds between two samples of the first line (wireskein-io's
    `mathexpr::eval_lines`)."""
    bv, bt0, bdt = src[0]
    n = len(bv)
    with np.errstate(all="ignore"):
        t = bt0 + np.arange(n, dtype=np.float64) * bdt
        cols = [np.asarray(v[:n], dtype=np.float64) if (t0 == bt0 and dt == bdt and len(v) >= n)
                else value_at(np.asarray(v, dtype=np.float64), t0, dt, t) for v, t0, dt in src]
        return _eval(e.node, cols, n, dt_s)
