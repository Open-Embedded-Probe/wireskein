"""An I2C bus whose clock stops part way (a probe's glitch filter locked up on its slow edges, a wire come off) while its
data line goes on: read up to there, and what the data line does after it is no UART."""
import importlib.util
import os

import numpy as np
import pytest

from wireskein import _engines, _rust, decode
from wireskein._engine.model import Capture, Channel

HAS_CORE = importlib.util.find_spec("wireskein._core") is not None
ENGINES = [{}, {_engines.ENGINE_ENV: "rust"}] if HAS_CORE else [{}]
RATE, Q = 20e6, 50          # a clock of 100 kHz: a quarter of its period


def _asked(n: int, clocked: int) -> Capture:
    """0x13 asked n times for a write, nobody there (S, 0x26, no ACK, P); SCL's changes of the first `clocked` only."""
    scl, sda, t = [], [], 1000
    for k in range(n):
        level = 0
        sda.append(t)                                   # S
        clock = [t + Q]
        t += Q
        for b in (0, 0, 1, 0, 0, 1, 1, 0, 1, 0):        # (the last: SDA low before the STOP)
            t += Q
            if b != level:
                sda.append(t)
                level = b
            clock += [t + Q, t + 3 * Q]
            t += 3 * Q
        clock.pop()                                     # SCL stays high
        sda.append(t)                                   # P
        t += 3000
        if k < clocked:
            scl += clock
    return Capture(RATE, t, [Channel("D0", 1, np.asarray(scl, np.int64)), Channel("D1", 1, np.asarray(sda, np.int64))])


def _claims(env: dict, cap):
    keep = {k: os.environ.pop(k, None) for k in (_rust.RUST_ENV, _engines.ENGINE_ENV)}
    os.environ.update(env or {_rust.RUST_ENV: "none"})
    try:
        return decode.export(decode.analyze(cap), cap)["claims"]
    finally:
        for k in keep:
            os.environ.pop(k, None)
            if keep[k] is not None:
                os.environ[k] = keep[k]


@pytest.mark.parametrize("env", ENGINES)
@pytest.mark.parametrize("clocked", [5, 15, 40])
def test_read_to_where_its_clock_stopped(env, clocked):
    got = _claims(env, _asked(40, clocked))
    assert [(c["protocol"], c["verdict"]) for c in got] == [("i2c", "confirmed")]
    assert got[0]["roles"] == {"scl": "D0", "sda": "D1"}
    read = got[0]["result"]["transactions"]
    assert len(read) == clocked and all((x["addr"], x["addr_ack"]) == (0x13, False) for x in read)


@pytest.mark.parametrize("env", ENGINES)
def test_a_line_that_goes_on_beside_a_clock_is_no_bus(env):
    # (a clock that stops, and a line that never kept to it: nothing of an I2C bus)
    clock = np.arange(1000, 1000 + 400 * 2 * Q, 2 * Q, dtype=np.int64)
    rng = np.random.default_rng(3)
    line = 1000 + np.cumsum(rng.integers(30, 900, 600)).astype(np.int64)
    cap = Capture(RATE, int(line[-1]) + 5000, [Channel("D0", 1, clock), Channel("D1", 1, line)])
    assert not [c for c in _claims(env, cap) if c["protocol"] == "i2c"]
