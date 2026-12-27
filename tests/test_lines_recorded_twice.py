"""One signal recorded at two places - before and after a level shifter, or handed back (JTAG's RTCK) - is one bus read
twice, not two that rival: every such recording came out ambiguous. Waveforms made here."""
from dataclasses import replace

import numpy as np
import pytest

from wireskein import decode, summary
from wireskein._engine import copies, gen, other_lines
from wireskein._engine.model import Channel

W = gen.Wave


def buses():
    rng = np.random.default_rng(3)
    k, o, i, s = W(0), W(0), W(0), W(1)
    end = gen.spi(k, o, i, s, 20e-6, [(rng.bytes(6), rng.bytes(6)) for _ in range(20)], 2e6)
    spi = gen.quantize({"SCK": k, "MOSI": o, "MISO": i, "CS": s}, 24e6, end + 20e-6, rng)
    c, d = W(1), W(1)
    end = gen.i2c(c, d, 20e-6, [{"addr": 0x50, "rw": 0, "bytes": rng.bytes(4)} for _ in range(12)], 400e3)
    i2c = gen.quantize({"SCL": c, "SDA": d}, 24e6, end + 20e-6, rng)
    k, m, i, o = W(0), W(1), W(0), W(0)
    scans = [{"type": "DR", "bits": 32, "tdi": int(rng.integers(2 ** 32)), "tdo": int(rng.integers(2 ** 32))}
             if n % 4 else {"type": "IR", "bits": 4, "tdi": int(rng.integers(16)), "tdo": 1} for n in range(24)]
    end = gen.jtag(k, m, i, o, 20e-6, scans, 1e6)
    jtag = gen.quantize({"TCK": k, "TMS": m, "TDI": i, "TDO": o}, 24e6, end + 20e-6, rng)
    return {"spi": spi, "i2c": i2c, "jtag": jtag}


BUSES = buses()


def twice(cap, names, late):
    more = [replace(cap.channel(n), name=n + "_2", edges=np.asarray(cap.channel(n).edges) + late) for n in names]
    return replace(cap, channels=[*cap.channels, *more])


def claims(cap):
    got = decode.export(decode.analyze(cap), cap, mode="final", depth="frames")["claims"]
    return sorted((c["protocol"], c["verdict"], *sorted(c["roles"].values())) for c in got)


@pytest.mark.parametrize("late", [0, 1, 2])
@pytest.mark.parametrize("bus, clock", [("spi", "SCK"), ("i2c", "SCL"), ("jtag", "TCK")])
def test_a_clock_recorded_twice(bus, clock, late):
    cap = BUSES[bus]
    alone = [(bus, "confirmed", *sorted(c.name for c in cap.channels))]
    assert claims(twice(cap, [clock], late)) == claims(cap) == alone


@pytest.mark.parametrize("bus", BUSES)
def test_both_sides_of_a_level_shifter(bus):
    cap = BUSES[bus]
    names = [c.name for c in cap.channels]
    both = [(bus, "confirmed", *sorted(names)), (bus, "confirmed", *sorted(n + "_2" for n in names))]
    assert claims(twice(cap, names, 1)) == both


def test_a_spi_looped_back_keeps_both_its_data_lines():
    # MOSI wired to MISO, a usual first test: one line twice, both of them the bus's
    cap = BUSES["spi"]
    out = replace(cap.channel("MOSI"), name="MISO")
    looped = replace(cap, channels=[out if c.name == "MISO" else c for c in cap.channels])
    assert claims(looped) == claims(cap)


def test_a_copy_is_told_by_its_changes():
    a = np.array([100 + 10 * i + i % 3 for i in range(40)])
    one = Channel("A", 0, a)
    assert copies.lag(one, Channel("B", 0, a + 2)) == 2
    assert copies.lag(one, Channel("B", 1, a[1:] + 2)) == 2       # its first change before the recording
    assert copies.lag(one, Channel("B", 0, a + 5)) is None        # a line in quadrature
    assert copies.lag(one, Channel("B", 1, a + 2)) is None        # the other line of a pair


def test_the_second_place_is_said_to_be_the_same():
    cap = twice(BUSES["jtag"], ["TCK"], 2)
    ex = decode.export(decode.analyze(cap), cap, mode="final", depth="frames")
    does = other_lines.of(cap, ex["claims"])
    assert does == [{"line": "TCK_2", "does": "same", "with": "TCK", "late_s": 8.33e-8}]
    assert summary.other_lines_text(does, True)[1:] == ["  TCK_2: the same as TCK, 83.3 ns after it"]
