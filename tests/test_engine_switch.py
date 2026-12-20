"""WIRESKEIN_ENGINE: the Rust core (wireskein._core, built into the wheel) by default - its claims through the same
upper stage and export - and the Python engine when it names it. The Rust tests run only where the Rust core is
built. Waveforms made here."""
import importlib.util

import numpy as np
import pytest

from wireskein import _engines, decode
from wireskein._engine import gen, staged

RATE = 1e6
HAS_CORE = importlib.util.find_spec("wireskein._core") is not None
rust_only = pytest.mark.skipif(not HAS_CORE, reason="the Rust core (wireskein._core) not built")


@pytest.fixture(autouse=True)
def _only_engine_env(monkeypatch):
    """These tests name the engine by WIRESKEIN_ENGINE alone: WIRESKEIN_RUST (whose part `engine` is the same switch,
    and contradicts WIRESKEIN_ENGINE=python) is cleared, as when the whole suite runs under WIRESKEIN_RUST=all."""
    from wireskein import _rust
    monkeypatch.delenv(_rust.RUST_ENV, raising=False)


def _uart(text: bytes = b"hello, engines\r\nsecond line\r\n" * 4):
    w = gen.Wave(1)
    end = gen.uart(w, 50e-6, text, 115200, gap_bits=2.0)
    return gen.quantize({"TX": w}, RATE, end + 200e-6, np.random.default_rng(0))


@rust_only
def test_default_is_rust(monkeypatch):
    monkeypatch.delenv(_engines.ENGINE_ENV, raising=False)
    assert _engines.engine() == "rust"
    assert isinstance(decode.analyze(_uart()), _engines.ForeignResult)


def test_python_named_is_python(monkeypatch):
    monkeypatch.setenv(_engines.ENGINE_ENV, "python")
    monkeypatch.setattr(_engines, "rust", lambda *a, **k: pytest.fail("the Rust core read under python"))
    assert _engines.engine() == "python"
    res = decode.analyze(_uart())
    assert not isinstance(res, _engines.ForeignResult)
    assert all(isinstance(c, staged.Claim) and not hasattr(c.node, "own_layers") for c in res.claims)


def test_an_unknown_engine_is_refused(monkeypatch):
    monkeypatch.setenv(_engines.ENGINE_ENV, "fortran")
    with pytest.raises(ValueError, match="python, rust"):
        decode.analyze(_uart())


def test_rust_without_its_package_names_it(monkeypatch):
    import sys
    import wireskein
    monkeypatch.setenv(_engines.ENGINE_ENV, "rust")
    monkeypatch.setitem(sys.modules, "wireskein._core", None)
    monkeypatch.delattr(wireskein, "_core", raising=False)
    with pytest.raises(RuntimeError, match=r"wireskein\._core"):
        decode.analyze(_uart())


@rust_only
def test_rust_claims_through_the_upper_stage(monkeypatch):
    monkeypatch.setenv(_engines.ENGINE_ENV, "rust")
    cap = _uart()
    res = decode.analyze(cap)
    assert isinstance(res, _engines.ForeignResult)
    ex = decode.export(res, cap, mode="all")
    (c,) = [c for c in ex["claims"] if c["protocol"] == "uart"]
    assert c["roles"] == {"data": "TX"} and c["verdict"] == "confirmed"
    assert bytes.fromhex(c["layers"]["bytes"]["hex"]).startswith(b"hello, engines")
    assert c["layers"]["lines"]                       # the upper stage's lines on the bytes
    fin = decode.export(res, cap, mode="final")["claims"]
    assert any("lines" in x.get("result", {}) for x in fin)
    doc = decode.annotations(cap)
    assert doc["rows"]


@rust_only
def test_rust_and_python_agree_on_a_clean_bus(monkeypatch):
    cap = _uart()
    monkeypatch.setenv(_engines.ENGINE_ENV, "python")
    py = decode.export(decode.analyze(cap), cap, mode="final")["claims"]
    monkeypatch.setenv(_engines.ENGINE_ENV, "rust")
    rs = decode.export(decode.analyze(cap), cap, mode="final")["claims"]
    assert [(c["protocol"], c["roles"], c["verdict"]) for c in rs] == [(c["protocol"], c["roles"], c["verdict"]) for c in py]
    assert rs[0]["result"] == py[0]["result"]


def test_spi_directions_named_by_the_sender_past_chance_and_a_bus_alike():
    """An SPI bus's data lines named mosi / miso only where one line sends while the other holds still through the
    first word in most transfers, and in more than two lines of random bits would give it (one transfer tells
    nothing), the targets of one bus named alike from all their transfers, and a device pack's command line naming
    the bus's every target (rust plan notes §82, §89; the Rust core's spi::name_directions the same)."""
    from types import SimpleNamespace
    jedec = {"s": 0, "e": 31, "MISO": "ffef4018", "MOSI": "9f000000"}

    def claim(cs, transfers):
        roles = {"clk": "SCLK", "cs": cs, "data0": "MISO", "data1": "MOSI"}
        node = _engines.ForeignNode("spi", {}, dict(roles), 1.0, {}, {"transfers": transfers})
        return staged.Claim("spi", dict(roles), {}, 1.0, 1.0, "confirmed", node, None)

    cs = [claim("CS", [jedec] * 7)]
    _engines.name_directions(cs)
    assert cs[0].roles == {"clk": "SCLK", "cs": "CS", "miso": "MISO", "mosi": "MOSI"} and not cs[0].params
    cs = [claim("CS", [jedec])]
    _engines.name_directions(cs)
    assert cs[0].roles["data0"] == "MISO" and cs[0].params["direction"] == "unknown"
    # one line first in every transfer, the other changing within the first byte too: random bits give that order to
    # one line or the other, no command and answer - not told (rust plan notes §89)
    cs = [claim("CS", [{"s": 0, "e": 7, "MISO": "3c", "MOSI": "9f"}] * 12)]
    _engines.name_directions(cs)
    assert cs[0].params["direction"] == "unknown"
    # the answer's line still through the command in most transfers, not in every one: told
    cs = [claim("CS", [{"s": 0, "e": 15, "MISO": "ff12", "MOSI": "0b00"}] * 5
                + [{"s": 0, "e": 15, "MISO": "3c12", "MOSI": "9f00"}] * 3)]
    _engines.name_directions(cs)
    assert cs[0].roles.get("mosi") == "MOSI"
    cs = [claim("CS0", [jedec] * 4), claim("CS1", [jedec] * 4)]
    _engines.name_directions(cs)
    assert all(c.roles.get("mosi") == "MOSI" for c in cs)
    cs = [claim("CS0", [{"s": 0, "e": 7, "MISO": "55", "MOSI": "aa"}]), claim("CS1", [jedec] * 7)]
    cs[0].upper = SimpleNamespace(devices=[SimpleNamespace(level="identified", evidence={"command_pin": "MISO"})],
                                  layers={})
    _engines.name_directions(cs)
    assert all(c.roles.get("mosi") == "MISO" for c in cs)
