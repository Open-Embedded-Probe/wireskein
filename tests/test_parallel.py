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


def _camera(names, blank=None, rows=4, width=60, light=256):
    """A camera's pixels: a clock that never rests, HREF high for each row, VSYNC between two pictures; `blank`: what the
    lines hold between the rows (None: anything); the pixels are less than `light`."""
    r = np.random.default_rng(8)
    lines = {"PCLK": gen.Wave(0), "HREF": gen.Wave(0), "VSYNC": gen.Wave(0), **{f"D{k}": gen.Wave(0) for k in range(8)}}
    t, sent, period = 1e-4, [], 5e-7
    for row in range(2 * rows):
        for i in range(width + 20 + 30 * (row == rows - 1)):
            on = i < width
            v = int(r.integers(light)) if on or blank is None else blank
            if on:
                sent.append(v)
            lines["HREF"].set(t, int(on))
            lines["VSYNC"].set(t, int(i >= width + 25))
            for k in range(8):
                lines[f"D{k}"].set(t, v >> k & 1)
            lines["PCLK"].set(t + period / 2, 1)
            lines["PCLK"].set(t + period, 0)
            t += period
    cap = gen.quantize({new: lines[old] for new, old in names.items()}, 24e6, t + 1e-4, np.random.default_rng(1))
    return cap, bytes(sent), width


@pytest.mark.parametrize("blank, named", [(0, True), (0, False), (None, True)])
def test_a_camera_s_rows_are_the_transfers(engine, blank, named):
    """HREF is no bit of the pixels: by its name, or as the pixels rest while it is low."""
    say = (lambda n: n) if named else dict(PCLK="A", HREF="B", VSYNC="C", **{f"D{k}": f"P{k}" for k in range(8)}).get
    cap, sent, width = _camera({say(n): n for n in ("PCLK", "HREF", "VSYNC", *(f"D{k}" for k in range(8)))}, blank)
    (c,) = _claims(cap)
    assert (c["protocol"], c["verdict"], c["params"]["data_bits"], c["params"]["en_active"]) == ("parallel", "likely", 8, 1)
    assert (c["roles"]["en"], c["roles"]["data0"]) == (say("HREF"), say("D0"))
    got = c["result"]["transfers"]
    assert [x["words"] for x in got] == [width] * 8 and "".join(x["data"] for x in got) == sent.hex()


def test_the_quiet_lines_of_a_dark_picture_are_of_the_bus(engine):
    """D5 to D7 never move, and are the pixels' high bits by their names; a device's own names say nothing."""
    names = {n: n for n in ("PCLK", "HREF", "VSYNC", *(f"D{k}" for k in range(8)))}
    cap, sent, width = _camera(names, 0, light=32)
    (c,) = _claims(cap)
    assert (c["protocol"], c["params"]["data_bits"], c["roles"]["en"]) == ("parallel", 8, "HREF")
    assert c["roles"]["data7"] == "D7" and "".join(x["data"] for x in c["result"]["transfers"]) == sent.hex()
    cap, *_ = _camera({f"D{i}": n for i, n in enumerate(names)}, 0, light=32)
    assert "parallel" not in {c["protocol"] for c in _claims(cap)}


def test_the_line_of_good_words_is_named_by_the_hints(engine):
    cap, sent, width = _camera({n: n for n in ("PCLK", "HREF", "D0", "D1")})
    pins = {"clk": "PCLK", "en": "HREF", "data0": "D0", "data1": "D1"}
    (c,) = _claims(cap, {"buses": [{"protocol": "parallel", "pins": pins}], "protocols": ["parallel"]})
    assert "".join(x["data"] for x in c["result"]["transfers"]) == bytes(v & 3 for v in sent).hex()
    pins = {"clk": "PCLK", "en": "HREF", "data0": "D0"}
    (c,) = _claims(cap, {"buses": [{"protocol": "parallel", "pins": pins, "params": {"en_active": 0}}],
                         "protocols": ["parallel"]})
    assert {x["words"] for x in c["result"]["transfers"]} >= {20, 50}
