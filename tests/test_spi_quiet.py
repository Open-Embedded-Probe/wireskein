"""An SPI bus asked once or twice: the line that answers moves two or three times only, and is still the bus's."""
import json

import numpy as np
import pytest

from wireskein import _engines
from wireskein._engine import gen

pytestmark = pytest.mark.skipif(not _engines._rust.built(), reason="the Rust core's alone")

NAMED = ("SCK", "MOSI", "MISO", "CS")
PLAIN = ("D0", "D1", "D2", "D3")


@pytest.fixture(autouse=True)
def rust(monkeypatch):
    monkeypatch.delenv("WIRESKEIN_RUST", raising=False)


def spi(names, frames, more=None):
    """The SPI claims of transfers (sent, answered in hex); `more`: another line, its changes in seconds."""
    from wireskein import _core
    clk, mosi, miso, cs = gen.Wave(0), gen.Wave(0), gen.Wave(0), gen.Wave(1)
    t = gen.spi(clk, mosi, miso, cs, 20e-6, [(bytes.fromhex(s), bytes.fromhex(a)) for s, a in frames], 1e6, gap=30e-6)
    waves = dict(zip(names, (clk, mosi, miso, cs)))
    cap = gen.quantize(waves, 20e6, t + 20e-6, np.random.default_rng(17))
    lines = [(c.name, int(c.initial), np.ascontiguousarray(c.edges, dtype=np.int64)) for c in cap.channels]
    if more:
        lines.append((more[0], 0, np.array([round(x * 20e6) for x in more[1]], dtype=np.int64)))
    claims = json.loads(_core.analyze(float(cap.rate), int(cap.n_samples), lines, "null", upper=True))
    return [c for c in claims if c["protocol"] == "spi"]


@pytest.mark.parametrize("frames, answer", [
    ([("30", "00"), ("f100", "0003"), ("0206", "0000"), ("36", "00")], "0003"),
    ([("f700", "0080"), ("7427", "0000"), ("f427", "0000")], "0080"),
    ([("9f000000", "00ffffff")] * 2, "00ffffff"),
    ([("8f00", "000f"), ("2047", "0000")], "000f"),
    ([("d000", "0060")], "0060"),
])
def test_an_answer_that_moves_little(frames, answer):
    (c,) = spi(NAMED, frames)
    assert c["roles"] == {"clk": "SCK", "cs": "CS", "miso": "MISO", "mosi": "MOSI"}
    assert answer in [t["MISO"] for t in c["layers"]["transfers"]]


def test_an_answer_without_a_name():
    """Several changes inside a byte, all at one moment of the clock; two at a byte's ends could be anything's."""
    (c,) = spi(PLAIN, [("f700", "0098"), ("7427", "0000"), ("f427", "0000")])
    assert set(c["roles"].values()) == set(PLAIN)
    (c,) = spi(PLAIN, [("9f000000", "00ffffff"), ("0600", "0000"), ("2047", "0000")])
    assert "D2" not in c["roles"].values()


def test_another_line_is_no_answer():
    """A line that moves while the bus is used, at no moment of its clock."""
    frames = [("f7a5", "0000"), ("7427", "0000"), ("f427", "0000")]
    for at in ((22.3e-6, 30.9e-6), (24e-6, 51e-6)):
        for name in ("INT", "D7", "MISO"):
            (c,) = spi(("SCK", "MOSI", "NC", "CS"), frames, (name, at))
            assert name not in c["roles"].values(), (name, at, c["roles"])
