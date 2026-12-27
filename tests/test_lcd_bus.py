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


def test_other_buses_that_rest_while_a_clock_runs_are_none(engine):
    """Two SPI, then an I2C: at each of SCL's clocks the SPI's five lines rest, a level each, which SDA and a slow PWM
    made into digits (mixed-baudhop-13: "40004044", and all three buses gone)."""
    rng = np.random.default_rng(13)
    names = ("SCL", "MOSI0", "CS1", "CLK0", "MOSI1", "SDA", "CS0", "CLK1", "PWM")
    lines = {n: gen.Wave(int(n not in ("CLK1", "MOSI0", "MOSI1"))) for n in names}
    t = 1e-4
    for k in range(2):
        said = [(bytes(int(v) for v in rng.integers(0, 256, 4)), b"") for _ in range(6)]
        t = gen.spi(lines[f"CLK{k}"], lines[f"MOSI{k}"], None, lines[f"CS{k}"], t, said, 2e6, mode=3 if k == 0 else 0)
    lines["PWM"].set(t + 1e-4, 0)
    reads = [{"addr": 0x48, "rw": "write", "bytes": [int(v) for v in rng.integers(0, 256, 4)]} for _ in range(4)]
    end = gen.i2c(lines["SCL"], lines["SDA"], t + 2e-4, reads, 100e3)
    lines["PWM"].set(t + (end - t) / 2, 1)
    cap = gen.quantize(lines, 20e6, end + 1e-3, np.random.default_rng(1))
    got = decode.export(decode.analyze(cap), cap)["claims"]
    assert sorted((c["protocol"], c["verdict"]) for c in got) == [
        ("i2c", "confirmed"), ("spi", "confirmed"), ("spi", "confirmed")]


def test_a_text_scrolled_and_a_whole_font_shown(engine):
    """One command again and again after a short text; and characters no text has, after the setting up."""
    (c,) = _claims(BEGIN + _text("Hello, World!") + [(0, 0x18)] * 60)
    assert (c["protocol"], c["verdict"], c["roles"]["d7"]) == ("hd44780", "confirmed", "D7")
    heart = [(0, 0x40)] + [(1, v) for v in (0, 10, 31, 31, 14, 4, 0, 0)]
    (c,) = _claims(BEGIN + heart + [(0, 0x80)] + [(1, v) for v in range(256)])
    assert (c["protocol"], c["verdict"], c["roles"]) == ("hd44780", "confirmed", {n.lower(): n for n in NAMES})


EIGHT = ("RS", "E", *(f"D{k}" for k in range(8)))
BEGIN_EIGHT = [(0, 0x38), (0, 0x38), (0, 0x38), (0, 0x0C), (0, 0x01), (0, 0x06)]


def _on_eight(said, called=EIGHT, busy=False, order=None):
    """The claims of a display on eight data lines; `order`: the recording's order of its lines."""
    names = [*EIGHT, *(["RW"] if busy else [])]
    lines = {n: gen.Wave(0) for n in names}
    end = gen.hd44780_eight(lines, 1e-3, said, busy=busy)
    call = dict(zip(names, [*called, "RW"]))
    cap = gen.quantize({call[n]: lines[n] for n in order or names}, 1e6, end + 1e-3, np.random.default_rng(1))
    return decode.export(decode.analyze(cap), cap)["claims"]


@pytest.mark.parametrize("busy", [False, True])
def test_a_display_on_eight_lines(engine, busy):
    said = BEGIN_EIGHT + _text("Temp 25.5\xdfC") + [(0, 0xC0)] + _text("Hello, World!")
    (c,) = _on_eight(said, busy=busy)
    assert (c["protocol"], c["verdict"], c["params"]) == ("hd44780", "confirmed", {"data_bits": 8})
    assert c["roles"] == {n.lower(): n for n in [*EIGHT, *(["RW"] if busy else [])]}
    assert [x["text"] for x in c["result"]["messages"]][-6:] == [
        "display on", "clear", "text goes right", '"Temp 25.5\u00b0C"', "row 2, column 1", '"Hello, World!"']


def test_a_display_on_eight_lines_recorded_the_other_way_round(engine):
    called = ("P9", "P3", *(f"P{20 - k}" for k in range(8)))
    said = BEGIN_EIGHT + _text("Speed 88 km/h") + [(0, 0xC0)] + _text("Gear 3")
    (c,) = _on_eight(said, called=called, order=("D7", "D6", "D5", "D4", "D3", "D2", "D1", "D0", "RS", "E"))
    assert c["roles"] == {r.lower(): n for r, n in zip(EIGHT, called)}


def test_one_row_of_ascii_alone_never_moves_d7(engine):
    (c,) = _on_eight(BEGIN_EIGHT + _text("Hello, World! 42"))
    assert (c["protocol"], c["verdict"]) == ("hd44780", "confirmed")
    assert "d7" not in c["roles"] and c["roles"]["d6"] == "D6"
    assert c["result"]["messages"][-1]["text"] == '"Hello, World! 42"'


def test_eight_lines_of_anything_are_no_display(engine):
    rng = np.random.default_rng(4)
    for _ in range(3):
        got = _on_eight([(int(r), int(v)) for r, v in zip(rng.integers(0, 2, 80), rng.integers(0, 256, 80))])
        assert "hd44780" not in [c["protocol"] for c in got]


@pytest.mark.parametrize("seed", range(6))
def test_a_wave_on_eight_lines_is_no_display(engine, seed):
    """A converter's values pass through the letters and the commands one after another."""
    rng = np.random.default_rng(seed)
    v = np.cumsum(rng.integers(-3, 4, 120)) + 0x50 & 0xFF
    got = _on_eight([(int(x >> 7), int(x & 0x7F | (x & 1) << 7)) for x in v])
    assert "hd44780" not in [c["protocol"] for c in got]


def test_e_high_before_the_controller_starts(engine):
    """E held high until the program sets its pins up, the others going low meanwhile: one pulse of no byte."""
    lines = {n: gen.Wave(1) for n in NAMES}
    lines["E"] = gen.Wave(0)
    lines["E"].set(5e-4, 1)
    for k, n in enumerate(n for n in NAMES if n != "E"):
        lines[n].set(8e-4 + k * 1e-5, 0)
    lines["E"].set(9e-4, 0)
    said = BEGIN + _text("Hello LCD") + [(0, 0xC0)] + _text("counter 0x30, on the second row")
    cap = gen.quantize(lines, 1e6, gen.hd44780(lines, 1e-2, said) + 1e-3, np.random.default_rng(1))
    (c,) = decode.export(decode.analyze(cap), cap)["claims"]
    assert (c["protocol"], c["verdict"]) == ("hd44780", "confirmed")
    assert c["result"]["messages"][-1]["text"] == '"counter 0x30, on the second row"'
