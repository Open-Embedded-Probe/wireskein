"""An HX711 (a load cell's converter) on its two lines: the readings, the input and gain each is of, a clock held high
too long inside one. Waveforms made here."""
from dataclasses import replace

import numpy as np
import pytest

from wireskein import _fileformat as fileformat
from wireskein import decode
from wireskein._engine import fileio, gen
from wireskein._engine.model import Capture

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


def test_one_reading_the_chip_was_turned_off_within_is_not_likely():
    """As many clocks as a reading takes, one of them held high: an SPI's bytes with a rest do that too."""
    cap = taken(values=[84213], off={0: (9, 75e-6)})
    part = decode.export(decode.analyze(cap), cap)
    assert [c["verdict"] for c in part["claims"] if c["protocol"] == "hx711"] in ([], ["ambiguous"])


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


def test_several_chips_on_one_clock():
    a, b = taken(), taken(values=[-v - 1 for v in VALUES[::-1]])
    cap = Capture(a.rate, a.n_samples, [a.channel("SCK"), a.channel("DT"), replace(b.channel("DT"), name="DT2")])
    (c,) = decode.export(decode.analyze(cap), cap)["claims"]
    assert (c["verdict"], c["roles"]) == ("confirmed", {"clk": "SCK", "data0": "DT", "data1": "DT2"})
    rows = c["result"]["readings"]
    assert [r["value"] for r in rows if r["pin"] == "DT"] == VALUES
    assert [r["value"] for r in rows if r["pin"] == "DT2"] == [-v - 1 for v in VALUES[::-1]]


@pytest.mark.parametrize("pins", [{"clk": "SCK", "data": "DT"}, {"clk": "SCK", "data": "DT2"},
                                  {"clk": "SCK", "data0": "DT", "data1": "DT2"}])
def test_decoded_by_hand(pins, tmp_path):
    a, b = taken(), taken(values=VALUES[::-1])
    cap = Capture(a.rate, a.n_samples, [a.channel("SCK"), a.channel("DT"), replace(b.channel("DT"), name="DT2")])
    f = fileformat.write(tmp_path / "scale.wireskein", int(a.rate),
                         [fileio.to_channel(c, cap.n_samples) for c in cap.channels])
    (bus,) = decode.decode_file(f, {"buses": [{"protocol": "hx711", "pins": pins}]})["parts"][0]["buses"]
    rows = bus["result"]["readings"]
    assert [r["value"] for r in rows if r.get("pin", pins.get("data")) == list(pins.values())[1]] == (
        VALUES[::-1] if pins.get("data") == "DT2" else VALUES)


def test_a_clock_high_for_most_of_its_period_is_none():
    clk, dat = gen.Wave(1), gen.Wave(1)          # (25 long highs between short lows: another chip's, 9 kHz)
    for k in range(26):
        clk.set(1e-3 + k * 108e-6, 0)
        clk.set(1e-3 + k * 108e-6 + 10e-6, 1)
    dat.set(0.9e-3, 0)
    dat.set(1e-3 + 24.5 * 108e-6, 1)
    cap = gen.quantize({"SCK": clk, "DT": dat}, 2e6, 5e-3, np.random.default_rng(1))
    assert not [c for c in decode.export(decode.analyze(cap), cap)["claims"] if c["protocol"] == "hx711"]
