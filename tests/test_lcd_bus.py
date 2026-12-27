"""A character display (an HD44780) wired by itself on four data lines: which line is which is found from what they say,
and its commands and text are read; alike in both engines."""
import importlib.util

import numpy as np
import pytest

from wireskein import _engines, decode
from wireskein._engine import gen

HAS_CORE = importlib.util.find_spec("wireskein._core") is not None
NAMES = ("RS", "E", "D4", "D5", "D6", "D7")
BEGIN = [(0, 0x28), (0, 0x0C), (0, 0x01), (0, 0x06)]


@pytest.fixture(params=["none", "rust"] if HAS_CORE else ["none"])
def engine(request, monkeypatch):
    monkeypatch.delenv(_engines.ENGINE_ENV, raising=False)
    monkeypatch.delenv("WIRESKEIN_RUST", raising=False)
    monkeypatch.setenv(*(("WIRESKEIN_RUST", "none") if request.param == "none" else (_engines.ENGINE_ENV, "rust")))


def _text(s):
    return [(1, b) for b in s.encode("latin1")]


def _claims(said, setup=True, called=NAMES, hints=None):
    lines = {n: gen.Wave(0) for n in NAMES}
    end = gen.hd44780(lines, 1e-3, said, setup)
    cap = gen.quantize({c: lines[n] for n, c in zip(NAMES, called)}, 1e6, end + 1e-3, np.random.default_rng(1))
    res = decode.analyze(cap, hints)
    return decode.export(res, cap)["claims"]


@pytest.mark.parametrize("called", [NAMES, ("P5", "P2", "P9", "P1", "P4", "P7")])
def test_the_lines_are_told_apart_and_the_text_read(engine, called):
    said = BEGIN + _text("Temp 25.5\xdfC") + [(0, 0xC0)] + _text("Hello, World!")
    (c,) = _claims(said, called=called)
    assert (c["protocol"], c["verdict"], c["params"]) == ("hd44780", "confirmed", {"data_bits": 4})
    assert c["roles"] == {r: called[NAMES.index(r.upper())] for r in ("e", "rs", "d4", "d5", "d6", "d7")}
    m = c["result"]["messages"]
    assert [x["text"] for x in m][3:] == ["4 data lines, 1 row", "4 data lines, 2 rows", "display on", "clear",
                                          "text goes right", '"Temp 25.5\u00b0C"', "row 2, column 1", '"Hello, World!"']
    assert m[-1]["bytes"] == b"Hello, World!".hex() and m[-1]["s"] < m[-1]["e"]


def test_a_few_characters_again_and_again_are_likely(engine):
    """Digits alone: two of the data lines the other way round are as good a reading; in the recording's order then."""
    (c,) = _claims(([(0, 0xC0)] + _text("12 s")) * 3, setup=False)
    assert (c["protocol"], c["verdict"], c["roles"]["d4"], c["roles"]["d7"]) == ("hd44780", "likely", "D4", "D7")
    assert [x["text"] for x in c["result"]["messages"]] == ["row 2, column 1", '"12 s"'] * 3


def test_the_lines_the_hints_name_are_kept_to(engine):
    pins = {"e": "E", "rs": "RS", "d4": "D6", "d5": "D5", "d6": "D4", "d7": "D7"}
    got = _claims(([(0, 0xC0)] + _text("12 s")) * 3, setup=False,
                  hints={"buses": [{"protocol": "hd44780", "pins": pins}]})
    assert [c["roles"] for c in got if c["protocol"] == "hd44780"] in ([], [pins])


def test_other_lines_beside_a_clock_are_none(engine):
    r = np.random.default_rng(5)
    got = _claims([(int(r.integers(2)), int(r.integers(256))) for _ in range(60)], setup=False)
    assert "hd44780" not in [c["protocol"] for c in got]


def test_another_bus_whose_other_lines_rest_is_none(engine):
    """An SPI's transfers with the other buses' lines at rest, high, through each: the same byte again and again (a
    "w") is no text. The demo device's eight lines were taken for a display's."""
    lines = {n: gen.Wave(int(n != "CLK")) for n in ("CLK", "CS", "TX", "RX", "SCL", "SDA")}
    t = 1e-3
    for _ in range(12):
        lines["CS"].set(t, 0)
        for _ in range(32):
            lines["CLK"].set(t + 10e-6, 1)
            lines["CLK"].set(t + 15e-6, 0)
            t += 10e-6
        lines["CS"].set(t + 20e-6, 1)
        for n in ("TX", "RX", "SCL", "SDA"):               # (the others' turn)
            for level in (0, 1):
                t += 50e-6
                lines[n].set(t, level)
        t += 1e-3
    cap = gen.quantize(lines, 2e6, t, np.random.default_rng(1))
    assert "hd44780" not in [c["protocol"] for c in decode.export(decode.analyze(cap), cap)["claims"]]


def test_a_text_scrolled_and_a_whole_font_shown(engine):
    """One command again and again after a short text; and characters no text has, after the setting up."""
    (c,) = _claims(BEGIN + _text("Hello, World!") + [(0, 0x18)] * 60)
    assert (c["protocol"], c["verdict"], c["roles"]["d7"]) == ("hd44780", "confirmed", "D7")
    heart = [(0, 0x40)] + [(1, v) for v in (0, 10, 31, 31, 14, 4, 0, 0)]
    (c,) = _claims(BEGIN + heart + [(0, 0x80)] + [(1, v) for v in range(256)])
    assert (c["protocol"], c["verdict"], c["roles"]) == ("hd44780", "confirmed", {n.lower(): n for n in NAMES})
