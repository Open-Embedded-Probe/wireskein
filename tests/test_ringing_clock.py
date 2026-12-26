"""A clock whose edges ring past the threshold: each edge three changes a few samples apart, so evenly that the ringing
could pass for the clock's period."""
import numpy as np
import pytest

from wireskein import _fileformat as fileformat, decode
from wireskein._engine import views as V

RATE = 200_000_000
HALF = 100      # samples: 1 MHz
FRAMES = [[0x9F, 0x00, 0x5A], [0x03, 0x12, 0x34, 0x56, 0xA5, 0x3C, 0x0F], [0x02, 0x40, 0x77, 0x81, 0xE2], [0x05, 0xC3]]


def _spi(path, ring: int) -> None:
    """SPI mode 0, MSB first; each of the clock's edges followed by `ring` samples back and `ring` there again."""
    clk, cs, mosi, level = [], [], [], 0
    t = 2000
    for data in FRAMES:
        cs.append(t)
        t += 150
        for bit in (b >> k & 1 for b in data for k in range(7, -1, -1)):
            if bit != level:
                mosi.append(t)
                level = bit
            for e in (t + HALF, t + 2 * HALF):
                clk += [e, e + ring, e + 2 * ring] if ring else [e]
            t += 2 * HALF
        t += 150
        cs.append(t)
        t += 1200
    lines = []
    for name, initial, edges in (("CLK", 0, clk), ("CS", 1, cs), ("MOSI", 0, mosi)):
        level = np.zeros(t + 2000, np.uint8)
        level[edges] = 1
        level = (np.cumsum(level) + initial) % 2
        lines.append(fileformat.Channel(name, fileformat.pack(level.astype(np.uint8).tobytes()), len(level)))
    fileformat.write(path, RATE, lines)


def test_ringing_is_told_from_a_fast_clock():
    rung = np.concatenate([[k * 100, k * 100 + 4, k * 100 + 8] for k in range(40)])
    bursts = np.concatenate([b * 200 + np.arange(16) * 4 for b in range(40)])
    assert V.ringing(rung, 1, RATE) == 12
    assert V.ringing(rung, 1, 100e6) == 5       # (only as long as an edge rings: 60 ns)
    assert V.ringing_out(rung, 12).tolist() == list(range(0, 4000, 100))
    assert V.ringing(bursts, 1, RATE) == 0      # whole periods: an even number of changes
    assert V.ringing(np.arange(1, 400) * 4, 1, RATE) == 0   # never stops: one run of changes
    assert V.ringing(np.arange(40) * 100, 1, RATE) == 0


@pytest.mark.parametrize("ring", [0, 4])
def test_spi_with_a_ringing_clock(tmp_path, ring):
    _spi(tmp_path / "a.wireskein", ring)
    b = decode.analyze_file(tmp_path / "a.wireskein")["parts"][0]["claims"][0]
    assert b["protocol"] == "spi" and b["roles"] == {"clk": "CLK", "cs": "CS", "mosi": "MOSI"}
    assert b["verdict"] == "confirmed"
    assert [x["MOSI"] for x in b["result"]["transfers"]] == [bytes(f).hex() for f in FRAMES]
    assert [round(g["freq_hz"] / 1e3) for g in b["clock_speeds"]] == [1000]
