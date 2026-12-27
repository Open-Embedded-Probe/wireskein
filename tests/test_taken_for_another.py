"""Lines of one kind that read as another's: a Gray code, a remote's bits of another timing, and an SPI whose select
goes low a good while before a transfer of one byte. Waveforms made here."""
import numpy as np
import pytest

from wireskein import _rust, decode
from wireskein._engine import gen
from wireskein._engine.model import Capture, Channel


def read(cap):
    return decode.export(decode.analyze(cap), cap, "all")["claims"]


@pytest.mark.parametrize("bits", [3, 4, 6, 8])
def test_a_gray_code_is_no_bus(bits):
    """An encoder's position turned to and fro: one line changes at a time."""
    rate, n = 1e6, 2_000_000
    at = np.round((1 - np.cos(np.arange(n) / n * 4 * np.pi)) / 2 * (2 ** bits - 1)).astype(np.int64)
    code = at ^ (at >> 1)
    lines = []
    for k in range(bits):
        v = code >> k & 1
        lines.append(Channel(str(k), int(v[0]), np.flatnonzero(np.diff(v)) + 1))
    told = [c for c in read(Capture(rate, n, lines)) if c["verdict"] in ("confirmed", "likely")]
    assert [(c["protocol"], c["roles"]) for c in told] == []


@pytest.mark.parametrize("seed", range(4))
def test_a_remote_of_other_timings_is_no_uart(seed):
    """A leader, then eight bits and eight more behind a second gap, each a pulse and the time to the next."""
    rng, w, t = np.random.default_rng(seed), gen.Wave(1), 5e-3
    codes = rng.integers(0, 256, 2)
    for _ in range(12):
        w.set(t, 0)
        w.set(t := t + 7.9e-3, 1)
        t += 4.03e-3
        for v in codes:
            for k in range(8):
                w.set(t, 0)
                w.set(t := t + 0.46e-3, 1)
                t += 1.526e-3 if v >> k & 1 else 0.53e-3
            w.set(t, 0)
            w.set(t := t + 0.46e-3, 1)
            t += 4.01e-3
        t += 17e-3
    cap = gen.quantize({"IR": w}, 1e6, t, rng)
    assert [c["protocol"] for c in read(cap) if c["verdict"] in ("confirmed", "likely")] == []


@pytest.mark.parametrize("dc", [False, True])
def test_a_select_low_well_before_its_byte_is_the_select(dc):
    """A program's select, D/C and byte: 8 MHz at 24 MS/s, the clock a third of the time from the select."""
    rng = np.random.default_rng(3)
    cs, clk, mosi, line = gen.Wave(1), gen.Wave(0), gen.Wave(1), gen.Wave(1)
    t, sent = 1e-4, []
    for k in range(120):
        v = int(rng.integers(0, 256))
        cs.set(t, 0)
        line.set(t + 0.4e-6, int(k % 4 > 0))
        at = t + 1.12e-6
        for i in range(8):
            mosi.set(at + i * 125e-9, v >> (7 - i) & 1)
            clk.set(at + (i + 0.5) * 125e-9, 1)
            clk.set(at + (i + 1) * 125e-9, 0)
        sent.append(f"{v:02x}")
        cs.set(at + 3.5e-6, 1)
        t = at + 3.5e-6 + rng.uniform(6.5e-6, 7.5e-6)
    waves = {"CS": cs, "SCLK": clk, "MOSI": mosi} | ({"DC": line} if dc else {})
    cap = gen.quantize(waves, 24e6, t + 1e-4, rng)
    c, = read(cap)
    assert (c["protocol"], c["verdict"]) == ("spi", "confirmed")
    roles = {k: v for k, v in c["roles"].items() if v != "MOSI"}
    assert roles == {"clk": "SCLK", "cs": "CS"} | ({"dc": "DC"} if dc else {})
    assert [x["MOSI"] for x in c["layers"]["transfers"]] == sent


def test_three_bytes_and_a_clock_are_no_load_cell():
    """An SPI at rest high, its clock's first fall missed: 25 pulses in eights, the data low before and high after."""
    clk, mosi, t = gen.Wave(0), gen.Wave(0), 0.4e-6
    for k in range(25):
        clk.set(t, 1)
        mosi.set(t + 0.1e-6, 0xB4B4B4B4 >> (31 - k) & 1)
        clk.set(t := t + (4.8e-6 if k % 8 == 7 else 0.4e-6), 0)
        t += 0.35e-6
    cap = gen.quantize({"CLK": clk, "MOSI": mosi}, 16e6, t + 1e-6, np.random.default_rng(0))
    assert "hx711" not in [c["protocol"] for c in read(cap)]


@pytest.mark.skipif(not _rust.parts(), reason="the Python engine reads no SPI in it")
def test_a_screen_filled_with_one_colour_is_still_the_bus():
    """After the commands, one long transfer to the recording's end: MOSI goes to rest and back between the bytes."""
    cs, clk, mosi, line = gen.Wave(1), gen.Wave(0), gen.Wave(1), gen.Wave(1)
    t = 1e-4

    def byte(v, command=False):
        nonlocal t
        line.set(t, int(not command))
        for i in range(8):
            mosi.set(t + i * 125e-9 + 0.4e-6, v >> (7 - i) & 1)
            clk.set(t + (i + 0.5) * 125e-9 + 0.4e-6, 1)
            clk.set(t + (i + 1) * 125e-9 + 0.4e-6, 0)
        mosi.set(t + 1.45e-6, 1)
        t += 1.9e-6

    sent = [(0x11, []), (0x3A, [0x05]), (0x36, [0xC8]), (0x29, []), (0x2A, [0, 0, 0, 0x7F]), (0x2B, [0, 0, 0, 0x9F])]
    for command, data in sent:
        for v, is_command in [(command, True)] + [(v, False) for v in data]:
            cs.set(t, 0)
            t += 1e-6
            byte(v, is_command)
            cs.set(t + 1e-6, 1)
            t += 6e-6
    cs.set(t, 0)
    t += 1e-6
    byte(0x2C, True)
    for _ in range(6000):
        byte(0x00)
    cap = gen.quantize({"CS": cs, "SCLK": clk, "MOSI": mosi, "DC": line}, 24e6, t, np.random.default_rng(1))
    c, = read(cap)
    assert (c["protocol"], c["roles"]) == ("spi", {"clk": "SCLK", "cs": "CS", "mosi": "MOSI", "dc": "DC"})


def three_lines(hints=None):
    """Bursts of whole bytes on a clock and three lines of data."""
    rng = np.random.default_rng(3)
    w = {n: gen.Wave(0) for n in ("TCK", "TMS", "TDI", "TDO")}
    t = 1e-3
    for _ in range(30):
        for _ in range(8 * int(rng.integers(2, 12))):
            for n in ("TMS", "TDI", "TDO"):
                w[n].set(t, int(rng.integers(0, 2)))
            w["TCK"].set(t + 5e-7, 1)
            w["TCK"].set(t + 1e-6, 0)
            t += 1e-6
        t += 2e-3
    cap = gen.quantize(w, 24e6, t, rng)
    return decode.export(decode.analyze(cap, hints), cap, "all")["claims"]


def test_three_data_lines_and_no_select_are_no_sure_spi():
    """A JTAG too coarsely recorded to be followed looks so, where its adapter clocks it by eights."""
    assert [c["verdict"] for c in three_lines() if c["protocol"] == "spi"] in ([], ["ambiguous"])


def test_three_data_lines_the_hints_name_an_spi():
    pins = {"TCK": "clk", "TMS": "data0", "TDI": "data1", "TDO": "data2"}
    got = three_lines({"pins": {n: {"protocol": "spi", "role": r} for n, r in pins.items()}})
    assert [(c["protocol"], c["verdict"]) for c in got] == [("spi", "confirmed")]
