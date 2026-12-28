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


def test_a_counter_alone_is_told_before_any_bus_is_looked_for():
    """One changing line beside it, or a line left out: the first is looked at as ever, the second is a counter still
    (`halved`; ten milliseconds of demo:counter took over a minute)."""
    from wireskein._engine.halved import one_counter, upper_bits
    bits = tuple(range(12))
    n = 5000

    def of(lines, number):
        v = number(np.arange(n, dtype=np.int64))
        level = [(v >> k) & 1 for k in lines]
        return [Channel(f"D{k}", int(x[0]), np.flatnonzero(np.diff(x)) + 1) for k, x in zip(lines, level)]

    for start in (0, 1, 777, 65_000):
        assert one_counter(of(bits, lambda t: t + start)), start
        assert one_counter(of((7, 0, 1, 3, 9, 4), lambda t: t + start)), start
        assert one_counter(of(bits, lambda t: 200_000 - t - start)), start
    assert one_counter(of((0, 1, 2), lambda t: t))
    assert not one_counter(of((0, 1), lambda t: t))
    assert not one_counter(of((0, 2, 7), lambda t: t))      # as an I2S's clocks
    assert not one_counter(of(bits[:5], lambda t: t ^ t >> 1))
    assert not one_counter(of(bits[:4], lambda t: t % 10))
    assert not one_counter(of(bits[:4], lambda t: t // 40 * 16 + np.minimum(t % 40, 16)))
    beside = [*of(bits[:5], lambda t: t), Channel("RX", 1, np.array([1001, 1010, 1022]))]
    assert not one_counter(beside)
    assert upper_bits(beside) == ["D1", "D2", "D3", "D4"]
    clock = np.concatenate([100 * k + 10 + 2 * np.arange(32) for k in range(n // 100)])
    assert upper_bits([*of(bits[:4], lambda t: t // 100), Channel("CLK", 0, clock)]) == []     # a display's rows
    assert upper_bits(of((0, 2, 7, 8), lambda t: t)) == []


def test_a_uart_beside_a_fast_counter_is_read():
    w = gen.Wave(1)
    t = 50e-6
    for _ in range(4):
        t = gen.uart(w, t, b"ok 12.5\r\n", 921600) + 50e-6
    cap = gen.quantize({"TX": w}, 20e6, t, np.random.default_rng(3))
    n = cap.n_samples
    cap = Capture(cap.rate, n, [*cap.channels, *(Channel(f"D{k}", 0, np.arange(2 << k, n, 2 << k, dtype=np.int64))
                                                 for k in range(6))])
    ex = decode.export(decode.analyze(cap), cap, mode="final")
    assert [(c["protocol"], c["roles"]) for c in ex["claims"]] == [("uart", {"data": "TX"})]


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
    assert got[("uart", ("D7",))]["result"]["lines"][0] == "ok 42"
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


def rung(edges: np.ndarray, rng, share: float = 0.1) -> np.ndarray:
    """At a share of the edges, a pulse back to the old level 1-3 ticks wide within 4 ticks after the edge (and a
    second one at half of those): a slow or ringing edge (the bench's bounce noise, bench/wsbench/data.py)."""
    e = np.asarray(edges, np.int64)
    sel = e[rng.random(len(e)) < share]
    extra = []
    for keep in (1.0, 0.5):
        s = sel[rng.random(len(sel)) < keep]
        a = s + rng.integers(1, 5, len(s))
        extra += [a, a + rng.integers(1, 4, len(s))]
    u, c = np.unique(np.concatenate([e] + extra), return_counts=True)
    return u[c % 2 == 1]


def test_a_rung_square_wave_is_no_led_string():
    """A clock of 1 us at 8 MS/s (4 ticks high, 4 low) with bounces at a tenth of its edges read as an LED string of
    1s with a tenth of 0s, likely (divclk-87 + bounce:0.1, rust plan notes §81): the 0s are pieces of highs the
    bounces split, their periods a part of the bit; of the bits that keep the pace, nearly none is a 0."""
    n = 50_000
    for seed in range(3):
        cap = Capture(8e6, n, [Channel("D0", 0, rung(np.arange(4, n, 4, dtype=np.int64), np.random.default_rng(seed)))])
        assert sure(cap) == [], seed


def test_a_select_of_one_window_alone_tells_little():
    """A slow clock divided, one of its highs holding all of an SPI bus's transfers, was read as the bus's CS, confirmed
    (divclk-14 + xtalk:0.3, Python's engine; rust plan notes §81): a select's windows framing the traffic in one alone
    weigh SINGLE_WINDOW, up to whole where it is snug round the clock at both ends (typed.frames_select's `lone`, the
    term `single_window` of spi.toml; the Rust core's spi single_window)."""
    from types import SimpleNamespace

    from wireskein._engine import typed
    t = np.concatenate([np.arange(10_000, 11_000, 10), np.arange(13_000, 14_000, 10)]).astype(np.int64)
    sv = SimpleNamespace(clocks={"CLK": SimpleNamespace(period=10.0)})

    def lone(select_edges):
        cap = Capture(1e6, 40_000, [Channel("CS", 0, np.asarray(select_edges, np.int64))])
        sb = SimpleNamespace(select="CS", clock="CLK", t=t)
        return typed.frames_select(cap, sv, sb).lone
    assert lone([1_000, 30_000, 35_000, 38_000]) == typed.SINGLE_WINDOW        # a clock divided round it all
    assert lone([9_990, 14_000, 35_000, 38_000]) == 1.0                         # a lone selection, snug
    assert lone([9_990, 11_000, 12_990, 14_000]) is None                         # a selection a transfer


def test_a_frame_of_more_slots_than_tdm_has_is_no_usual_one():
    """A clock divided, 1000 sampling edges a period, half of it active, read as a TDM frame sync of 125 slots of 8
    bits beside the real one, confirmed (divclk-29 + xtalk:0.3, the Rust core; rust plan notes §81): a frame holds
    TDM_SLOTS_MAX slots at most for a usual frame sync (i2s.read_tdm's usual_fs; the Rust core's read_tdm)."""
    from wireskein._engine import i2s
    for period, usual in ((1000, False), (256, True)):
        k = np.arange(period * 6)
        sd = ((k * 7 + k // 5) % 3 == 0).astype(np.uint8)
        fs = (k % period < period // 2).astype(np.uint8)
        frames, m, params = i2s.read_tdm(k.astype(np.int64), fs, sd, np.flatnonzero(np.diff(fs)) + 1)
        assert m["usual_fs"] is usual, (period, params)
