"""A parallel bus: eight lines or more that a clock or a strobe takes together, a word at each of its edges; alike in
both engines."""
import importlib.util

import numpy as np
import pytest

from wireskein import _engines, decode
from wireskein._engine import gen

HAS_CORE = importlib.util.find_spec("wireskein._core") is not None


@pytest.fixture(params=["none", "rust"] if HAS_CORE else ["none"])
def engine(request, monkeypatch):
    monkeypatch.delenv(_engines.ENGINE_ENV, raising=False)
    monkeypatch.delenv("WIRESKEIN_RUST", raising=False)
    monkeypatch.setenv(*(("WIRESKEIN_RUST", "none") if request.param == "none" else (_engines.ENGINE_ENV, "rust")))


def _bus(words, n=8, burst=None, free=False, names=None, cs=False):
    """`words` on `n` lines beside a strobe, put out as it falls and taken as it rises (`free`: put out just after the
    rise of a clock that never rests, taken by the next one)."""
    lines = {"CK": gen.Wave(1), **({"CS": gen.Wave(1)} if cs else {}), **{f"D{k}": gen.Wave(0) for k in range(n)}}
    t = 1e-3
    for i, w in enumerate(words):
        if cs and i % burst == 0:
            lines["CS"].set(t - 2e-7, 0)
        lines["CK"].set(t, 0)
        for k in range(n):
            lines[f"D{k}"].set(t - 2.4e-7 if free else t, int(w) >> k & 1)
        lines["CK"].set(t + 2.5e-7, 1)
        t += 5e-7
        if burst and i % burst == burst - 1:
            if cs:
                lines["CS"].set(t, 1)
            t += 2e-5
    cap = gen.quantize({k: lines[k] for k in names or lines}, 24e6, t + 1e-3, np.random.default_rng(1))
    return cap


def _claims(cap, hints=None):
    return decode.export(decode.analyze(cap, hints), cap)["claims"]


@pytest.mark.parametrize("n, count, free", [(8, 37, False), (8, 200, True), (12, 100, False), (16, 300, True)])
def test_the_words_are_read(engine, n, count, free):
    words = np.random.default_rng(n).integers(0, 1 << n, count)
    (c,) = _claims(_bus(words, n, free=free))
    assert (c["protocol"], c["verdict"], c["params"]["data_bits"]) == ("parallel", "likely", n)
    assert c["roles"] == {"clk": "CK", **{f"data{k}": f"D{k}" for k in range(n)}}
    (t,) = c["result"]["transfers"]
    assert t["words"] == count and t["data"] == "".join(f"{w:0{2 * ((n + 7) // 8)}x}" for w in words)


def test_a_select_and_the_rests_part_the_transfers(engine):
    words = np.random.default_rng(3).integers(0, 256, 96)
    (c,) = _claims(_bus(words, burst=16, cs=True))
    assert (c["protocol"], c["roles"]["cs"]) == ("parallel", "CS")
    assert [t["words"] for t in c["result"]["transfers"]] == [16] * 6


def test_lines_named_in_order_are_taken_so(engine):
    """D7 first in the recording: the names say which is the lowest bit."""
    words = np.random.default_rng(4).integers(0, 256, 64)
    (c,) = _claims(_bus(words, names=["CK", *(f"D{k}" for k in range(7, -1, -1))]))
    assert c["roles"]["data0"] == "D0" and c["result"]["transfers"][0]["data"] == bytes(words.tolist()).hex()


def test_each_word_is_where_it_is(engine):
    words = np.random.default_rng(5).integers(0, 256, 40)
    cap = _bus(words)
    res = decode.analyze(cap)
    (c,) = decode.export(res, cap, mode="all")["claims"]
    w = c["layers"]["words"]
    assert [int(x["value"], 16) for x in w] == words.tolist()
    assert all(x["s"] < t < x["e"] for x, t in zip(w, c["layers"]["bits"]["t"]))


def test_a_bus_the_hints_name_is_read_of_any_lines(engine):
    words = [1, 2, 3, 0, 1, 3]
    pins = {"clk": "CK", "data0": "D0", "data1": "D1"}
    got = _claims(_bus(words, 2), {"buses": [{"protocol": "parallel", "pins": pins, "params": {"sample_edge": "rise"}}],
                                   "protocols": ["parallel"]})
    assert [(c["protocol"], c["result"]["transfers"][0]["data"]) for c in got] == [("parallel", "010203000103")]


def test_an_spi_with_many_selects_is_none(engine):
    """A clock, its two data lines and what goes with it: selects, a reset, an interrupt, none a word's bit."""
    r = np.random.default_rng(6)
    lines = {n: gen.Wave(int(n[0] == "C" and n != "CLK")) for n in ("CLK", "MOSI", "MISO", *(f"CS{k}" for k in range(7)))}
    t = 1e-3
    for i in range(42):
        cs = lines[f"CS{i % 7}"]
        cs.set(t, 0)
        t += 1e-6
        for _ in range(16):
            for n in ("MOSI", "MISO"):
                lines[n].set(t, int(r.integers(2)))
            lines["CLK"].set(t + 5e-7, 1)
            lines["CLK"].set(t + 1e-6, 0)
            t += 1e-6
        cs.set(t + 1e-6, 1)
        t += 5e-6
    cap = gen.quantize(lines, 24e6, t + 1e-3, r)
    assert {c["protocol"] for c in _claims(cap)} == {"spi"}
