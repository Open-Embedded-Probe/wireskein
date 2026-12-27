"""An SPI bus asked very little - a flash's identity read once or twice, a register or two -: the reading holds both its
data lines though one of them changes a few times only, and no line that merely moves beside it. The lines are put
together here, a bit at a time."""
import importlib.util
import os

import numpy as np
import pytest

from wireskein import _engines, _rust, decode
from wireskein._engine.model import Capture, Channel

HAS_CORE = importlib.util.find_spec("wireskein._core") is not None
ENGINES = [{}, {_engines.ENGINE_ENV: "rust"}] if HAS_CORE else [{}]
RATE, HALF = 16e6, 8        # a clock of 1 MHz


def _bus(transfers, gap=600, beside=()):
    """Mode 0, the most significant bit first: transfers of (what is sent, what comes back), CS low around each; the
    answer's line pulled up. beside: (name, its changes) of more lines."""
    lines = {"SCK": [], "MOSI": [], "MISO": [], "CS": []}
    level = {"SCK": 0, "MOSI": 0, "MISO": 1, "CS": 1}

    def put(name, t, v):
        if level[name] != v:
            level[name] = v
            lines[name].append(t)
    t = 400
    for sent, back in transfers:
        put("CS", t, 0)
        for a, b in zip(sent, back):
            for k in range(7, -1, -1):
                put("MOSI", t + 1, a >> k & 1)
                put("MISO", t + 2, b >> k & 1)
                t += HALF
                put("SCK", t, 1)
                t += HALF
                put("SCK", t, 0)
        t += HALF
        put("CS", t, 1)
        put("MISO", t + 1, 1)
        t += gap
    first = {"MISO": 1, "CS": 1}
    chans = [Channel(n, first.get(n, 0), np.asarray(e, np.int64)) for n, e in lines.items()]
    chans += [Channel(n, 0, np.asarray(e, np.int64)) for n, e in beside]
    return Capture(RATE, t + 4000, chans)


def _spi(env: dict, cap):
    """cap's SPI claims with the engine env names, as {verdict, lines of data, select}."""
    keep = {k: os.environ.pop(k, None) for k in (_rust.RUST_ENV, _engines.ENGINE_ENV)}
    os.environ.update(env or {_rust.RUST_ENV: "none"})
    try:
        claims = decode.export(decode.analyze(cap, {"names": False}), cap)["claims"]
    finally:
        for k in keep:
            os.environ.pop(k, None)
            if keep[k] is not None:
                os.environ[k] = keep[k]
    return [(c["verdict"], {v for r, v in c["roles"].items() if r not in ("clk", "cs")}, c["roles"].get("cs"))
            for c in claims if c["protocol"] == "spi"]


IDENTITY = (b"\x9f\0\0\0", b"\xff\xef\x40\x18")
READ = (b"\x03\0\0\0\0\0", b"\xff\xff\xff\xff\x5b\xa7")      # two bytes from address 0: MOSI changes twice a transfer


@pytest.mark.parametrize("env", ENGINES)
def test_a_data_line_of_few_changes_is_the_bus_s(env):
    got = _spi(env, _bus([READ] * 3))
    assert len(got) == 1 and got[0][0] in ("confirmed", "likely"), got
    assert got[0][1:] == ({"MOSI", "MISO"}, "CS"), got


@pytest.mark.parametrize("env", ENGINES)
def test_a_line_moving_a_few_times_beside_the_bus_is_not(env):
    # (an enable and an interrupt: in and out of the transfers, at no one place of the clock's period)
    beside = [("EN", [423, 1410, 1990]), ("INT", [446, 551, 613, 860, 1931, 2033])]
    got = _spi(env, _bus([READ] * 3, beside=beside))
    assert got and got[0][1:] == ({"MOSI", "MISO"}, "CS"), got


@pytest.mark.parametrize("env", ENGINES)
def test_the_select_of_another_bus_is_not(env):
    # (a bus five times slower, the other's four transfers inside one of its own: the select of those changes once a bit
    # of the slow bus at most, always between its sampling edges - as a data line of few changes would)
    slow = _bus([(b"\xc7\x94\x14\xf8\x41\xe2", b"\x1e\x0a\x55\xe5\x1a\x46")] * 2)
    fast = _bus([(b"\xd2", b"\xaa"), (b"\xee", b"\x2a"), (b"\x1b", b"\x3c"), (b"\x5f", b"\x7c")], gap=104)
    chans = [Channel(c.name, c.initial, c.edges * 5) for c in slow.channels]
    chans += [Channel("F" + c.name, c.initial, c.edges + 2088) for c in fast.channels]
    got = _spi(env, Capture(RATE, slow.n_samples * 5, chans))
    assert sorted(x[1:] for x in got if x[1] & {"MOSI", "MISO"}) == [({"MOSI", "MISO"}, "CS")], got
    assert all("FCS" not in x[1] for x in got), got


@pytest.mark.skipif(not HAS_CORE, reason="the Rust core is not built")
@pytest.mark.parametrize("sent, back, data", [
    (*IDENTITY, {"MOSI", "MISO"}),                   # one read of an identity
    (b"\x8a\x00", b"\xff\x5b", {"MOSI", "MISO"}),    # one register read
    (b"\x35\xa9", b"\xff\xff", {"MOSI"}),            # two bytes to a converter, nothing back
])
def test_one_transfer_alone(sent, back, data):
    # (no line keeps to the clock for certain in so few changes: the select's one window says which are its data)
    got = _spi({_engines.ENGINE_ENV: "rust"}, _bus([(sent, back)]))
    assert got and got[0][1:] == (data, "CS"), got


@pytest.mark.parametrize("env", ENGINES, ids=lambda e: "rust" if e else "python")
def test_one_register_read_is_likely(env):
    # (three bytes under a select, both lines moving: not only a guess, and one transfer alone is no proof)
    got = _spi(env, _bus([(b"\xaa\x5c\x00", b"\xff\xff\x58")]))
    assert [x[1:] for x in got] == [({"MOSI", "MISO"}, "CS")], got
    assert got[0][0] in ("likely", "confirmed"), got
