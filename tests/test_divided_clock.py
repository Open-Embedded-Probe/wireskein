"""Lines that are one clock divided carry no protocol (rust plan notes §79): the demo device's demo:counter (line k
bit k of the sample index, the clock / 2^k) was read as SWD, confirmed (D1 SWCLK, D3 SWDIO: one DP write of FAULT
again and again), its lines as I2S (SD the bit clock / 2, 0x5555 in every slot) and as SPI (0x33 in every byte).
Waveforms made here, run on the default engine and on Python's (WIRESKEIN_RUST=none)."""
import numpy as np

from wireskein import decode
from wireskein._engine import gen
from wireskein._engine.model import Capture, Channel


def counter(lines, n=200_000) -> Capture:
    """demo:counter's lines: line k changes every 2^k samples, low first."""
    return Capture(1e6, n, [Channel(f"D{k}", 0, np.arange(1 << k, n, 1 << k, dtype=np.int64)) for k in lines])


def sure(cap):
    ex = decode.export(decode.analyze(cap), cap, mode="final")
    return [(c["protocol"], c["roles"]) for c in ex["claims"] if c["verdict"] in ("confirmed", "likely")]


def test_a_counter_is_no_bus():
    for lines in ((0, 1, 2, 3, 4, 5, 6, 7), (1, 2, 3, 4), (3, 5), (2, 4, 6), tuple(range(3, 12))):
        assert sure(counter(lines)) == [], lines


def test_a_counter_beside_a_bus_leaves_the_bus():
    """A real SWD bus and I2S bus read as before beside a counter's lines."""
    rng = np.random.default_rng(79)
    clk, dio = gen.Wave(0), gen.Wave(1)
    packets = [{"apndp": int(rng.integers(0, 2)), "rnw": int(rng.integers(0, 2)), "a": int(rng.integers(0, 4)),
                "ack": 1, "data": int(rng.integers(0, 2 ** 32))} for _ in range(40)]
    end = gen.swd(clk, dio, 10e-6, packets, 250e3)
    b, w, s = gen.Wave(0), gen.Wave(0), gen.Wave(0)
    frames = [(int(x), int(y)) for x, y in rng.integers(-(1 << 15), 1 << 15, (200, 2))]
    end = max(end, gen.i2s(b, w, s, 10e-6, frames, 48000, slot=32, bits=16, fmt="i2s"))
    waves = {"SWCLK": clk, "SWDIO": dio, "BCLK": b, "WS": w, "SD": s}
    for k in range(4):
        q = gen.Wave(0)
        gen.pwm(q, 0.0, end + 10e-6, 125e3 / (1 << k), 0.5)
        waves[f"Q{k}"] = q
    cap = gen.quantize(waves, 25e6, end + 10e-6, rng)
    got = sure(cap)
    assert ("swd", {"swclk": "SWCLK", "swdio": "SWDIO"}) in got
    assert ("i2s", {"sck": "BCLK", "ws": "WS", "sd": "SD"}) in got
    assert all(set(r.values()) <= {"SWCLK", "SWDIO", "BCLK", "WS", "SD"} for _, r in got), got


def test_the_demo_s_buses_are_read_as_they_are_sent(tmp_path):
    """demo:buses (wireskein-capture's demo_buses, through the Rust core's driver) read on the default engine and on
    Python's: UART on D0 and D7, I2C on D1 / D2, SPI on D3..D6, nothing else, and no line told stopped."""
    import importlib.util

    import pytest

    from wireskein import sources
    if importlib.util.find_spec("wireskein._core") is None:
        pytest.skip("the Rust core (wireskein._core) not built")
    req = sources.Request([(f"D{k}", f"D{k}") for k in range(10)], 1_000_000, 100_000)
    out = sources.capture("demo:buses?lines=16&pace=fast", req, tmp_path / "b.wireskein")
    cap = decode._load(out)
    ex = decode.export(decode.analyze(cap), cap, mode="final")
    got = {(c["protocol"], tuple(sorted(c["roles"].values()))): c for c in ex["claims"]
           if c["verdict"] in ("confirmed", "likely")}
    assert set(got) == {("uart", ("D0",)), ("uart", ("D7",)), ("i2c", ("D1", "D2")),
                        ("spi", ("D3", "D4", "D5", "D6"))}, sorted(got)
    assert got[("uart", ("D0",))]["result"]["lines"][0] == "Hello, wireskein!"
    assert got[("uart", ("D7",))]["result"]["lines"][0] == "OK"
    t = got[("i2c", ("D1", "D2"))]["result"]["transactions"][:2]
    assert [(x["addr"], x["rw"], x["bytes"]) for x in t] == [(0x50, "write", "00"), (0x50, "read", "1234")]
    spi = got[("spi", ("D3", "D4", "D5", "D6"))]["result"]["transfers"][0]
    assert {spi["D4"], spi["D5"]} == {"9f000000", "ffef4018"}
    assert not any("stopped" in (c.get("reading") or {}) for c in ex["claims"])
