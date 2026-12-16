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
