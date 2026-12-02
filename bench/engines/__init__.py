"""Engines of other directions than WireSkein's own, kept side by side to learn from each other's weak points
(what they showed: below): each maps a capture (a part's changes view) to claims in the
analysis format (protocol, roles, verdict, score, margin, params, evidence, layers), judged by the bench as the main
engine is (bench/algos/e2e/engines.py registers them as trials).

- light:    readers on the lines as captured, candidates by each protocol's least conditions, the best set of claims
- views:    light, read on a fixed family of views (as captured, pulses of a sample out, bounces merged), best per
            candidate
- declarative: protocols as tables (protocols.toml) read by one interpreter; candidates, noise handling and output
            from the declarations alone
- learned:  the views engine's candidates, each given a learnt probability of being right (learned.py, trained on
            the tuning side only), the best set by it
- synth:    the views engine's candidates scored by the share of their lines' changes they explain (the protocol made
            again from what was read), a scale shared by every protocol
- synth_gated: synth, each candidate also past the learnt engine's probability (0.3): its knowledge of which
            readings are mostly wrong as the gate
- nulled:   the views engine's candidates, each fit less the same reader's on a surrogate that keeps the lines'
            own statistics and breaks the protocol's structure (an open-world test, nulled.py)
- <name>_open: an engine's claims with the shapes' open world after it (shapes.opened)
- light_surveyed: light with WireSkein's survey first, only its clocks tried as SCL and SCK
- light_main_<protocol>: light with WireSkein's own engine as its reader of that protocol (the candidates light's)
- cascade:  light_open first, WireSkein's own engine where it leaves an active line without a confirmed claim
- views_upper: the views engine's claims through WireSkein's upper stage (wireskein._upper), as the main engine's
- rust:     WireSkein's core in Rust (crates/), as the package's default gives it: a part's claims as `wireskein
            analyze` does (the engine, the upper stage, the read-fit cap; rust.py; needs the Rust core, wireskein._core)
- rust_core: the Rust engine and upper stage alone, without what analyze tells beside a claim (no read-fit cap): for
            work on the engine's choice, run when named (or with every engine)
- open:     the views engine with shapes that explain a line without naming a protocol (a pulse code) among the
            candidates: they take lines and are not shown (shapes.py)

What they showed (2026-11-22 to 23, the bench's suites, tune and holdout):

- The readers and the views decide what is found; how the claims are chosen hardly does. A small learnt model
  choosing over the main engine's own claims was as right as its hand-made verdicts; the light engines top out at
  their readers whatever chooses.
- Noise is met best in one thin common layer (runs short against the line's own half period or bit taken out) and
  by reading a fixed family of views, the best per candidate, not by rules per protocol.
- A closed world's errors (a line of a protocol the engine does not know read as UART) do not go with a threshold on
  the score, but with another explanation taking the line: shapes.opened after any engine kept every bus read and
  cut the wrong claims by about 70 %, on the same views its readers use (on the lines as captured, noise broke the
  shapes). A line it takes is no rival in the verdict, as the main engine's unknown-sync explains only what no known
  protocol does.
- Few protocols is not light: the cost is in the line combinations tried, and the main engine is faster for its
  survey narrowing them first. light_open first and the main engine where unsure (cascade) took about twice the time
  for the same result; grouping lines by coarse co-activity first, or reading the protocols of distinctive timing
  first (two tiers), lost buses: comparing all at once is better.
- One reader swapped at a time (light_main_<protocol>): UART's and I2C's gap to the main engine is mostly the reader
  (UART's specificity: clock_like, fixed_bits, two_values against decoys); SPI's mostly the candidates made robust to
  noise and the choice.
- The main engine's stages (views, edge choice, bits, frames, score) are entangled: swapping the views changed which
  edge a bus was read on. Parts can be swapped only where each stage hands the next an explicit result.
- Learnt line roles and line relations from the survey's numbers matched or beat the hand rules on the holdout,
  except the rare select role, which needs a threshold of its own.
"""
from __future__ import annotations

import itertools

from . import readers as R

SURE, SURE_MARGIN, LIKELY = 0.85, 0.15, 0.6


def candidates(cap, clocks=None):
    """clocks: the lines that may be a clock (SCL, SCK), all where None.
Every assignment the protocols' least conditions allow, read: [(protocol, roles, fit, params, layers,
    evidence)]. UART: a line of 20 changes or more; I2C: SCL changes no less than SDA, both idle high; SPI: a select
    changes far less than the clock, a data line no more than half again as often."""
    n, rate = cap.n_samples, cap.rate
    act = [c for c in cap.channels if len(c.edges) >= 4]
    out = []
    for c in act:
        if len(c.edges) >= 20:
            r = R.read_uart(c, n, rate)
            if r:
                out.append(("uart", {"data": c.name}, r[0], r[1], r[2], {}))
    for a, b in itertools.permutations(act, 2):
        if clocks is not None and a.name not in clocks:
            continue
        if len(a.edges) < len(b.edges) or a.initial != 1 or b.initial != 1:
            continue
        r = R.read_i2c(a, b, n)
        if r:
            out.append(("i2c", {"scl": a.name, "sda": b.name}, r[0], r[1], r[2], {}))
    for clk in act:
        if clocks is not None and clk.name not in clocks:
            continue
        others = [c for c in act if c is not clk]
        for cs in [None] + others:
            if cs is not None and len(cs.edges) * 8 > len(clk.edges):
                continue
            ds = [d for d in others if d is not cs and len(d.edges) <= 1.5 * len(clk.edges)]
            single = []
            for d in ds:
                r = R.read_spi(clk, [d], cs, n)
                if r and r[0] >= LIKELY:
                    single.append((r[0], d))
            if not single:
                continue
            single.sort(key=lambda x: -x[0])
            datas = [d for _, d in single[:2]]
            r = R.read_spi(clk, datas, cs, n)
            if r:
                roles = {"clk": clk.name, **{f"data{i}": d.name for i, d in enumerate(datas)},
                         **({"cs": cs.name} if cs is not None else {})}
                out.append(("spi", roles, r[0], r[1], r[2], r[3]))
    return out


def claims_of(cands):
    """The best set of claims using each line once, greedily by fit times the lines a claim explains; each claim's
    margin over the best rival sharing a line, its verdict from the two."""
    order = sorted(cands, key=lambda c: (-c[2] * len(set(c[1].values())), -c[2]))
    used, out = set(), []
    for proto, roles, fit, params, layers, ev in order:
        if fit < LIKELY:
            continue
        lines = set(roles.values())
        if lines & used:
            continue
        used |= lines
        # rivals: other readings of these lines; the same protocol on some of the same lines (the bus read without its
        # select, or with fewer data lines) is this reading less complete, no rival
        rivals = [c for c in cands if set(c[1].values()) & lines and (c[0], c[1]) != (proto, roles)
                  and not (c[0] == proto and set(c[1].values()) <= lines)]
        ru = max(rivals, key=lambda c: c[2], default=None)
        margin = fit - (ru[2] if ru else 0.0)
        verdict = "confirmed" if fit >= SURE and margin >= SURE_MARGIN else "likely" if margin >= 0.05 else "ambiguous"
        out.append({"protocol": proto, "roles": roles, "verdict": verdict, "score": round(float(fit), 4),
                    "margin": round(float(margin), 4), "params": params, "evidence": ev, "layers": layers,
                    **({"runner_up": {"protocol": ru[0], "roles": ru[1], "score": round(float(ru[2]), 4)}} if ru else {})})
    return out


def light(cap):
    return claims_of(candidates(cap))


def _views(cap):
    from dataclasses import replace
    from wireskein._engine import views as V
    yield "raw", cap
    yield "despike", replace(cap, channels=[replace(c, edges=V.pulses_out(c.edges, 2 * c.step)) for c in cap.channels])
    yield "debounce", replace(cap, channels=[replace(c, edges=V.bounces_merged(c.edges, 5 * c.step))
                                             for c in cap.channels])


def views_candidates(cap):
    best = {}
    for name, v in _views(cap):
        for c in candidates(v):
            k = (c[0], tuple(sorted(c[1].items())))
            if k not in best or c[2] > best[k][2]:
                best[k] = (*c[:3], {**c[3], "view": name}, *c[4:])
    return list(best.values())


def views(cap):
    return claims_of(views_candidates(cap))


def _declarative(cap):
    import importlib
    return importlib.import_module(__name__ + ".declarative").engine(cap)


def _learned(cap):
    import importlib
    return importlib.import_module(__name__ + ".learned").engine(cap)


def _synth(cap):
    import importlib
    return importlib.import_module(__name__ + ".synth").engine(cap)


def _nulled(cap):
    import importlib
    return importlib.import_module(__name__ + ".nulled").engine(cap)


def _open(cap):
    import importlib
    return importlib.import_module(__name__ + ".shapes").engine(cap)


def with_upper(claims, cap):
    """WireSkein's upper stage (wireskein._upper) on an engine's claims, as on the main engine's: the upper layers
    in each claim's layers, its score and margin raised by their checks, its verdict again by the claims_of rule."""
    from wireskein import _upper
    ups, _ = _upper.run(claims, float(cap.rate))
    for c, up in zip(claims, ups):
        d = up.score - c["score"]
        c["layers"] = {**c.get("layers", {}), **up.layers}
        if d > 0:
            c["score"], c["margin"] = round(up.score, 4), round(c["margin"] + d, 4)
            fit, margin = c["score"], c["margin"]
            c["verdict"] = ("confirmed" if fit >= SURE and margin >= SURE_MARGIN else "likely" if margin >= 0.05
                            else "ambiguous")
    return claims


def _open2(cap):
    import importlib
    return importlib.import_module(__name__ + ".shapes").engine(cap, need_two=True)


def _opened(name):
    def run(cap):
        import importlib
        return importlib.import_module(__name__ + ".shapes").opened(ENGINES[name](cap), cap)
    return run


def light_surveyed(cap):
    """light with WireSkein's survey first (wireskein._engine.survey, without the asynchronous reading): only the
    lines it takes for clocks are tried as SCL and SCK."""
    from wireskein._engine import survey
    sv = survey.survey(cap, asyncs=False)
    return claims_of(candidates(cap, clocks=set(sv.clocks)))


def main_reader(protocol, cap, roles):
    """WireSkein's own engine as a reader: the capture cut to the role lines, the protocol and the roles hinted ->
    (fit, params, layers, evidence) of its best reading with those roles, or None."""
    from dataclasses import replace
    from wireskein._engine import export, staged
    names = set(roles.values())
    sub = replace(cap, channels=[c for c in cap.channels if c.name in names])
    pins = {x: {"protocol": protocol, "role": r} for r, x in roles.items()}
    res = staged.analyze(sub, {"protocols": [protocol], "pins": pins})
    def shape(rs):                         # the roles with the data lines as a set (an engine may number them otherwise)
        return ({k: v for k, v in rs.items() if not k.startswith("data")},
                frozenset(v for k, v in rs.items() if k.startswith("data")))
    got = [n for n in res.roots if n.analyzer == protocol and n.output is not None and shape(n.roles) == shape(roles)]
    if not got:
        return None
    n = max(got, key=lambda n: n.total)
    ev = {k: v for k, v in n.metrics.items() if not isinstance(v, (dict, list))}      # as the analysis exports it
    return float(n.total), dict(n.params), export.layers_of(n), ev


def light_with(protocol, every_pair=False):
    """light with WireSkein's own reader for one protocol (main_reader): how much of the gap is the reader's.
    every_pair (I2C): every two active lines tried as SCL and SDA, not only those light's least conditions allow."""
    def run(cap):
        out = []
        for c in candidates(cap):
            if c[0] != protocol:
                out.append(c)
                continue
            if every_pair:
                continue
            r = main_reader(protocol, cap, c[1])
            if r is not None:
                out.append((c[0], c[1], *r))
        if every_pair:
            act = [c for c in cap.channels if len(c.edges) >= 4]
            for a, b in itertools.permutations(act, 2):
                roles = {"scl": a.name, "sda": b.name}
                r = main_reader(protocol, cap, roles)
                if r is not None:
                    out.append((protocol, roles, *r))
        return claims_of(out)
    return run


def cascade(cap, first="light_open"):
    """A light engine first, WireSkein's own where it is not sure: its claims are taken when every active line (4
    changes or more) is under a confirmed claim of it, else the main engine reads the capture. (The cost of the light
    engine is paid every time; the main engine's only where the light one leaves a line unexplained.)"""
    claims = ENGINES[first](cap)
    active = {c.name for c in cap.channels if len(c.edges) >= 4}
    sure = {x for c in claims if c["verdict"] == "confirmed" for x in c["roles"].values()}
    if active and active <= sure:
        for c in claims:
            c.setdefault("params", {})["cascade"] = first
        return claims
    from wireskein import decode
    return decode.export(decode.analyze(cap), cap, mode="all", alternatives=True)["claims"]


def _views_upper(cap):
    return with_upper(views(cap), cap)


def _synth_gated(cap):
    import importlib
    return importlib.import_module(__name__ + ".synth").engine(cap, gate_prob=0.3)


def _rust(cap):
    import importlib
    return importlib.import_module(__name__ + ".rust").engine(cap)


def _rust_core(cap):
    import importlib
    return importlib.import_module(__name__ + ".rust").engine_core(cap)


ENGINES = {"light": light, "rust": _rust, "rust_core": _rust_core, "views": views, "declarative": _declarative,
           "learned": _learned, "synth": _synth, "synth_gated": _synth_gated,
           "nulled": _nulled, "open": _open, "views_upper": _views_upper, "open2": _open2,
           "cascade": cascade, "light_surveyed": light_surveyed, "light_main_i2c": light_with("i2c"),
           "light_main_i2c_all": light_with("i2c", every_pair=True),
           "light_main_spi": light_with("spi"), "light_main_uart": light_with("uart")}
ENGINES.update({f"{k}_open": _opened(k) for k in ("light", "views", "declarative", "synth", "learned",
                                                   "light_main_uart")})
