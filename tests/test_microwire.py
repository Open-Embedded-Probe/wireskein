"""Microwire EEPROMs (93C46 and those like it): CS high around each command, a start bit, two bits of what to do, an
address and data as wide as the commands' lengths tell."""
import numpy as np
import pytest

from wireskein import _engines, decode
from wireskein._engine import gen

RUST = _engines._rust.built()
FULL = [("READ", 0, [0x4242]), ("READ", 0, [0x1234, 0x5678, 0x9ABC, 0xDEF0]), ("EWEN", 0, []), ("ERASE", 5, []),
        ("WRITE", 5, [0xCAFE]), ("READ", 5, [0xCAFE]), ("WRAL", 0, [0x00FF]), ("ERAL", 0, []), ("EWDS", 0, [])]


@pytest.fixture(params=[pytest.param("rust", marks=pytest.mark.skipif(not RUST, reason="no Rust core")), None])
def engine(request, monkeypatch):
    monkeypatch.setenv("WIRESKEIN_RUST", "none") if request.param is None else None
    return request.param


def _claims(commands, do=True, beside=None, **how):
    lines = {n: gen.Wave(0) for n in ("CS", "SK", "DI", *(["DO"] if do else []))}
    end = gen.microwire(lines["SK"], lines["CS"], lines["DI"], lines.get("DO"), 1e-3, commands, **how)
    if beside is not None:
        beside(lines, end)
    cap = gen.quantize(lines, 8e6, end + 1e-3, np.random.default_rng(1))
    return decode.export(decode.analyze(cap), cap)["claims"]


def test_what_the_commands_do(engine):
    (c,) = _claims(FULL)
    assert (c["protocol"], c["verdict"], c["params"]) == ("microwire", "confirmed", {"address_bits": 8, "data_bits": 16})
    assert c["roles"] == {"clk": "SK", "cs": "CS", "di": "DI", "do": "DO"}
    rows = c["result"]["transactions"]
    assert [(r["op"], r.get("addr"), r.get("data")) for r in rows if r["op"] != "BUSY"] == [
        ("READ", 0, "4242"), ("READ", 0, "123456789abcdef0"), ("EWEN", None, None), ("ERASE", 5, None),
        ("WRITE", 5, "cafe"), ("READ", 5, "cafe"), ("WRAL", None, "00ff"), ("ERAL", None, None), ("EWDS", None, None)]
    busy = [r for r in rows if r["op"] == "BUSY"]
    assert len(busy) == 4 and all(abs(r["e"] - r["s"] - 0.4e-3 * 8e6) < 8 for r in busy)


@pytest.mark.parametrize("address_bits,data_bits", [(6, 16), (8, 16), (10, 16), (7, 8), (9, 8), (11, 8)])
@pytest.mark.parametrize("more", [0, 1])
def test_the_widths_are_told_by_the_commands(engine, address_bits, data_bits, more):
    """A chip read from its first word on; some hosts give a clock more at the end."""
    rng = np.random.default_rng(address_bits)
    words = [int(v) for v in rng.integers(0, 1 << data_bits, 24)]
    (c,) = _claims([("READ", k, [w]) for k, w in enumerate(words)], address_bits=address_bits, data_bits=data_bits,
                   more=more)
    assert (c["protocol"], c["verdict"]) == ("microwire", "confirmed")
    assert c["params"] == {"address_bits": address_bits, "data_bits": data_bits}
    assert [(r["addr"], int(r["data"], 16)) for r in c["result"]["transactions"]] == list(enumerate(words))


def test_one_line_for_both_ways(engine):
    rng = np.random.default_rng(5)
    words = [int(v) for v in rng.integers(0, 1 << 16, 24)]
    (c,) = _claims([("READ", k, [w]) for k, w in enumerate(words)], do=False, address_bits=6)
    assert (c["protocol"], c["verdict"], c["roles"]) == ("microwire", "confirmed", {"clk": "SK", "cs": "CS", "di": "DI"})
    assert [(r["addr"], int(r["data"], 16)) for r in c["result"]["transactions"]] == list(enumerate(words))


def test_a_clock_that_other_parts_use_too(engine):
    """The clock runs on while CS is low, most of its clocks for others (an FTDI's 93C46)."""
    def more(lines, end):
        t = end + 50e-6
        for k in range(3000):
            lines["SK"].set(t, 1)
            lines["SK"].set(t + 1e-6, 0)
            t += 2e-6
    rng = np.random.default_rng(7)
    got = _claims([("READ", k, [int(rng.integers(0, 1 << 16))]) for k in range(20)], beside=more, address_bits=6)
    assert ("microwire", "confirmed") in [(c["protocol"], c["verdict"]) for c in got]


def test_one_command_is_too_little(engine):
    assert ("microwire", "confirmed") not in [(c["protocol"], c["verdict"]) for c in _claims(FULL[:1])]


@pytest.mark.parametrize("seed", range(4))
def test_an_spi_s_bytes_and_nines_are_none(engine, seed):
    """A select held low around whole bytes or words of nine bits, whichever line is taken for CS."""
    rng = np.random.default_rng(seed)
    lines = {n: gen.Wave(int(n == "CS")) for n in ("CS", "CLK", "MOSI", "MISO")}
    t = 1e-3
    for _ in range(60):
        lines["CS"].set(t, 0)
        for _ in range(9 * int(rng.integers(1, 5)) if seed % 2 else 8 * int(rng.integers(1, 5))):
            lines["MOSI"].set(t + 1e-6, int(rng.integers(0, 2)))
            lines["MISO"].set(t + 1e-6, int(rng.integers(0, 2)))
            lines["CLK"].set(t + 2e-6, 1)
            lines["CLK"].set(t + 3e-6, 0)
            t += 2e-6
        lines["CS"].set(t + 2e-6, 1)
        t += 20e-6
    cap = gen.quantize(lines, 8e6, t, np.random.default_rng(1))
    assert "microwire" not in [c["protocol"] for c in decode.export(decode.analyze(cap), cap)["claims"]]
