"""Fine-grained staged narrowing (T1..T5), built on the common survey.

T1 pin class      static / clock / data / sparse / pulse  (static pins leave here)
T2 grouping       single pins, and clock + correlated pins (+ select) sets
T3 family         sync.select / sync.startstop / sync.gap / async / pulse / lone clock
T4 framing        bits per delimited unit -> spi8, i2c9, other-N; UART character length
T5 hypotheses     decoder parameter sets implied by T1..T4

Every stage keeps several candidates with scores; nothing is decided by a hard
top-1 except where the evaluation shows it is safe. Stages are deliberately
small so they can be measured one by one and merged later.
"""

from __future__ import annotations

import time
from dataclasses import dataclass, field

import numpy as np

from . import kernels as K
from .survey import Survey, survey
from .views import GATE, gated as collapse

CLASSES = ("clock", "data", "sparse", "pulse")


@dataclass
class PinClass:
    name: str
    scores: dict[str, float]
    candidates: list[str]


@dataclass
class Group:
    kind: str                       # "sync" or "single"
    clock: str | None = None
    data: tuple[str, ...] = ()
    select: str | None = None
    pin: str | None = None          # for single
    score: float = 0.0


@dataclass
class Family:
    group: Group
    family: str                     # sync.select / sync.startstop / sync.gap / async / pulse / lone_clock / irregular
    score: float
    evidence: dict = field(default_factory=dict)


@dataclass
class Framing:
    family: Family
    variant: str                    # spi8 / i2c9 / other / uart-L / pulse-other ...
    score: float
    evidence: dict = field(default_factory=dict)


@dataclass
class Taxonomy:
    survey: Survey
    pins: dict[str, PinClass]
    groups: list[Group]
    families: list[Family]
    framings: list[Framing]
    seconds: dict[str, float]


# ---------------- T1 ----------------

def _two_valued(runs: np.ndarray) -> float:
    """1 when runs fall into two well-separated tight clusters."""
    if len(runs) < 8:
        return 0.0
    lr = np.log(runs.astype(np.float64))
    lo, hi = np.quantile(lr, 0.1), np.quantile(lr, 0.9)
    if hi - lo < np.log(1.6):
        return 0.0
    mid = (lo + hi) / 2
    a, b = lr[lr < mid], lr[lr >= mid]
    if min(len(a), len(b)) < 0.1 * len(lr):
        return 0.0
    tight = np.mean(np.abs(a - np.median(a)) < 0.2) * len(a) / len(lr) + np.mean(np.abs(b - np.median(b)) < 0.2) * len(b) / len(lr)
    return float(tight)


def _constant(runs: np.ndarray) -> float:
    if len(runs) < 8:
        return 0.0
    m = np.median(runs)
    return float(np.mean(np.abs(runs - m) <= max(1.0, 0.25 * m)))


def pin_classes(sv: Survey, cap) -> dict[str, PinClass]:
    max_edges = max((f.n_edges for f in sv.features.values()), default=1)
    periods = [ci.period for ci in sv.clocks.values() if ci.period]
    # the fastest clock's gate, at least the couple of ticks a spike or crosstalk lasts (a clock of a few samples a
    # period gates nothing)
    gate = max(min(periods) / GATE, 3.0) if periods else 3.0
    gated_max = max((len(collapse(cap.channel(n).edges, gate)) for n in sv.active), default=1)
    out = {}
    for n in sv.active:
        f = sv.features[n]
        ch = cap.channel(n)
        _, length, level = ch.runs(cap.n_samples)
        inner, ilev = length[1:-1], level[1:-1]
        clock = max(f.scores.get("clock", 0.0), f.scores.get("clock_local", 0.0))
        data = max(f.scores.get("async", 0.0), f.scores.get("irregular", 0.0) * 0.6)
        ratio = f.n_edges / max_edges
        sparse = float(np.clip(1 - np.log10(max(ratio, 1e-6) / 0.01) / 2, 0, 1)) if ratio < 0.2 else 0.0
        pulse = 0.0
        if len(inner) >= 16:
            short_hi, short_lo = inner[ilev == 1], inner[ilev == 0]
            # restrict to runs inside activity (drop the long idle gaps)
            cap_len = np.quantile(inner, 0.9) * 3
            short_hi, short_lo = short_hi[short_hi < cap_len], short_lo[short_lo < cap_len]
            pulse = max(_two_valued(short_lo) * _constant(short_hi), _two_valued(short_hi) * _constant(short_lo))
            pulse *= 1 - clock  # a clock is two-valued trivially only if duty != 50%; keep them apart
        if ratio < 1:
            # sparse counted on the changes the fastest clock's gate leaves too (a select's spikes or crosstalk add
            # changes, and a select so busy is no candidate): the larger kept
            g = len(collapse(ch.edges, gate)) / max(1, gated_max)
            sparse = max(sparse, float(np.clip(1 - np.log10(max(g, 1e-6) / 0.01) / 2, 0, 1)) if g < 0.2 else 0.0)
        sc = {"clock": clock, "data": data, "sparse": sparse, "pulse": pulse}
        best = max(sc.values())
        cands = [k for k, v in sc.items() if v >= 0.2 and v >= 0.5 * best] or [max(sc, key=sc.get)]
        out[n] = PinClass(n, sc, cands)
    return out


# ---------------- T2 ----------------

DATA_PAIR = 0.3
BEST_DATA = 0.15        # a data-line variant of the partners within this of the best
SELECT_BOUNDARY = 0.25  # candidates only; plugins re-measure on the filtered view
SELECTS_TOGETHER = 0.9  # select lines framing this share of the bursts together (one bus, a target on each select:
                        # staged.shared_buses)
SELECT_SET_MAX = 8      # select-like lines on one clock tried in sets (3^n: out, or at either level)


def _select_set(rels, pins) -> list[str]:
    """A target on each select: each line frames only its share of the clock's bursts, the lines never the same
    burst, and together nearly all of them. A line's share may be at either of its levels (the level framing more
    bursts may be the other targets' transfers in its idle level). The lines of every set framing nearly all of them
    (SELECTS_TOGETHER) are returned, those of the set framing the most (then of the fewest lines) first: which set is
    the bus's the readings tell (staged.shared_buses) - the fewest lines may be another bus's select framing most of
    the bursts by chance beside a target of a few (rust plan notes §83: spimultimix-1022's targets of one and two
    windows), and a target's line framing as many as SELECT_BOUNDARY may be past the GROUP_SELECTS framing best
    (spimultimix-571)."""
    opts = []
    for r in rels:
        if r.selects is None or "sparse" not in pins[r.other].candidates:
            continue
        # (a line framing any burst whole, however few: a target of one transfer among many frames a share of the
        # bursts too small for a share to tell it from chance, and the set without it held nearly all of them - which
        # set is the bus's the readings tell, as the Rust core reads every line of few changes as a select; rust plan
        # notes §89: spimulti-482's target of one transfer among 22)
        sets = [set(x.tolist()) for x in (r.selects, r.selects_idle) if x is not None and len(x)]
        if sets:
            opts.append((r, sets))
    if len(opts) < 2:
        return []
    opts.sort(key=lambda o: -max(len(x) for x in o[1]))
    opts = opts[:SELECT_SET_MAX]
    n = max(1, opts[0][0].n_real)
    best: list = [0, 0, ()]
    covering: set = set()          # the line sets framing nearly all the bursts
    lines: dict = {}               # their lines (in the order found)

    def dfs(i, used, chosen):
        if i == len(opts):
            if len(chosen) >= 2 and len(used) >= SELECTS_TOGETHER * n:
                covering.add(frozenset(opts[j][0].other for j in chosen))
                lines.update(dict.fromkeys(chosen))
            if len(chosen) >= 2 and (len(used), -len(chosen)) > (best[0], best[1]):
                best[:] = [len(used), -len(chosen), tuple(chosen)]
            return
        dfs(i + 1, used, chosen)
        for x in opts[i][1]:
            if not (x & used):
                dfs(i + 1, used | x, chosen + [i])
    dfs(0, frozenset(), [])
    _select_set.ambiguous = len(covering) >= 2   # several sets of lines frame the bursts: which are the selects is open
    if best[0] < SELECTS_TOGETHER * n:
        return []
    return [opts[i][0].other for i in dict.fromkeys([*best[2], *lines])]


GROUP_SELECTS = 6      # select candidates a clock's groups take at most (the best framing)
GROUP_SINGLES_SELECTED = 3   # ... and with a select (an SPI's MOSI or MISO alone)
GROUP_SINGLES = 8      # data lines a clock's groups take alone at most (the best keeping)
WHOLE_SELECT = 0.95    # a line framing this share of another clock's transfers is that bus's select
WHOLE_DATA = 0.9       # ... unless it keeps to the clock in hand as data this closely
WHOLE_TRANSFERS = 8    # over this many transfers at least


def groups(sv: Survey, pins: dict[str, PinClass]) -> list[Group]:
    out = []
    # a line that selects every transfer of one clock is that bus's select, no data of another clock (its few
    # changes may fall in another bus's bursts and keep to that clock by chance)
    whole = {}
    for (k, o), r in sv.pairs.items():
        # of a clear clock, over enough transfers that it is no chance, and no data of that clock (a select is not)
        if (r.boundary >= WHOLE_SELECT and r.n_real >= WHOLE_TRANSFERS and r.data_score < DATA_PAIR
                and sv.clocks[k].clock_score >= 0.8):
            whole.setdefault(o, set()).add(k)
    for c in sv.active:
        if "clock" not in pins[c].candidates or c not in sv.clocks:
            continue
        rels = [r for r in sv.partners(c)]
        # (a line that frames this clock's bursts too, as I2C's SDA does its SCL's, stays)
        # (a line keeping to this clock as data as closely as WHOLE_DATA stays though it frames another clock's
        # bursts: a line of short periodic pulses has bursts any quiet line frames)
        data = tuple(sorted(r.other for r in rels if r.data_score >= DATA_PAIR
                            and not (whole.get(r.other, set()) - {c} and r.boundary < 0.5
                                     and r.data_score < WHOLE_DATA)))
        sel = [r.other for r in rels if r.boundary >= SELECT_BOUNDARY and "sparse" in pins[r.other].candidates]
        # (a parallel bus - 30 lines keeping to one clock, eight framing its bursts: a Z80's - made 200 groups of one
        # clock and minutes of reading: the selects that frame best and the lines that keep best, a few each)
        if len(sel) > GROUP_SELECTS:
            bnd = {r.other: r.boundary for r in rels}
            sel = sorted(dict.fromkeys(sel), key=lambda x: -bnd.get(x, 0.0))[:GROUP_SELECTS]
        # (and the lines of the sets of selects, beside them: a target of a single transfer frames too few bursts to
        # be among the best framing - SELECT_SET_MAX of them at most)
        _select_set.ambiguous = False
        sel += [x for x in _select_set(rels, pins) if x not in sel]
        if _select_set.ambiguous:
            sv.select_ambiguous.add(c)
        clk_score = sv.clocks[c].clock_score
        for s in [None, *sel]:
            d_all = tuple(x for x in data if x != s)
            if not d_all:
                continue
            # data-pin subsets: all partners, the strong ones, and each alone
            strong = tuple(x for x in d_all if sv.pairs[(c, x)].data_score >= 0.6)
            # and the ones keeping to it as well as the best (another bus's lines a noise lifts over 0.6 stay out)
            top = max(sv.pairs[(c, x)].data_score for x in d_all)
            best = tuple(x for x in d_all if sv.pairs[(c, x)].data_score >= top - BEST_DATA)
            singles = sorted(d_all, key=lambda x: -sv.pairs[(c, x)].data_score)[:GROUP_SINGLES if s is None
                                                                                 else GROUP_SINGLES_SELECTED]
            variants = {d_all, strong, best, *[(x,) for x in singles]} - {()}
            for d in sorted(variants):          # (a set of tuples: its order is the hash seed's)
                sc = clk_score * float(np.mean([sv.pairs[(c, x)].data_score for x in d]))
                if s:
                    sc *= sv.pairs[(c, s)].boundary
                out.append(Group("sync", clock=c, data=d, select=s, score=sc))
    for n in sv.active:
        pc = pins[n]
        out.append(Group("single", pin=n, score=max(pc.scores.values())))
    return out


# ---------------- T3 ----------------

def _startstop(cap, sv: Survey, clk: str, data: tuple[str, ...]) -> float:
    """Share of clock bursts that open with a data edge while the clock is high
    (START-like) and close with one after the last clock (STOP-like)."""
    ci = sv.clocks[clk]
    c = cap.channel(clk)
    best = 0.0
    for d in data:
        de = cap.channel(d).edges
        if len(de) == 0:
            continue
        clk_hi = c.level_at(de) == 1
        dh = de[clk_hi]
        if len(dh) == 0:
            continue
        b0, b1 = ci.bursts[:, 0], ci.bursts[:, 1]
        # START-like: a data edge while the clock is high in the idle gap before the
        # burst's first clock; STOP-like: one after its last clock (frequency independent)
        gap_before = np.concatenate(([0.0], b1[:-1]))
        gap_after = np.concatenate((b0[1:], [float(cap.n_samples)]))
        j = np.searchsorted(dh, gap_before)
        start = (j < len(dh)) & (dh[np.minimum(j, len(dh) - 1)] <= b0 + (b1 - b0) * 0.05 + 1)
        j = np.searchsorted(dh, b1 - (b1 - b0) * 0.05)
        stop = (j < len(dh)) & (dh[np.minimum(j, len(dh) - 1)] <= gap_after)
        best = max(best, float(np.mean(start & stop)))
    return best


def families(sv: Survey, cap, pins: dict[str, PinClass], gs: list[Group]) -> list[Family]:
    out = []
    for g in gs:
        if g.kind == "sync":
            if g.select:
                out.append(Family(g, "sync.select", g.score))
                continue
            ss = _startstop(cap, sv, g.clock, g.data)
            out.append(Family(g, "sync.startstop", g.score * ss, {"startstop": ss}))
            out.append(Family(g, "sync.gap", g.score * (1 - ss), {"startstop": ss}))
        else:
            sc = pins[g.pin].scores
            out.append(Family(g, "async", sc["data"] * (1 - 0.5 * sc["clock"])))
            out.append(Family(g, "pulse", sc["pulse"]))
            out.append(Family(g, "lone_clock", sc["clock"]))
    return out


# ---------------- T4 ----------------

def _window_bits(cap, clk: str, sel: str, sv: Survey) -> np.ndarray:
    c, s = cap.channel(clk), cap.channel(sel)
    rising = c.edges[K.edge_levels(c.edges, c.initial) == 1]
    start, length, level = s.runs(cap.n_samples)
    idle = sv.features[sel].idle_level
    act = level != idle
    win = np.stack([start[act], start[act] + length[act]], 1)
    inside, k = K.in_windows(win, rising)
    counts = np.bincount(k[inside], minlength=len(win)) if inside.any() else np.zeros(len(win), np.int64)
    return counts[counts > 0]


def framings(sv: Survey, cap, fams: list[Family]) -> list[Framing]:
    out = []
    for fm in fams:
        g = fm.group
        if fm.family in ("sync.startstop", "sync.gap"):
            bits = sv.clocks[g.clock].bits
            m9 = float(np.mean(np.isin(bits % 9, (0, 1))))
            m8 = float(np.mean(bits % 8 == 0))
            if fm.family == "sync.startstop":
                out.append(Framing(fm, "i2c9", fm.score * m9, {"mod9": m9}))
                vals, cnt = np.unique(bits, return_counts=True)
                top = vals[np.argsort(cnt)[::-1][:3]].tolist()
                out.append(Framing(fm, "startstop-other", fm.score * (1 - m9), {"top_bits": top}))
            else:
                out.append(Framing(fm, "spi8", fm.score * m8, {"mod8": m8}))
                out.append(Framing(fm, "gap-other", fm.score * (1 - m8), {"mod8": m8}))
        elif fm.family == "sync.select":
            bits = _window_bits(cap, g.clock, g.select, sv)
            m8 = float(np.mean(bits % 8 == 0)) if len(bits) else 0.0
            out.append(Framing(fm, "spi8", fm.score * m8, {"mod8": m8, "windows": int(len(bits))}))
            out.append(Framing(fm, "select-other", fm.score * (1 - m8), {"mod8": m8}))
        elif fm.family == "async":
            a = sv.asyncs.get(g.pin)
            if a and a.char_bits:
                best = a.char_bits[0][1]
                for L, r in a.char_bits:
                    if r >= best - 0.02:
                        out.append(Framing(fm, f"uart-L{L}", fm.score * r, {"char_bits": L}))
            else:
                out.append(Framing(fm, "uart-L?", fm.score * 0.5))
        else:
            out.append(Framing(fm, fm.family + "-other", fm.score))
    return out


def classify(cap, sv: Survey | None = None) -> Taxonomy:
    t = {}
    t0 = time.perf_counter()
    sv = sv or survey(cap)
    t["survey"] = time.perf_counter() - t0
    t0 = time.perf_counter()
    from . import methods
    pins = methods.get("pin_classes", pin_classes)(sv, cap)
    t["T1"] = time.perf_counter() - t0
    t0 = time.perf_counter()
    gs = groups(sv, pins)
    t["T2"] = time.perf_counter() - t0
    t0 = time.perf_counter()
    fams = families(sv, cap, pins, gs)
    t["T3"] = time.perf_counter() - t0
    t0 = time.perf_counter()
    frs = framings(sv, cap, fams)
    t["T4"] = time.perf_counter() - t0
    return Taxonomy(sv, pins, gs, fams, frs, t)
