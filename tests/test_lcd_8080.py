"""A display wired on eight data lines (the 8080's bus): its lines are told apart by what they say, and what it is told
is in words; alike in both engines."""
import importlib.util

import numpy as np
import pytest

from wireskein import _engines, decode
from wireskein._engine import gen

HAS_CORE = importlib.util.find_spec("wireskein._core") is not None
DATA = [f"D{k}" for k in range(8)]
BEGIN = [(0x01, []), (0x11, []), (0xCB, [0x39, 0x2C, 0, 0x34, 2]), (0x36, [0x48]), (0x3A, [0x55]), (0x29, [])]


@pytest.fixture(params=["none", "rust"] if HAS_CORE else ["none"])
def engine(request, monkeypatch):
    monkeypatch.delenv(_engines.ENGINE_ENV, raising=False)
    monkeypatch.delenv("WIRESKEIN_RUST", raising=False)
    monkeypatch.setenv(*(("WIRESKEIN_RUST", "none") if request.param == "none" else (_engines.ENGINE_ENV, "rust")))


def _area(x, y, w, h, seed=1):
    """A part of the screen filled: its columns, its rows, two bytes a pixel."""
    of = [[a >> 8, a & 255, a + n - 1 >> 8, a + n - 1 & 255] for a, n in ((x, w), (y, h))]
    return [(0x2A, of[0]), (0x2B, of[1]), (0x2C, np.random.default_rng(seed).integers(0, 256, 2 * w * h).tolist())]


def _claims(said, order=("WR", "DC", "CS", *DATA), hints=None):
    lines = {n: gen.Wave(int(n in ("WR", "DC", "CS"))) for n in ("WR", "DC", "CS", *DATA)}
    if "CS" not in order:
        del lines["CS"]
    end = gen.lcd8080(lines, 1e-4, said)
    cap = gen.quantize({n: lines[n] for n in order}, 24e6, end + 1e-4, np.random.default_rng(1))
    return decode.export(decode.analyze(cap, hints), cap)["claims"]


@pytest.mark.parametrize("order", [("WR", "DC", "CS", *DATA), ("CS", *DATA[::-1], "DC", "WR"), (*DATA, "DC", "WR")])
def test_the_lines_are_told_apart(engine, order):
    (c,) = _claims(BEGIN + _area(10, 20, 8, 4), order)
    assert (c["protocol"], c["verdict"], c["params"]) == ("lcd8080", "confirmed", {"data_bits": 8})
    assert c["roles"] == {n.lower(): n for n in order}
    assert c["devices"] == [{"device": "ILI9341", "level": "identified"}]
    w = c["result"]["writes"]
    assert [x.get("command") or x["data"] for x in w][2:8] == ["cb", "392c003402", "36", "48", "3a", "55"]
    assert all(a["e"] <= b["s"] for a, b in zip(w, w[1:]))


def test_what_it_is_told_is_in_words(engine):
    from wireskein._engine import devices
    (c,) = _claims(BEGIN + _area(10, 20, 8, 4))
    (d,) = devices.displays8080(c["result"], devices.load_packs())
    assert [m["text"] for m in d.messages] == [
        "reset", "wakes up", "setting 0xcb: 0x39 0x2c 0x00 0x34 0x02", "orientation: right to left, BGR",
        "colours of 16 bits", "display on", "columns 10 to 17", "rows 20 to 23", "8 x 4 pixels"]


def test_a_screen_filled_is_enough(engine):
    """Three commands: as many pixels came as the columns and rows hold."""
    (c,) = _claims(_area(0, 0, 64, 48))
    assert (c["protocol"], c["roles"]["dc"], c["roles"]["d0"]) == ("lcd8080", "DC", "D0")
    assert c["verdict"] in ("confirmed", "likely") and len(c["result"]["writes"][-1]["data"]) == 2 * 64 * 48 * 2


@pytest.mark.parametrize("kind", ["random", "counter", "few"])
def test_other_lines_beside_a_strobe_are_none(engine, kind):
    r = np.random.default_rng(3)
    few = r.integers(0, 256, 6)
    byte = {"random": lambda k: int(r.integers(256)), "counter": lambda k: k & 255, "few": lambda k: int(few[k % 5])}[kind]
    said = [(byte(9 * k), [byte(9 * k + j) for j in range(1, 1 + int(r.integers(0, 8)))]) for k in range(40)]
    assert "lcd8080" not in [c["protocol"] for c in _claims(said)]


def test_one_command_over_and_over_is_none(engine):
    """A camera's blank rows, where one of its lines is taken for D/C; lines the hints name are read as they are."""
    said = [*BEGIN, *[(0x00, [])] * 40, *_area(0, 0, 16, 16)]
    assert "lcd8080" not in [c["protocol"] for c in _claims(said)]
    pins = {"wr": "WR", "dc": "DC", **{f"d{k}": f"D{k}" for k in range(8)}}
    (c,) = _claims(said, hints={"buses": [{"protocol": "lcd8080", "pins": pins}], "protocols": ["lcd8080"]})
    assert c["protocol"] == "lcd8080"


def test_the_lines_the_hints_name_are_kept_to(engine):
    pins = {"wr": "WR", "dc": "DC", **{f"d{k}": f"D{k}" for k in range(8)}}
    (c,) = _claims(BEGIN + _area(10, 20, 8, 4), ("D3", "WR", "D0", "D1", "DC", "D2", "D4", "D7", "D6", "D5"),
                   {"buses": [{"protocol": "lcd8080", "pins": pins}]})
    assert (c["protocol"], c["verdict"], c["roles"]) == ("lcd8080", "confirmed", pins)
