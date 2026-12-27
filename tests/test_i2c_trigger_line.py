"""An I2C bus beside a line that marks the exchange (a trigger's, a busy pin): never an SPI with that line as its select,
however many clocks it is around. Waveforms made here."""
import numpy as np
import pytest

from wireskein import decode
from wireskein._engine import gen


def read(extra: int, falls: bool):
    """Two transactions, 9 clocks a byte: with `extra` bytes more, their clocks and the STOPs' are whole eights once in
    eight."""
    scl, sda, mark = gen.Wave(1), gen.Wave(1), gen.Wave(int(falls))
    t = 1e-3
    mark.set(t - 2e-5, int(not falls))
    for payload in (bytes([0xE7, 0x5A]), bytes(range(1, 2 + extra))):
        t = gen.i2c(scl, sda, t, [{"addr": 0x40, "rw": "write", "bytes": payload}], 100e3) + 2e-4
    mark.set(t, int(falls))
    cap = gen.quantize({"TRIG": mark, "SCL": scl, "SDA": sda}, 8e6, t + 1e-3, np.random.default_rng(extra))
    return [(c["protocol"], c["verdict"], c["roles"]) for c in decode.export(decode.analyze(cap), cap, "all")["claims"]]


@pytest.mark.parametrize("falls", [True, False])
def test_a_line_that_marks_the_exchange_is_no_select(falls):
    for extra in range(8):
        assert read(extra, falls) == [("i2c", "confirmed", {"scl": "SCL", "sda": "SDA"})], extra
