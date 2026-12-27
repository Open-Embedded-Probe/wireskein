"""The analysis: WireSkein's engine reads the buses, then the upper stage (wireskein._upper) reads what rides on the
claims it chose (docs/design.md §3.3).

The engine is the Rust core's (wireskein._core, built into the wheel: bench/notes/2026-11-24-rust-plan.ja.md §51)
unless WIRESKEIN_ENGINE=python names Python's (kept to compare the two and as a way out), or WIRESKEIN_RUST names
parts without the engine (wireskein._rust), or the Rust core was not built (a source tree without `uv sync`). The
Rust core's claims, in the analysis format, go through the same upper stage; what needs the Python engine's own
readings (a decode spec's buses, segments, verify's I2C / SPI / UART checks) stays Python's, said once on stderr."""
from __future__ import annotations

import json
import os
import re
import sys
from dataclasses import dataclass, field

import numpy as np

from . import _rust, _upper
from ._engine import copies, pdm, staged

ENGINE_ENV = "WIRESKEIN_ENGINE"
ENGINES = ("python", "rust")


def engine() -> str:
    """The engine: "rust" (the default) or "python", as WIRESKEIN_ENGINE names it; without it, Rust's when the engine
    is one of the Rust parts (wireskein._rust: every part by default, or WIRESKEIN_RUST=engine), else Python's.
    WIRESKEIN_ENGINE=python contradicts WIRESKEIN_RUST naming the engine, and WIRESKEIN_ENGINE=rust WIRESKEIN_RUST
    naming parts without it."""
    v = os.environ.get(ENGINE_ENV, "").strip().lower()
    if v and v not in ENGINES:
        raise ValueError(f"{ENGINE_ENV}={v!r}: one of {', '.join(ENGINES)}")
    if _rust.named():
        if v == "python" and _rust.on("engine"):
            raise ValueError(f"{ENGINE_ENV}=python and {_rust.RUST_ENV}=engine: name one engine")
        if v == "rust" and not _rust.on("engine") and _rust.parts():
            raise ValueError(f"{ENGINE_ENV}=rust and {_rust.RUST_ENV} without engine: name one engine")
    if v:
        return v
    return "rust" if _rust.on("engine") else "python"


def analyze(view, hints: dict | None = None, readings: bool = False):
    """The engine's result after the upper stage. readings: every reading kept in res.roots, claimed or not (a decode
    spec's buses; the Python engine keeps them always). Protocol tables besides decl/ (staged.PROTOCOL_TABLES) are
    the Python engine's: with them it reads, whatever the engine named."""
    if engine() == "rust" and not staged.PROTOCOL_TABLES:
        return rust(view, hints, readings)
    return main(view, hints)


def main(view, hints: dict | None = None):
    """The main engine's claims, then the upper stage on them (wireskein._upper): each claim's upper readings
    (claim.upper), its score raised by them, its margin raised as much, its verdict made again by the engine's rule;
    the UART pairs' relations (res.relations)."""
    res = copies.settle(view, hints, staged.analyze(view, hints), lambda v: staged.analyze(v, hints))
    res.hints = hints
    displays_without_select(view, res.claims, hints)
    command_lines(view, res.claims, res.roots)
    three_lines_and_no_select(res.claims, hints)
    res.claims = pdm.no_claims(view, hints, res.claims)
    mine = [c for c in res.claims if not c.bus and c.node.output is not None]
    ups, res.relations = _upper.run([reading(c.node, c.total) for c in mine], float(view.rate), hints)
    for c, up in zip(mine, ups):
        c.upper = up
        d = up.score - c.total
        if d:
            c.total, c.margin = up.score, c.margin + d
            c.verdict = staged.regrade(c, c.total, c.margin)
        for m in up.devices if c.protocol == "spi" else ():
            if "dc_pin" in m.evidence:
                _no_select(c, m.evidence["dc_pin"], res.roots)
    name_directions(res.claims)
    directions_by_name(res.claims)
    name_device(res.claims)
    return res


def three_lines_and_no_select(claims, hints: dict | None) -> None:
    """An SPI of three data lines and no select is no surer than ambiguous, but where the hints name its clock: an SPI
    has one, two or four, and a JTAG too coarsely recorded to be followed is just such three (TMS, TDI, TDO), all in
    whole bytes where its adapter clocks it by eights. As the Rust core's."""
    named = (hints or {}).get("pins") or {}
    for c in claims:
        if c.protocol == "spi" and len(c.roles) == 4 and "data2" in c.roles and c.roles["clk"] not in named:
            c.margin, c.verdict = 0.0, "ambiguous"


DIRECTION_CHANCE = 0.01   # the most chance that two lines of random bits give one of them as many of an SPI bus's
                          # transfers in which it sends while the other holds still through the first word as its MOSI
                          # has, for that line to be named its MOSI (sender; crates/wireskein-core spi.rs; rust plan
                          # notes §82, §89)
DIRECTION_WORD = 8        # bits: a command's word, the answer's line holding still through it
_NUMBERED = re.compile(r"data\d+")


def _first_change(hexs: str, lsb: bool) -> int | None:
    """Where a transfer's bits sent on one line first change (bits in the order sent: lsb, each byte's lowest first),
    None when they never do."""
    first, k = None, 0
    for i in range(len(hexs) // 2):
        try:
            b = int(hexs[2 * i:2 * i + 2], 16)
        except ValueError:
            return None
        for j in range(8):
            bit = (b >> j) & 1 if lsb else (b >> (7 - j)) & 1
            if first is None:
                first = bit
            elif bit != first:
                return k
            k += 1
    return None


def sender(transfers: list, lines: list) -> str | None:
    """Of two data lines, the one that sends while the other holds still through the first word (DIRECTION_WORD) in
    most of the transfers of a word or more on both, and in more of them than two lines of random bits would give it
    but by DIRECTION_CHANCE (a line of random bits holds still through a word one time in 2^(word - 1), either line
    one in 2^(word - 2)): a controller sends a command in every transfer and the target answers after it, its line
    idle meanwhile. Which line moves first (rust plan notes §82) random bits give to one line or the other half the
    time, and the tail at 1 % named one random bus in a hundred, half the wrong way round (§89). None when no line
    does so. Where the other line holds still to the end of every such transfer, it may as well be the controller's, with
    nothing to say to a converter that only answers: told so only where each of them is of the one line and the names do
    not say otherwise. transfers: (transfer, lsb) pairs, each with its bit order. As the Rust core's spi::sender."""
    from ._engine.declarative import binomial_tail
    w = DIRECTION_WORD
    votes, answered, total = [0, 0], [False, False], 0
    for t, lsb in transfers:
        hexs = [t.get(ln) for ln in lines]
        if not all(isinstance(h, str) for h in hexs) or 4 * min(len(h) for h in hexs) < w:
            continue
        total += 1
        first = [_first_change(h, lsb) for h in hexs]
        still = [k is None or k >= w for k in first]
        if still[0] != still[1]:
            i = still.index(False)
            votes[i] += 1
            answered[i] |= first[1 - i] is not None
    says = [_named_direction(ln) for ln in lines]

    def otherwise(i: int) -> bool:
        return votes[1 - i] > 0 or says[i] == "miso" or says[1 - i] == "mosi"
    chance = 0.5 ** (w - 2)
    return next((lines[i] for i in (0, 1)
                 if 2 * votes[i] > total and binomial_tail(total, votes[i], chance) <= DIRECTION_CHANCE
                 and (answered[i] or not otherwise(i))), None)


DC_COMMANDS = 2     # commands with what goes with them, seen on the line that tells them apart, for it to be named so


def command_select(transfers: list, lines: list) -> str | None:
    """Of an SPI bus's data lines, the one a display's controller tells commands from data by (D/C, RS, A0; an
    ILI9341's, an SSD1306's): low through a command's byte, high through what goes with it. It holds its level through
    every byte; where it changes inside a transfer, that begins with a command, each command of one byte before its
    data; where the select is let go in between, whole transfers of commands and whole ones of data. A chip that
    answers only FF after its command looks like it, but what goes with the commands is then the clocks for the
    answer, one level all along on the other lines: a display is sent something. None: no line does so. As the Rust
    core's spi::command_select."""
    def one(ln):
        inside = low = high = 0
        sent = False
        for t in transfers:
            h = t.get(ln)
            if not isinstance(h, str) or not h or len(h) % 2:
                return False
            v = [h[k:k + 2] for k in range(0, len(h), 2)]
            if any(x not in ("00", "ff") for x in v):
                return False
            if "00" in v and "ff" in v:
                runs = [len(r) for r in "".join("c" if x == "00" else " " for x in v).split()]
                whole = runs[:-1] if v[-1] == "00" else runs       # (the last may have its data in the next transfer)
                if v[0] == "ff" or any(n != 1 for n in whole):
                    return False
                inside += len(whole)
            elif "00" in v:
                low += 1
            else:
                high += 1
            for o in lines:
                b = t.get(o) if o != ln else None
                if isinstance(b, str):
                    sent |= any(x == "ff" and b[2 * k:2 * k + 2] not in ("", "00", "ff") for k, x in enumerate(v))
        return sent and inside + min(low, high) >= DC_COMMANDS
    return next((ln for ln in lines if one(ln)), None)


def _no_select(c, dc: str, roots) -> None:
    """A claim whose line `dc` tells a display's commands: the reading of the bus with that line as its select is no
    rival of it any more; its margin is over the next one."""
    other = c.runner_up
    if other is None or other.analyzer != "spi" or other.roles.get("cs") != dc:
        return
    lines = set(c.roles.values())
    rest = [float(n.total) for n in roots if lines & set(n.roles.values())
            and not (n.analyzer == "spi" and n.roles.get("clk") == c.roles["clk"])]
    c.runner_up, c.margin = None, c.total - max(rest, default=0.0)
    c.verdict = staged.regrade(c, c.total, c.margin)


def command_lines(view, claims, roots=()) -> None:
    """The SPI claims read over with the line that tells a display's commands from data, where one that no claim has
    does so: it moves between the transfers as often as in them (low before the select, or between a command and its
    data), as no data line does, so the reading left it out. By its look (command_select) where the bus has a select;
    without one, or where several commands come before their data (a small OLED's), only by what is said (display.py).
    As the Rust core's spi::with_command_line. roots: every reading (_no_select)."""
    from dataclasses import replace

    from ._engine import display
    used = {ln for c in claims for ln in c.roles.values()}
    for c in claims:
        lay = getattr(c.node, "layers", None) or {}
        sb, fr = lay.get("bits"), lay.get("frames")
        if (c.protocol != "spi" or c.bus or sb is None or fr is None or not 1 <= len(sb.data) <= 2
                or (c.params.get("word_bits") or 8) != 8):
            continue
        spans = [(a, a + (b - a) // 8 * 8) for a, b in fr.bounds.tolist() if b > a]
        for ch in view.channels:
            e = np.asarray(ch.edges, np.int64)
            if ch.name in used or len(e) < DC_COMMANDS:
                continue
            level = (int(ch.initial) + np.searchsorted(e, sb.t, "right")) % 2
            told, commands = [], 0
            for a, b in spans:
                v = level[a:b].reshape(-1, 8)
                if not len(v) or (v != v[:, :1]).any():
                    break
                told.append(v[:, 0])
                commands += int(np.count_nonzero(np.diff(v[:, 0], prepend=1) == -1))
            if len(told) != len(spans) or len(e) > 2 * (commands + 1):
                continue
            items = c.node.output.items["lines"]
            whole = [k for k, (a, b) in enumerate(fr.bounds.tolist()) if b > a]
            rows = []
            for k, v, (a, _) in zip(whole, told, spans):
                sent = {d: bytes(x & 0xFF for x in items[d][k].tolist()).hex()[:2 * len(v)] for d in sb.data}
                rows.append({"s": int(sb.t[a]), **sent, ch.name: "".join("ff" if x else "00" for x in v.tolist())})
            if "cs" not in c.roles or command_select(rows, [*sb.data, ch.name]) != ch.name:
                says = display.read({"transfers": rows, "bits": {"t": sb.t}}, c.params)
                if says is None or says[2].get("dc_pin") != ch.name:
                    continue
            role = f"data{len(sb.data)}"
            line = [np.zeros(0, np.int64)] * len(items[sb.data[0]])
            for k, v in zip(whole, told):
                line[k] = v.astype(np.int64) * 0xFF
            items[ch.name] = line
            sb = replace(sb, data=(*sb.data, ch.name), bits=np.vstack([sb.bits, level.astype(sb.bits.dtype)[None]]))
            c.node.layers = {**lay, "bits": sb, "frames": replace(fr, source=sb)}
            c.roles = c.node.roles = {**c.roles, role: ch.name}
            used.add(ch.name)
            _no_select(c, ch.name, roots)
            break


def displays_without_select(view, claims, hints: dict | None) -> None:
    """A display with no select of its own, claimed as two targets of one bus (what is sent while its command line is
    low, as if that line were a select, and the rest): the one claim of that bus, its clock and data read by themselves,
    where that line then tells its commands (display.py; the Rust core's displays_without_select)."""
    def data(c):
        return sorted(ln for r, ln in c.roles.items() if r not in ("clk", "cs"))

    def part(names):
        return type(view)(view.rate, view.n_samples, [ch for ch in view.channels if ch.name in names])
    for free in [c for c in claims if c.protocol == "spi" and c.bus and "cs" not in c.roles]:
        on = [c for c in claims if c.bus == free.bus]
        dc = next((c.roles["cs"] for c in on if "cs" in c.roles), None)
        if (dc is None or len(on) != 2 or any(data(c) != data(free) for c in on)
                or dc in ((hints or {}).get("pins") or {})):
            continue
        lines = {free.roles["clk"], *data(free)}
        alone = [c for c in staged.analyze(part(lines), hints).claims
                 if c.protocol == "spi" and not c.bus and "cs" not in c.roles]
        command_lines(part(lines | {dc}), alone)
        got = next((c for c in alone if dc in c.roles.values()), None)
        if got is not None:
            claims[next(i for i, c in enumerate(claims) if c is on[0])] = got
            claims[:] = [c for c in claims if c.bus != free.bus]


# (not SDI and SDO: a part's names, or as often its controller's, the other way about)
_SENDS = {"MOSI", "COPI", "SI", "DI", "DIN", "SPIMOSI"}
_ANSWERS = {"MISO", "CIPO", "SO", "DO", "DOUT", "SPIMISO"}
_CONTROL = {"SCK", "SCLK", "CLK", "SPICLK", "SCLOCK", "CS", "NCS", "CSN", "CSB", "SS", "NSS", "SSN", "SSEL", "SEL", "CE",
            "SPICS", "CSX"}


def _named_direction(line: str) -> str | None:
    """"mosi" or "miso" where a line's name says it is (named::role)."""
    for w in re.split(r"[\W_]+", line.upper()):
        w = w.rstrip("0123456789")
        if w in _SENDS | _ANSWERS | _CONTROL:
            return "mosi" if w in _SENDS else "miso" if w in _ANSWERS else None
    return None


def directions_by_name(claims) -> None:
    """The data lines of the SPI claims whose signal does not tell which is which (direction "unknown"), by their names:
    MOSI, MISO and the like (direction "names"). As the Rust core's (named::directions)."""
    other = {"mosi": "miso", "miso": "mosi"}
    for c in claims:
        if c.protocol != "spi" or c.params.get("direction") != "unknown":
            continue
        data = {r: ln for r, ln in sorted(c.roles.items()) if r.startswith("data")}
        says = [_named_direction(ln) for ln in data.values()]
        if len(says) == 2 and None in says and says != [None, None]:        # (one named tells the other)
            says = [s or other[says[1 - k]] for k, s in enumerate(says)]
        if None in says or len(says) > 2 or len(set(says)) != len(says):
            continue
        roles = {r: ln for r, ln in c.roles.items() if r not in data}
        c.roles = dict(sorted({**roles, **dict(zip(says, data.values()))}.items()))
        c.params = {**c.params, "direction": "names"}


def name_directions(claims) -> None:
    """The SPI claims' data lines named by direction where it can be told (docs/analysis-format.md §3.1: mosi,
    miso), once for each bus: the claims of one clock and the same data lines (a bus's targets, each on its select)
    are named alike, from all of their transfers and device packs (rust plan notes §82). The line a device pack the
    bus fits (identified or consistent) read its commands on is MOSI; else of two lines the one sending while the
    other holds still through the first word in most of the transfers, past chance (sender, §89). Where it cannot be told, the lines keep their numbers (data0, data1) and
    params' direction is "unknown". A display's line that tells commands from data is dc (command_select), and is none
    of them. A bus of more data lines (quad SPI) keeps its numbers; a claim named already (by
    hints) is left as it is. As the Rust core's stage names them (spi::name_directions)."""
    buses: dict = {}
    for c in claims:
        if c.protocol != "spi" or "mosi" in c.roles or "miso" in c.roles:
            continue
        lines = sorted(ln for r, ln in c.roles.items() if _NUMBERED.fullmatch(r))
        if not lines or len(lines) > 3:
            continue
        buses.setdefault((c.roles.get("clk", ""), tuple(lines)), []).append(c)
    for (_, lines), members in sorted(buses.items()):
        lines = list(lines)
        ups = [getattr(c, "upper", None) for c in members]
        from ._engine import export
        transfers = [(t, c.params.get("bit_order") == "lsb") for c, up in zip(members, ups)
                     for t in export.layers_of(c.node, up).get("transfers") or [] if isinstance(t, dict)]
        # (the line a display's commands were told by, else the one that looks like it)
        dc = next((m.evidence["dc_pin"] for up in ups for m in getattr(up, "devices", None) or []
                   if m.evidence.get("dc_pin") in lines), None)
        if dc is None and len(lines) > 1:
            dc = command_select([t for t, _ in transfers], lines)
        if dc is None and len(lines) > 2:
            continue
        lines = [ln for ln in lines if ln != dc]
        told = dc is not None or any(c.params.get("dc") for c in members)
        mosi = next((m.evidence.get("command_pin") for up in ups for m in getattr(up, "devices", None) or []
                     if m.level in ("identified", "consistent") and m.evidence.get("command_pin") in lines), None)
        if mosi is None and len(lines) == 2:
            mosi = sender(transfers, lines)
        if mosi is None and told and len(lines) == 1:
            mosi = lines[0]                    # (what a display is sent)
        # (a part that only answers: a thermocouple's converter, a shift register read in)
        answers = mosi is None and len(lines) == 1 and (any(c.params.get("load") for c in members) or any(
            m.evidence.get("answer_pin") == lines[0] for up in ups for m in getattr(up, "devices", None) or []))
        for c in members:
            if dc is not None:
                c.roles = dict(sorted({**{r: ln for r, ln in c.roles.items() if ln != dc}, "dc": dc}.items()))
            if answers:
                roles = {r: ln for r, ln in c.roles.items() if not _NUMBERED.fullmatch(r)}
                c.roles = dict(sorted({**roles, "miso": lines[0]}.items()))
                continue
            if mosi is None:
                # (in key order, as the core's map)
                c.params = dict(sorted({**c.params, "direction": "unknown"}.items()))
                continue
            roles = {r: ln for r, ln in c.roles.items() if not _NUMBERED.fullmatch(r)}
            roles["mosi"] = mosi
            roles.update({"miso": ln for ln in lines if ln != mosi})
            c.roles = dict(sorted(roles.items()))


def name_device(claims) -> None:
    """A chip framed as I2C is, with no address (a TM1637), said beside its bus (params' device), whose transactions
    mean nothing by themselves. As the Rust core's stage."""
    for c in claims:
        up = getattr(c, "upper", None)
        ds = up.layers.get("devices") if up is not None and c.protocol == "i2c" else None
        if ds and ds[0]["device"] == "TM1637":
            c.params = dict(sorted({**c.params, "device": "TM1637"}.items()))


_told: set = set()


def python_only(what: str) -> None:
    """Under WIRESKEIN_ENGINE=rust or WIRESKEIN_RUST naming the engine (asked for, not the default), say once that
    `what` is read by the Python engine (it needs its readings)."""
    asked = os.environ.get(ENGINE_ENV, "").strip().lower() == "rust" or _rust.named()
    if asked and engine() == "rust" and what not in _told:
        _told.add(what)
        print(f"wireskein: {ENGINE_ENV}=rust: {what} read by the Python engine", file=sys.stderr)


# ---------------- the Rust core ----------------

@dataclass
class ForeignNode:
    """A reading of another engine as the export and the upper stage take it: the analysis format's claim (its
    layers already as the format has them: own_layers, export.layers_of)."""
    analyzer: str
    params: dict
    roles: dict
    total: float
    metrics: dict
    own_layers: dict
    output: object = True          # (a reading with output, as the Python engine's nodes that read something)


@dataclass
class ForeignResult:
    """The claims of another engine, as wireskein.decode and the export take a result."""
    claims: list
    hints: dict | None = None
    relations: list = field(default_factory=list)
    engine: str = "rust"
    others: list = field(default_factory=list)      # the readings not claimed (when asked for)

    @property
    def roots(self) -> list:
        return [c.node for c in self.claims] + self.others


_RANK = {"ambiguous": 0, "likely": 1, "confirmed": 2}


def _core():
    try:
        from . import _core as core
    except ImportError as e:
        raise RuntimeError(f"{ENGINE_ENV}=rust needs the Rust core (wireskein._core), built into the wheel (from a "
                           f"source tree: uv sync, or pip install .): {e}") from None
    return core


def rust(view, hints: dict | None = None, readings: bool = False) -> ForeignResult:
    """The Rust core's claims (wireskein._core.analyze, the analysis format), then the upper stage on them as main
    does: each claim's score raised by its upper readings, its margin as much, its verdict made again by the same rule
    (never lowered: the Rust core's rival readings are not told), the UART pairs' relations."""
    import numpy as np
    core = _core()
    chans = [(c.name, int(c.initial), np.ascontiguousarray(c.edges, dtype=np.int64)) for c in view.channels]
    # the engine's claims alone: the upper stage is Python's here (its device packs, definitions directories)
    out = json.loads(core.analyze(float(view.rate), int(view.n_samples), chans, json.dumps(hints), upper=False))
    claims = []
    for d in out:
        n = ForeignNode(d["protocol"], dict(d.get("params") or {}), dict(d["roles"]), float(d["score"]),
                        dict(d.get("evidence") or {}), dict(d.get("layers") or {}))
        claims.append(staged.Claim(d["protocol"], dict(d["roles"]), dict(n.params), float(d["score"]),
                                   float(d["margin"]), d["verdict"], n, None, bus=d.get("bus")))
    res = ForeignResult(claims, hints)
    if readings:
        # (the readings no claim is: each by its protocol and roles, the best one; a claim's own reading left out)
        held = {(c.protocol, tuple(sorted(c.roles.items()))) for c in claims}
        best: dict = {}
        for d in json.loads(core.readings(float(view.rate), int(view.n_samples), chans, json.dumps(hints))):
            key = (d["protocol"], tuple(sorted(d["roles"].items())))
            if key not in held and (key not in best or d["score"] > best[key]["score"]):
                best[key] = d
        res.others = [ForeignNode(d["protocol"], dict(d.get("params") or {}), dict(d["roles"]), float(d["score"]),
                                  dict(d.get("evidence") or {}), dict(d.get("layers") or {})) for d in best.values()]
    mine = [c for c in claims if not c.bus]          # (a target of a bus of several: as main leaves it)
    ups, res.relations = _upper.run([reading(c.node, c.total) for c in mine], float(view.rate), hints)
    for c, up in zip(mine, ups):
        c.upper = up
        d = up.score - c.total
        if d:
            c.total, c.margin = up.score, c.margin + d
            v = staged.regrade(c, c.total, c.margin)
            if _RANK.get(v, -1) > _RANK.get(c.verdict, -1):
                c.verdict = v
    name_directions(claims)
    directions_by_name(claims)
    name_device(claims)
    return res


def reading(node, score: float | None = None) -> dict:
    """A reading of the main engine as the upper stage takes it: the bus as the analysis exports it."""
    from ._engine import export
    return {"protocol": node.analyzer, "roles": dict(node.roles), "params": dict(node.params),
            "score": float(node.total if score is None else score), "layers": export.layers_of(node)}


def upper_of(node, rate: float, hints: dict | None = None, claims=()):
    """The upper stage on one reading of the main engine (a bus named by a spec, a test's): its claim's when it is
    one, else read alone (no pairs)."""
    c = next((c for c in claims if c.node is node and getattr(c, "upper", None) is not None), None)
    if c is not None:
        return c.upper
    return _upper.finish(_upper.read(reading(node), rate, hints))
