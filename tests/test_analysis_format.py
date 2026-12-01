"""wireskein-analysis/1 as a contract: the documents both engines write (decode, analyze in --mode final and all) hold
the field set docs/analysis-format.fields.json gives (docs/analysis-format.md): every required key there with its
type, no key the file does not name in the objects and layers it covers. Small captures made by the generators
(wireskein._engine.gen): I2C over two parts with a loss between them and a transaction cut by the second part's end,
SPI with a CS and two data lines, UART text."""
import json
from pathlib import Path

import numpy as np
import pytest

from wireskein import _engines, _fileformat as fileformat, _rust, decode
from wireskein._engine import fileio, gen

ROOT = Path(__file__).resolve().parent.parent
FIELDS = json.loads((ROOT / "docs" / "analysis-format.fields.json").read_text())
OBJECTS, LAYERS = FIELDS["objects"], FIELDS["layers"]

ENGINES = ["python", pytest.param("rust", marks=pytest.mark.skipif(
    not _rust.built(), reason="the Rust core (wireskein._core) not built"))]


# ---------------- the checker ----------------

def _split(t: str) -> list[str]:
    """T's alternatives (A|B), a bracket's | left inside it."""
    out, depth, cur = [], 0, ""
    for ch in t:
        depth += ch in "[{"
        depth -= ch in "]}"
        if ch == "|" and depth == 0:
            out.append(cur)
            cur = ""
        else:
            cur += ch
    return out + [cur]


def _errors(v, t: str, path: str) -> list[str]:
    """Where v is not of type t (as the fields file writes types), each a line naming its path."""
    alts = _split(t)
    if len(alts) > 1:
        tried = [_errors(v, a, path) for a in alts]
        return [] if any(not e for e in tried) else min(tried, key=len)
    if t == "any":
        return []
    if t == "null":
        return [] if v is None else [f"{path}: {v!r} is not null"]
    if t == "bool":
        return [] if isinstance(v, bool) else [f"{path}: {v!r} is not a bool"]
    if t == "int":
        return [] if isinstance(v, int) and not isinstance(v, bool) else [f"{path}: {v!r} is not an int"]
    if t == "num":
        return [] if isinstance(v, (int, float)) and not isinstance(v, bool) else [f"{path}: {v!r} is not a number"]
    if t == "str":
        return [] if isinstance(v, str) else [f"{path}: {v!r} is not a str"]
    if t in ("dict", "list"):
        return [] if isinstance(v, {"dict": dict, "list": list}[t]) else [f"{path}: not a {t}"]
    if t.startswith("["):
        if not isinstance(v, list):
            return [f"{path}: not a list"]
        return [e for i, x in enumerate(v) for e in _errors(x, t[1:-1], f"{path}[{i}]")]
    if t.startswith("{"):
        if not isinstance(v, dict):
            return [f"{path}: not a dict"]
        return [e for k, x in v.items() for e in _errors(x, t[1:-1], f"{path}.{k}")]
    return _object(v, OBJECTS[t], path, t)


def _object(v, spec: dict, path: str, name: str, all_optional: bool = False) -> list[str]:
    if not isinstance(v, dict):
        return [f"{path}: not a dict ({name})"]
    req, opt, rest = spec.get("required", {}), spec.get("optional", {}), spec.get("rest")
    errs = [] if all_optional else [f"{path}.{k}: missing ({name})" for k in req if k not in v]
    for k, x in v.items():
        t = req.get(k) or opt.get(k) or rest
        if t is None:
            errs.append(f"{path}.{k}: not in the documented fields of {name}")
        else:
            errs += _errors(x, t, f"{path}.{k}")
    return errs


def _layers(protocol: str, lay: dict, path: str, all_there: bool) -> list[str]:
    """A protocol's layers (a claim's `layers` with all_there; a `result`, any of them)."""
    if protocol not in LAYERS:
        return []
    return _object(lay, LAYERS[protocol], path, f"{protocol} layers", all_optional=not all_there)


def conforms(doc: dict, kind: str, mode: str = "final") -> list[str]:
    errs = _errors(doc, kind, "$")
    for i, p in enumerate(doc.get("parts", [])):
        for j, b in enumerate(p.get("buses", [])):
            errs += _layers(b["protocol"], b["result"], f"$.parts[{i}].buses[{j}].result", False)
        for j, c in enumerate(p.get("claims", [])):
            if "result" in c:
                errs += _layers(c["protocol"], c["result"], f"$.parts[{i}].claims[{j}].result", False)
            if "layers" in c:
                errs += _layers(c["protocol"], c["layers"], f"$.parts[{i}].claims[{j}].layers", mode == "all")
    return errs


def test_the_checker_finds_what_is_off():
    good = {"s": 1, "e": 2, "edges": 3}
    assert _errors(good, "span", "$") == []
    assert _errors({"s": 1, "e": 2}, "span", "$") == ["$.edges: missing (span)"]
    assert _errors({**good, "x": 1}, "span", "$") == ["$.x: not in the documented fields of span"]
    assert _errors({**good, "s": 1.5}, "span", "$") == ["$.s: 1.5 is not an int"]
    assert _errors({"s": 1, "e": 2, "MOSI": "9f"}, "spi.transfer", "$") == []
    assert _errors([True, 0], "[bool]", "$") == ["$[1]: 0 is not a bool"]
    assert _errors(None, "int|null", "$") == [] and _errors({"a": [1]}, "{[int]}", "$") == []
    # every type the fields file names is one the checker knows
    names = set(OBJECTS) | {"int", "num", "str", "bool", "null", "any", "dict", "list"}
    for spec in list(OBJECTS.values()) + list(LAYERS.values()):
        for t in [*spec.get("required", {}).values(), *spec.get("optional", {}).values(), spec.get("rest") or "any"]:
            for a in _split(t):
                assert a.strip("[]{}") in names, a


# ---------------- the captures ----------------

def _write(path, parts, rate, lost=None):
    out = []
    for k, (waves, dur, tick0) in enumerate(parts):
        cap = gen.quantize(waves, rate, dur, np.random.default_rng(k))
        out.append(fileformat.Part([fileio.to_channel(c, cap.n_samples) for c in cap.channels],
                                   {"start_ns": 5_000_000 + 10_000_000 * k}, tick0))
    return fileformat.write(path, int(rate), parts=out, layout="timeline", lost=lost)


def _i2c(stretch=None):
    scl, sda, d, x = gen.Wave(1), gen.Wave(1), gen.Wave(0), gen.Wave(0)
    tx = [{"addr": 0x44, "rw": "write", "bytes": [0x24, 0x00]},
          {"addr": 0x44, "rw": "read", "bytes": [0x66, 0x21, 0x9f]},
          {"addr": 0x50, "rw": "write", "bytes": [0x01], "nack_at": 0}] * 4
    gen.i2c(scl, sda, 50e-6, tx, 100e3, stretch=stretch)
    d.set(2e-3, 1)
    d.set(2.02e-3, 0)
    x.set(2.5e-3, 1)
    x.set(2.6e-3, 0)
    return {"SCL": scl, "SDA": sda, "DRDY": d, "X": x}


def _spi():
    clk, mosi, miso, cs = gen.Wave(0), gen.Wave(0), gen.Wave(0), gen.Wave(1)
    gen.spi(clk, mosi, miso, cs, 20e-6, [(bytes([0x9f, 0, 0, 0]), bytes([0, 0xef, 0x40, 0x18])),
                                         (bytes([0x03, 1, 2, 3]), bytes([0, 0, 0, 0x55]))] * 4, 1e6)
    return {"SCK": clk, "MOSI": mosi, "MISO": miso, "CS": cs}


def _uart():
    w = gen.Wave(1)
    gen.uart(w, 100e-6, b"hello world\r\nline two\r\n" * 3, 115200)
    return {"TX": w}


@pytest.fixture(scope="module")
def captures(tmp_path_factory):
    d = tmp_path_factory.mktemp("captures")
    # the second part ends inside a transaction (complete: false, pending_bits)
    i2c = _write(d / "i2c.wireskein", [(_i2c({30: 20e-6}), 6e-3, 0), (_i2c(), 3.4e-3, 7000)], 1e6,
                 lost=[{"after_part": 0, "reason": "probe dropped a segment (no room)", "ticks": 1000}])
    return {
        "i2c": (i2c, {"buses": [{"protocol": "i2c", "pins": {"scl": "SCL", "sda": "SDA"}}], "lines": ["DRDY"]}),
        "spi": (_write(d / "spi.wireskein", [(_spi(), 0.5e-3, 0)], 20e6),
                {"buses": [{"protocol": "spi", "pins": {"clk": "SCK", "mosi": "MOSI", "miso": "MISO", "cs": "CS"}}]}),
        "uart": (_write(d / "uart.wireskein", [(_uart(), 7e-3, 0)], 2e6),
                 {"buses": [{"protocol": "uart", "pins": {"data": "TX"}}]}),
    }


@pytest.fixture
def engine(request, monkeypatch):
    monkeypatch.delenv(_engines.ENGINE_ENV, raising=False)
    if request.param == "python":
        monkeypatch.setenv(_rust.RUST_ENV, "none")
    else:
        monkeypatch.delenv(_rust.RUST_ENV, raising=False)       # the default: every part Rust's
    return request.param


FINAL = {"i2c": "transactions", "spi": "transfers", "uart": "lines"}


# ---------------- the documents ----------------

@pytest.mark.parametrize("engine", ENGINES, indirect=True)
@pytest.mark.parametrize("name", ["i2c", "spi", "uart"])
def test_decode_holds_the_documented_fields(captures, engine, name):
    path, spec = captures[name]
    assert _rust.decodes(path, spec, None) == (engine == "rust")
    doc = decode.decode_file(path, spec)
    assert conforms(doc, "decode") == []
    for p in doc["parts"]:
        b = p["buses"][0]
        assert b["decoded"] and FINAL[name] in b["result"], (name, p["part"])
    # the lower layers asked for by name: every one of them, and still nothing undocumented
    every = decode.decode_file(path, {**spec, "buses": [{**b, "layers": ["*"]} for b in spec["buses"]]})
    assert conforms(every, "decode") == []
    for p in every["parts"]:
        res = p["buses"][0]["result"]
        assert set(LAYERS[name]["required"]) <= set(res), sorted(set(LAYERS[name]["required"]) - set(res))


@pytest.mark.parametrize("engine", ENGINES, indirect=True)
@pytest.mark.parametrize("name", ["i2c", "spi", "uart"])
@pytest.mark.parametrize("mode", ["final", "all"])
def test_analyze_holds_the_documented_fields(captures, engine, name, mode):
    path, _ = captures[name]
    assert _rust.analyzes(path, None, mode, None, False, "protocol", None, None, None, False, None, None, None,
                          None) == (engine == "rust")
    doc = decode.analyze_file(path, mode=mode)
    assert conforms(doc, "analyze", mode) == []
    claims = [c for p in doc["parts"] for c in p["claims"] if c["protocol"] == name]
    assert claims and all(("layers" if mode == "all" else "result") in c for c in claims)


@pytest.mark.parametrize("engine", ENGINES, indirect=True)
def test_the_optional_fields_are_reached(captures, engine):
    """The captures reach the optional fields the contract is most about: a part's tick0 and start_ns, a loss, a line
    kept, a pin undeclared, an I2C transaction cut by the part's end, an SCL wait, SPI's modes, a clock's speeds."""
    i2c = decode.decode_file(*captures["i2c"])
    assert i2c["capture"]["lost"] and [p["tick0"] for p in i2c["parts"]] == [0, 7000]
    p0, p1 = i2c["parts"]
    assert p0["lines"][0]["pin"] == "DRDY" and p0["undeclared"][0]["pin"] == "X"
    assert any(t["scl_waits"] for t in p0["buses"][0]["result"]["transactions"])
    cut = p1["buses"][0]["result"]["transactions"][-1]
    assert cut["complete"] is False and cut["pending_bits"] and cut["end_cond"] is None
    spi = decode.decode_file(*captures["spi"])["parts"][0]["buses"][0]
    assert spi["clock_speeds"] and spi["reading"]["noisy"] is False
    all_ = decode.analyze_file(captures["spi"][0], mode="all")["parts"][0]["claims"][0]["layers"]
    assert 0 in all_["modes_ok"] and {m["mode"] for m in all_["modes"]} == {0, 1}      # SCK idles low


def _keys(lay: dict) -> dict:
    """A document's layers by the keys their items have."""
    return {k: sorted({x for it in v for x in it}) if isinstance(v, list) and v and isinstance(v[0], dict)
            else sorted(v) if isinstance(v, dict) else None for k, v in lay.items()}


@pytest.mark.skipif(not _rust.built(), reason="the Rust core (wireskein._core) not built")
def test_the_engines_differ_only_as_documented(captures, monkeypatch):
    """docs/analysis-format.md §5's differences that these captures show, so that a change to either engine that
    ends one comes back to the docs; and that the SPI transfers in analyze's claims are timed by both, a decode's
    `devices` is the bus's and in neither's `result` (layers: ["*"]), otherwise the same layers with the same keys."""
    def run(env, fn):
        monkeypatch.delenv(_engines.ENGINE_ENV, raising=False)
        if env:
            monkeypatch.setenv(_rust.RUST_ENV, env)
        else:
            monkeypatch.delenv(_rust.RUST_ENV, raising=False)
        return fn()

    for name in ("i2c", "spi", "uart"):
        path, spec = captures[name]
        py, rs = (run(e, lambda p=path: decode.analyze_file(p, mode="all")) for e in ("none", None))
        lp = [_keys(c["layers"]) for p in py["parts"] for c in p["claims"] if c["protocol"] == name]
        lr = [_keys(c["layers"]) for p in rs["parts"] for c in p["claims"] if c["protocol"] == name]
        if name == "spi":
            assert all({"period_ns", "high_ns"} <= set(x["transfers"]) for x in lp + lr)     # timed by both
            # (each transfer the same, its s and e its first and last sampling edge in both)
            tp, tr = ([c["layers"]["transfers"] for p in d["parts"] for c in p["claims"] if c["protocol"] == name]
                      for d in (py, rs))
            assert tp and tp == tr
        assert lp and lp == lr, name
        every = {**spec, "buses": [{**b, "layers": ["*"]} for b in spec["buses"]]}
        py, rs = (run(e, lambda p=path, s=every: decode.decode_file(p, s)) for e in ("none", None))
        for bp, br in zip((b for p in py["parts"] for b in p["buses"]), (b for p in rs["parts"] for b in p["buses"])):
            assert "devices" not in bp["result"] and "devices" not in br["result"]     # the bus's own, not a layer
            assert _keys(bp["result"]) == _keys(br["result"]), name
