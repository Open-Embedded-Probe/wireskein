"""A panel of LEDs (the Rust core's hub75.rs). Waveforms made here: 32 x 16, eight rows of the upper half and eight of
the lower half told at once, the clock at rest or running on between the rows."""
import json

import numpy as np
import pytest

from wireskein import _engines
from wireskein._engine import gen

pytestmark = pytest.mark.skipif(not _engines._rust.built(), reason="the Rust core's alone")

COLOURS = ("R1", "G1", "B1", "R2", "G2", "B2")


def claims(names=COLOURS, on=False, frames=3, dark=False, light="OE"):
    rng = np.random.default_rng(7)
    picture = rng.integers(0, 8, (16, 32))
    data, address = [gen.Wave(0) for _ in names], [gen.Wave(0) for _ in range(3)]
    clk, lat, oe, t = gen.Wave(0), gen.Wave(0), gen.Wave(1), 20e-6
    for k in range(frames * 8):
        row = k % 8
        for x in range(32):
            for j, d in enumerate(data):
                d.set(t, int(picture[row + 8 * (j // 3)][x]) >> j % 3 & 1)
            clk.set(t + 50e-9, 1)
            clk.set(t + 100e-9, 0)
            t += 100e-9
        oe.set(t - 50e-9, 1)
        for j, a in enumerate(address):
            a.set(t + 200e-9, row >> j & 1)
        lat.set(t + 300e-9, 1)
        lat.set(t + 400e-9, 0)
        if not dark or k // 8 % 2:
            oe.set(t + 600e-9, 0)
        if on:
            for x in range(8):
                clk.set(t + 100e-9 * x + 450e-9, 1)
                clk.set(t + 100e-9 * x + 500e-9, 0)
            t += 1.3e-6
        else:
            t += 20e-6
    waves = dict(zip(names, data)) | {"A": address[0], "B": address[1], "C": address[2], "CLK": clk, "LAT": lat,
                                      light: oe}
    cap = gen.quantize(waves, 50e6, t + 20e-6, np.random.default_rng(4))
    from wireskein import _core
    lines = [(c.name, int(c.initial), np.ascontiguousarray(c.edges, dtype=np.int64)) for c in cap.channels]
    return picture, json.loads(_core.analyze(float(cap.rate), int(cap.n_samples), lines, "null", upper=True))


@pytest.mark.parametrize("names", [COLOURS, ("D0", "D1", "D2", "D3", "D4", "D5")])
def test_a_panel(names):
    picture, (c,) = claims(names)
    assert (c["protocol"], c["verdict"]) == ("hub75", "confirmed")
    assert c["roles"] == {"clk": "CLK", "lat": "LAT", "oe": "OE", "a": "A", "b": "B", "c": "C",
                          **dict(zip(("r1", "g1", "b1", "r2", "g2", "b2"), names))}
    assert (c["params"]["width"], c["params"]["height"]) == (32, 16)
    for r in c["layers"]["frames"]:
        assert r["upper"] == "".join(".RGYBMCW"[x] for x in picture[r["row"]]) and r["ok"]
        assert r["lower"] == "".join(".RGYBMCW"[x] for x in picture[r["row"] + 8])


def test_the_clock_runs_on():
    """What is clocked in while the row is let light goes out at the far end: a row is as long as from latch to latch."""
    _, (c,) = claims(on=True)
    assert c["protocol"] == "hub75" and c["params"]["width"] == 40


@pytest.mark.parametrize("light", ["OE", "X"])
def test_some_of_it_is_dark(light):
    """The line that lets the rows light rests for every other picture: it says no row."""
    _, (c,) = claims(frames=6, dark=True, light=light)
    assert (c["protocol"], c["verdict"], c["roles"]["oe"]) == ("hub75", "confirmed", light)
    assert (c["params"]["width"], c["params"]["height"]) == (32, 16)
