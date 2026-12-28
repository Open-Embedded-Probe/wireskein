"""A shift register (74HC595) has no select: a pulse on its latch tells one transfer from the next, whichever side of
it the pulse is on; alike in both engines."""
import importlib.util

import numpy as np
import pytest

from wireskein import _engines, decode
from wireskein._engine import gen

HAS_CORE = importlib.util.find_spec("wireskein._core") is not None
SENT = [0x01, 0x02, 0x04, 0x08, 0x10]


@pytest.fixture(params=["none", "rust"] if HAS_CORE else ["none"])
def engine(request, monkeypatch):
    monkeypatch.delenv(_engines.ENGINE_ENV, raising=False)
    monkeypatch.delenv("WIRESKEIN_RUST", raising=False)
    monkeypatch.setenv(*(("WIRESKEIN_RUST", "none") if request.param == "none" else (_engines.ENGINE_ENV, "rust")))


def _claims(after=True, latch=True, sent=SENT, names=None):
    """The bytes, the highest bit first, and one of the outputs."""
    lines = {n: gen.Wave(0) for n in ("DATA", "CLK", "LATCH", "Q1")}
    t, held = 40e-6, 0

    def pulse():
        if latch:
            lines["LATCH"].set(t + 10e-6, 1)
            lines["LATCH"].set(t + 15e-6, 0)
        lines["Q1"].set(t + 10.03e-6, held >> 1 & 1)
    for x in sent:
        if not after:
            pulse()
            t += 25e-6
        for k in range(7, -1, -1):
            lines["DATA"].set(t, x >> k & 1)
            lines["CLK"].set(t + 5e-6, 1)
            lines["CLK"].set(t + 10e-6, 0)
            t += 10e-6
        held = x
        if after:
            pulse()
            t += 25e-6
        t += 60e-6
    if names:
        lines = {new: lines[old] for old, new in names.items()}
    cap = gen.quantize(lines, 20e6, t, np.random.default_rng(1))
    return decode.export(decode.analyze(cap), cap)["claims"]


@pytest.mark.parametrize("after", [True, False])
def test_a_latch_tells_the_transfers_apart(engine, after):
    (c,) = _claims(after)
    assert (c["protocol"], c["verdict"], c["roles"]) == ("spi", "likely", {"clk": "CLK", "data0": "DATA"})
    assert [x["DATA"] for x in c["result"]["transfers"]] == [f"{x:02x}" for x in SENT]


@pytest.mark.skipif(not HAS_CORE, reason="the Rust core reads by the names")
@pytest.mark.parametrize("names, read", [(("DATA", "CLK", "LATCH"), True), (("SER", "SRCLK", "RCLK"), True),
                                         (("DS", "SHCP", "STCP"), True), (("DATA", "CLK", "BUSY"), False)])
def test_a_byte_is_read_by_the_names(names, read, monkeypatch):
    """One byte says too little by itself; a shift register's pins by their names say what they are."""
    monkeypatch.delenv("WIRESKEIN_RUST", raising=False)
    monkeypatch.setenv(_engines.ENGINE_ENV, "rust")
    claims = _claims(sent=[0x81], names=dict(zip(("DATA", "CLK", "LATCH"), names)))
    got = [(c["verdict"], c["roles"], [x[names[0]] for x in c["result"]["transfers"]]) for c in claims
           if c["verdict"] == "named"]
    assert got == ([("named", {"clk": names[1], "data0": names[0]}, ["81"])] if read else [])


def test_without_it_the_bytes_are_less_sure(engine):
    assert max(c["score"] for c in _claims(latch=False)) < max(c["score"] for c in _claims())
