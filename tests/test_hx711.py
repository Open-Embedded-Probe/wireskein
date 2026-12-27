"""An HX711 (a load cell's converter) on its two lines: the readings, the input and gain each is of, a clock held high
too long inside one. Waveforms made here."""
import numpy as np
import pytest

from wireskein import decode
from wireskein._engine import gen

VALUES = [84213, -1520, 84377, 0x7FFFFF, -0x800000, 90001]


def taken(values=VALUES, rate=10e6, spikes=0, **kw):
    clk, dat = gen.Wave(0), gen.Wave(1)
    end = gen.hx711(clk, dat, 1e-3, values, **kw)
    glitches = {"DT": spikes} if spikes else None
    return gen.quantize({"SCK": clk, "DT": dat}, rate, end, np.random.default_rng(3), glitches=glitches)


def read(cap):
    part = decode.export(decode.analyze(cap), cap)
    (c,) = part["claims"]
    assert (c["protocol"], c["roles"]) == ("hx711", {"clk": "SCK", "data": "DT"}), c
    return c, c["result"]["readings"]


@pytest.mark.parametrize("rate", [2e6, 10e6, 24e6])
def test_the_readings(rate):
    c, rows = read(taken(rate=rate))
    assert c["verdict"] == "confirmed"
    assert [r["value"] for r in rows] == VALUES
    assert all(r["ok"] and r["clocks"] == 25 and r["next"] == "A128" for r in rows)
    assert "input" not in rows[0] and all(r["input"] == "A128" for r in rows[1:])


def test_two_inputs_in_turn():
    _, rows = read(taken(clocks=[26, 25, 26, 25, 26, 25]))
    assert [r.get("input") for r in rows] == [None, "B32", "A128", "B32", "A128", "B32"]


def test_one_reading_is_likely():
    c, rows = read(taken(values=[84213]))
    assert (c["verdict"], rows[0]["value"]) == ("likely", 84213)


def test_a_clock_held_high_turns_the_chip_off():
    c, rows = read(taken(off={2: (9, 75e-6)}))
    assert c["verdict"] == "confirmed"
    assert [r["ok"] for r in rows] == [True, True, False, True, True, True]
    assert rows[2]["off_at"] == 9 and rows[2]["value"] != VALUES[2]
    # (held shorter than that, the chip goes on)
    _, rows = read(taken(off={2: (9, 40e-6)}))
    assert all(r["ok"] for r in rows) and rows[2]["value"] == VALUES[2]


def test_through_spikes():
    _, rows = read(taken(rate=24e6, spikes=12))
    assert sum(r["value"] == v for r, v in zip(rows, VALUES)) >= 5

