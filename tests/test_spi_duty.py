"""An SPI clock high for a small part of its period, or low for one, as a program that sets the pin makes it: read like
any other, sure of it, and no LED string all dark."""
import importlib.util
import os
import random

import numpy as np
import pytest

from wireskein import _engines, _rust, decode
from wireskein._engine.model import Capture, Channel

HAS_CORE = importlib.util.find_spec("wireskein._core") is not None
ENGINES = [{}, {_engines.ENGINE_ENV: "rust"}] if HAS_CORE else [{}]
PERIOD = 160                # samples


def _bus(high: int):
    """Mode 0, the clock high for `high` samples of its period; the data changes as the period starts."""
    r = random.Random(4)
    ts = [(b"\x9f\0\0\0", b"\xff\xef\x40\x18")]
    ts += [(bytes([3, 0, k, 0]) + bytes(8), b"\xff" * 4 + r.randbytes(8)) for k in range(6)]
    lines, level = {"SCK": [], "MOSI": [], "MISO": [], "CS": []}, {"SCK": 0, "MOSI": 0, "MISO": 1, "CS": 1}

    def put(name, t, v):
        if level[name] != v:
            level[name] = v
            lines[name].append(t)
    t = 4000
    for sent, back in ts:
        put("CS", t, 0)
        for a, b in zip(sent, back):
            for k in range(7, -1, -1):
                put("MOSI", t + 10, a >> k & 1)
                put("MISO", t + 20, b >> k & 1)
                at = t + (PERIOD // 2 if high <= PERIOD // 2 else PERIOD - high)
                put("SCK", at, 1)
                put("SCK", at + min(high, PERIOD // 2), 0)
                t += PERIOD
        t += PERIOD
        put("CS", t, 1)
        t += 6000
    first = {"MISO": 1, "CS": 1}
    return ts, Capture(160e6, t, [Channel(n, first.get(n, 0), np.asarray(e, np.int64)) for n, e in lines.items()])


@pytest.mark.parametrize("env", ENGINES, ids=lambda e: "rust" if e else "python")
@pytest.mark.parametrize("high", [80, 48, 32, 24, 16, 8])
def test_the_bus_is_read_whatever_its_clocks_duty(env, high):
    ts, cap = _bus(high)
    keep = {k: os.environ.pop(k, None) for k in (_rust.RUST_ENV, _engines.ENGINE_ENV)}
    os.environ.update(env or {_rust.RUST_ENV: "none"})
    try:
        claims = decode.export(decode.analyze(cap), cap, mode="all")["claims"]
    finally:
        for k in keep:
            os.environ.pop(k, None)
            if keep[k] is not None:
                os.environ[k] = keep[k]
    assert [(c["protocol"], c["verdict"]) for c in claims] == [("spi", "confirmed")]
    assert claims[0]["roles"] == {"clk": "SCK", "cs": "CS", "mosi": "MOSI", "miso": "MISO"}
    got = [(bytes.fromhex(t["MOSI"]), bytes.fromhex(t["MISO"])) for t in claims[0]["layers"]["transfers"]]
    assert got == ts
