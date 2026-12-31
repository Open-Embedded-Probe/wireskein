"""What was given to an analysis, looked at before it runs: --hint, --spec and --select (and the MCP server's arguments
of the same names). A key that is none, a protocol there is not: refused with those there are, as the analysis would
pass them by without a word and answer something else than was asked. (Rust: wireskein-cli's given.rs.)"""

from __future__ import annotations

import json
import re
import sys
from functools import lru_cache
from pathlib import Path

A_BUS = '{"protocol": "i2c", "pins": {"scl": "SCL", "sda": "SDA"}}'
HINTS_LOOK = '{"protocols": ["i2c"], "pins": {"TX": {"protocol": "uart", "baud": 9600}}}'


@lru_cache
def keys() -> dict:
    """The keys hints, a spec and a spec's bus take, and the settings of the protocols that have some
    (docs/analysis-format.md §1, §4.1)."""
    return json.loads((Path(__file__).parent / "decl/given_keys.json").read_text(encoding="utf-8"))


def apart(a: str, b: str) -> int:
    """How many letters two words are apart: put in, left out or changed."""
    row = list(range(len(b) + 1))
    for i, x in enumerate(a, 1):
        last, row[0] = row[0], i
        for j, y in enumerate(b, 1):
            last, row[j] = row[j], min(row[j] + 1, row[j - 1] + 1, last + (x != y))
    return row[-1]


def meant(word: str, choices) -> str:
    """", did you mean X?" of the choice nearest a word mistyped (half its letters right at least, or the same letters in
    another order: `bus` is no i2s, `ic2` is i2c); "" when none is near."""
    near = min(((d, c) for c in choices if (d := apart(word, c)) <= 2
                and (2 * d <= max(len(word), len(c)) or sorted(word) == sorted(c))), default=None)
    return f", did you mean {near[1]}?" if near else ""


def not_there(what: str, miss, there) -> str:
    """Names asked for that are not in a recording, with those that are."""
    return f"{what} not in the capture: {', '.join(miss)} (those there are: {', '.join(dict.fromkeys(there))})"


def lines(hints: dict | None, path, given: str = "--hint") -> None:
    """Told on stderr: lines the hints name that a WireSkein file does not hold (they pick nothing: a name mistyped, or
    another recording's hints)."""
    from . import _fileformat as fileformat
    h = hints if isinstance(hints, dict) else {}
    of = [*(h.get("pins") or {}), *(p for b in h.get("buses") or [] for p in (b.get("pins") or {}).values())]
    if not of or fileformat.sniff(path) != "wireskein":
        return
    there = [c["name"] for p in fileformat.read_header(path)["parts"] for c in p["channels"]]
    if miss := [p for p in dict.fromkeys(of) if isinstance(p, str) and p not in there]:
        print(f"note: {given}: {not_there('lines', miss, there)}", file=sys.stderr)


def devices(hints: dict | None, given: str = "--devices") -> None:
    """Told on stderr: a pattern of device definitions that is none's path (it picks nothing)."""
    from . import plugins
    from ._engine.devices import HERE, PackSet
    of = (hints.get("devices") if isinstance(hints, dict) else None) or []
    for x in of:
        if isinstance(x, str) and not x.startswith("!") and not any(
                len(PackSet([x], root)) for root in (HERE, *(d / "devices" for d in plugins.definitions()))
                if root.is_dir()):
            print(f"note: {given}: no device definition at {x} (their paths: i2c/bosch/bme280.toml, i2c/**, "
                  f"**/bme280.toml ...)", file=sys.stderr)


def no_part(k: int, n: int) -> str:
    """A part asked for that a recording has not, with those it has."""
    return f"no part {k} (its parts: {'0' if n == 1 else f'0 to {n - 1}'})"


def known_protocols(names: list, given: str = "--hint") -> None:
    """A protocol name that is none of WireSkein's buses, nor a definitions directory's (one with a dot), is refused:
    the analysis would look for nothing and say that there is no bus. `given`: the option it came by."""
    from . import plugins
    buses = plugins.buses()
    if any(isinstance(n, str) and "." in n for n in names):
        buses += sorted(plugins.protocols())
    for n in names:
        if not isinstance(n, str) or n in buses:
            continue
        if n.endswith(".json"):
            raise ValueError(f"{given}: a file is written with an @: {given} @{n}")
        over = plugins.registry().get(n, {}).get("over")
        if over:
            raise ValueError(f"{given}: {n} is read from what a bus carries: name the bus ({', '.join(over)})")
        raise ValueError(f"{given}: no protocol {n}{meant(n, buses)} (those there are: {', '.join(buses)})")


def _keys(doc: dict, there: list, given: str) -> None:
    for k in sorted(doc):
        if k not in there:
            raise ValueError(f"{given}: no key {k}{meant(k, there)} (those there are: {', '.join(there)})")


def _settings(protocol, params, given: str) -> None:
    """A setting a protocol has not: told on stderr (it changes nothing)."""
    there = keys()["settings"].get(protocol) if isinstance(protocol, str) else None
    for k in sorted(params) if there and isinstance(params, dict) else ():
        if k not in there:
            print(f"note: {given}: {protocol} has no setting {k}{meant(k, there)} (those there are: "
                  f"{', '.join(there)})", file=sys.stderr)


def hints(doc, given: str = "--hint", note: bool = True) -> None:
    """Hints as written (analysis-format §4.1). note: a setting that changes nothing is told too."""
    if not isinstance(doc, dict):
        raise ValueError(f"{given}: not an object: {HINTS_LOOK}")
    _keys(doc, keys()["hints"], given)
    for k in ("protocols", "buses", "exclude_pins", "reject", "groups", "devices"):
        if doc.get(k) is not None and not isinstance(doc[k], list):
            raise ValueError(f"{given}: {k}: not a list")
    pins = doc.get("pins")
    if pins is not None and not (isinstance(pins, dict) and all(isinstance(v, dict) for v in pins.values())):
        raise ValueError(f'{given}: pins: not {{line: {{"protocol": ..., "role": ...}}}}')
    of_pins = [v for _, v in sorted((pins or {}).items())]
    of_buses = [b for k in ("buses", "reject") for b in doc.get(k) or []]
    if not all(isinstance(b, dict) for b in of_buses):
        raise ValueError(f"{given}: buses, reject: not a list of objects")
    known_protocols([*(doc.get("protocols") or []),
                     *(x["protocol"] for x in (*of_pins, *of_buses) if x.get("protocol"))], given)
    for x in of_pins if note else ():
        _settings(x.get("protocol"), {k: v for k, v in x.items() if k not in ("protocol", "role")}, given)
    for b in (doc.get("buses") or []) if note else ():
        _settings(b.get("protocol"), b.get("params"), given)


def channels_not_read(doc: dict) -> list[str]:
    """The channels a recording has that were not read at all, as convert says them: an encoding of a later version, a
    VCD's real of values not evenly spaced."""
    return list(dict.fromkeys(
        f"note: {c['name']} not read ({c['encoding']})"
        for part in doc.get("parts", []) for c in part.get("skipped_channels", [])
        if "analog" not in c and "hidden" not in c))


def not_read(doc: dict, hints: dict | None, given: str = "--hint") -> list[str]:
    """The channels not read, then the buses the hints name that no part was read as: a line named is read as what the hint says or not at all,
    so one that is wrong (SCL for SDA, another baud) leaves its lines in no bus. A bus of roles is one, a line named
    without a role one by itself."""
    asked: dict = {}
    for line, x in sorted(((hints or {}).get("pins") or {}).items()):
        if p := x.get("protocol"):
            asked.setdefault((p, None if x.get("role") else line), []).append((line, x.get("role"), x.get("baud")))
    for k, b in enumerate((hints or {}).get("buses") or []):
        if b.get("protocol") and isinstance(b.get("pins"), dict):
            baud = (b.get("params") or {}).get("baud")
            asked[(b["protocol"], k)] = [(line, r, baud) for r, line in sorted(b["pins"].items())]
    out = channels_not_read(doc)
    for (p, _), of in asked.items():
        lines = {x[0] for x in of}
        if any(c.get("protocol") == p and lines & set((c.get("roles") or {}).values())
               for part in doc.get("parts", []) for c in part.get("claims", [])):
            continue
        said = [f"{line} ({', '.join(w)})" if (w := [*([r] if r else []), *(
            [f"{b:.10g} baud"] if isinstance(b, (int, float)) and not isinstance(b, bool) else [])]) else line
                for line, r, b in of]
        out.append(f"note: {given}: no {p} read on {', '.join(said)}: not as given, or too little on it; "
                   "without the hint, analyze says what is there")
    return out


def spec(doc, given: str = "--spec", note: bool = True) -> None:
    """A decode's spec as written (analysis-format §1)."""
    look = f'{{"buses": [{A_BUS}]}}'
    if not isinstance(doc, dict):
        raise ValueError(f"{given}: not an object: {look}")
    if not ("buses" in doc or "lines" in doc):
        raise ValueError(f"{given}: names no bus: {look}")
    _keys(doc, keys()["spec"], given)
    buses = [] if doc.get("buses") is None else doc["buses"]
    if not (isinstance(buses, list) and all(isinstance(b, dict) for b in buses)):
        raise ValueError(f"{given}: buses: not a list of buses: {look}")
    for b in buses:
        _keys(b, keys()["bus"], f"{given}: a bus")
    known_protocols([b["protocol"] for b in buses if b.get("protocol")], given)
    for b in buses if note else ():
        _settings(b.get("protocol"), b.get("params"), given)


_FRAME = re.compile(r"([5-9])([neo])([12])", re.I)                 # 8n1
_SHORT = re.compile(r"\s*([A-Za-z_]\w*)\s*\(([^()]*)\)\s*[;,+]?")


def short_spec(text: str, given: str = "--spec") -> dict | None:
    """A decode's spec written short: buses as `i2c(SCL,SDA) uart(RX,115200,8n1) spi(clk=SCK,mosi=MOSI,mode=3)`, the
    lines in the order of the protocol's roles or named (ROLE=LINE), then its settings (SETTING=VALUE; a UART's baud and
    frame bare). None: written in no such way."""
    from . import plugins
    from .sources import parse_count
    at, found = 0, []
    while at < len(text.rstrip()):
        m = _SHORT.match(text, at)
        if m is None:
            return None
        found.append((m.group(1).lower(), [x.strip() for x in m.group(2).split(",") if x.strip()]))
        at = m.end()
    known_protocols([p for p, _ in found], given)
    buses = []
    for proto, items in found:
        sets = plugins.registry().get(proto, {}).get("roles") or []
        sets = sets if sets and isinstance(sets[0], list) else [sets]
        names = list(dict.fromkeys(x.rstrip("+?") for s in sets for x in s))
        many = [x[:-1] for s in sets for x in s if x.endswith("+")]
        order = [x for x in sets[0] if not x.endswith(("+", "?"))]
        there = keys()["settings"].get(proto, [])
        pins, params = {}, {}
        for x in items:
            key, eq, v = (t.strip() for t in x.partition("="))
            if eq and not v:
                raise ValueError(f"{given}: {proto}: {key}=: nothing after it")
            if eq and (key in names or any(re.fullmatch(m + r"[0-9]+", key) for m in many)):
                pins[key] = v
            elif eq and key in there:
                try:
                    params[key] = parse_count(v)
                except ValueError:
                    params[key] = v
            elif eq:
                raise ValueError(f"{given}: {proto} has no {key}{meant(key, [*names, *there])} (its roles: "
                                 f"{', '.join(names)}" + (f"; its settings: {', '.join(there)}" if there else "") + ")")
            elif proto == "uart" and pins and (m := _FRAME.fullmatch(x)):
                params.update(data_bits=int(m.group(1)), stop_bits=int(m.group(3)),
                              parity={"n": "none", "e": "even", "o": "odd"}[m.group(2).lower()])
            elif proto == "uart" and pins:
                try:
                    params["baud"] = parse_count(x)
                except ValueError:
                    raise ValueError(f"{given}: uart: {x}: neither a baud rate nor a frame as 8n1") from None
            elif role := next((r for r in order if r not in pins), None):
                pins[role] = x
            else:
                left = [r for r in names if r not in pins]
                raise ValueError(f"{given}: {proto}: {x}: " + (f"say which line it is, ROLE={x} (roles left: "
                                                              f"{', '.join(left)})" if left else "a line too many"))
        buses.append({"protocol": proto, "pins": pins, **({"params": params} if params else {})})
    return {"buses": buses} if buses else None


def select(paths: list, given: str = "--select") -> None:
    """The layers named, PROTOCOL.LAYER: a protocol there is not is refused, a layer a protocol has not told on stderr
    (it picks nothing)."""
    from . import plugins
    reg = plugins.registry()
    own = {n.partition(".")[0] for n in plugins.protocols()}
    for p in paths:
        proto, _, layer = p.partition(".")
        if proto in own or re.search(r"[*?\[]", proto):
            continue
        if proto not in reg:
            known_protocols([proto], given)
        there = list(dict.fromkeys([*reg[proto].get("layers", []), *(
            x for _, v in sorted(reg.items()) if proto in v.get("over", []) for x in v.get("layers", []))]))
        if layer and layer not in ("final", "devices", *there) and not re.search(r"[*?\[]", layer):
            print(f"note: {given}: {proto} has no layer {layer}{meant(layer, there)} (those there are: "
                  f"{', '.join(there)})", file=sys.stderr)


UART_NOT_READ = "too little on it to tell its settings by, or not as given (params: baud, data_bits, parity, idle)"


def roles(protocol: str, pins: dict) -> str | None:
    """What is wrong with the roles a bus was given, when it was not read: one its protocol has not, or one missing."""
    from . import plugins
    sets = plugins.registry().get(protocol, {}).get("roles") or []
    if not sets:
        return None
    sets = sets if isinstance(sets[0], list) else [sets]
    fits = [[r for r in pins if not any(r == x.rstrip("+?") or x.endswith("+") and re.fullmatch(x[:-1] + r"\d+", r)
                                        for x in s)] for s in sets]
    names = list(dict.fromkeys(f"{x[:-1]}0, {x[:-1]}1 ..." if x.endswith("+") else x.rstrip("?")
                               for s in sets for x in s))
    odd = min(fits, key=len)
    if odd:
        return (f"{', '.join(odd)} not a role of {protocol} (its roles: {', '.join(names)})"
                + ("; a line is a bus of its own" if len(names) == 1 and len(pins) > 1 else ""))
    lacks = min(([x.rstrip("+") for x in s if not x.endswith("?") and not any(r.startswith(x.rstrip("+"))
                                                                              for r in pins)]
                 for s, f in zip(sets, fits) if not f), key=len)
    if lacks:
        return f"{protocol} needs {', '.join(lacks)} too"
    return UART_NOT_READ if protocol == "uart" else None
