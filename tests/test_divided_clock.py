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


def bounced(edges: np.ndarray, every: int = 10, at: int = 3) -> np.ndarray:
    """A bounce after one edge in `every`: the line back for a tick, a tick after the edge (a slow edge crossing the
    threshold again: the bench's bounce noise)."""
    e = np.asarray(edges, np.int64)
    b = e[at::every]
    return np.unique(np.concatenate([e, b + 1, b + 2]))


def test_a_bounced_divided_line_is_still_divided():
    """A bounce at a tenth of the edges splits a divided line's runs past the share of one length (rust plan notes
    §80): looked at with its changes a tick or two apart merged, it is the clock divided as before; data bounced the
    same stays data."""
    from wireskein._engine.scoring import divided
    quarter = np.arange(20, 20_000, 20, dtype=np.int64)          # the clock (10 ticks a bit) / 4
    assert divided(quarter, 10.0) == 0.05
    assert divided(bounced(quarter), 10.0) < 0.2
    rng = np.random.default_rng(80)
    bits = rng.integers(0, 2, 2000)
    data = np.flatnonzero(np.diff(bits)) * 10 + 10
    assert divided(data, 10.0) == 1.0
    assert divided(bounced(data), 10.0) == 1.0
    # as captured, where the reading's view moved the edges: the better of the two
    moved = quarter + np.arange(len(quarter)) % 3 * 3
    assert divided(moved, 10.0) == 1.0
    assert divided(moved, 10.0, bounced(quarter)) < 0.2


def test_bounced_divided_lines_are_no_bus():
    """Lines dividing the sample clock by 7, 11 and 23, and a counter's, each with a bounce at a tenth of its edges,
    were read as an LED string, a UART, SD's CMD (divclk-27, 58, 142 + bounce:0.1): no reading of them is sure."""
    n = 60_000
    caps = [Capture(4e6, n, [Channel(f"D{i}", 0, bounced(np.cumsum(np.tile([k // 2, k - k // 2], n // k))[:-1]))
                             for i, k in enumerate((7, 11, 23))]),
            Capture(2e6, n, [Channel(f"D{k}", 0, bounced(np.arange(8 << k, n, 8 << k, dtype=np.int64), at=k))
                             for k in range(4)])]
    for cap in caps:
        assert sure(cap) == [], [ch.name for ch in cap.channels]


def test_bounced_divided_lines_beside_buses_leave_them():
    """A UART and an I2C bus read as before beside bounced divided lines."""
    rng = np.random.default_rng(80)
    tx, scl, sda = gen.Wave(1), gen.Wave(1), gen.Wave(1)
    end = gen.uart(tx, 20e-6, bytes(rng.integers(0, 256, 60).tolist()), 115200)
    end = max(end, gen.i2c(scl, sda, 20e-6, [{"addr": 0x50, "rw": "write", "bytes": [1, 2, 3, 4]},
                                             {"addr": 0x50, "rw": "read", "bytes": [9, 8, 7]}] * 6, 100e3))
    cap = gen.quantize({"TX": tx, "SCL": scl, "SDA": sda}, 4e6, end + 20e-6, rng)
    n = cap.n_samples
    lines = [Channel(f"Q{i}", 0, bounced(np.arange(k, n, k, dtype=np.int64), at=i)) for i, k in enumerate((10, 20, 40))]
    got = sure(Capture(cap.rate, n, list(cap.channels) + lines))
    assert ("uart", {"data": "TX"}) in got
    assert ("i2c", {"scl": "SCL", "sda": "SDA"}) in got
    assert all(set(r.values()) <= {"TX", "SCL", "SDA"} for _, r in got), got
