"""I3C at its first speed (the Rust core's i3c.rs): commands, an address given, transfers. Waveforms made here."""
import json

import numpy as np
import pytest

from wireskein import _engines
from wireskein._engine import gen

pytestmark = pytest.mark.skipif(not _engines._rust.built(), reason="the Rust core's alone")


class Bus:
    def __init__(self, f):
        self.c, self.d, self.t, self.q = gen.Wave(1), gen.Wave(1), 1e-5, 1 / f / 4

    def bit(self, b):
        self.d.set(self.t, b)
        self.c.set(self.t + self.q, 1)
        self.c.set(self.t + 3 * self.q, 0)
        self.t += 4 * self.q

    def start(self, again=False):
        if again:
            self.d.set(self.t, 1)
            self.c.set(self.t + self.q, 1)
            self.t += 2 * self.q
        self.d.set(self.t, 0)
        self.c.set(self.t + self.q, 0)
        self.t += 2 * self.q

    def stop(self):
        self.d.set(self.t, 0)
        self.c.set(self.t + self.q, 1)
        self.d.set(self.t + 2 * self.q, 1)
        self.t += 1e-6

    def byte(self, v, ninth):
        for k in range(7, -1, -1):
            self.bit(v >> k & 1)
        self.bit(ninth)

    def write(self, v):
        self.byte(v, 1 ^ v.bit_count() & 1)


def test_a_sensor_read():
    b = Bus(12.5e6)
    b.start()
    b.byte(0xFC, 0)
    b.write(0x06)
    b.stop()
    for k in range(12):
        b.start()
        b.byte(0xFC, 0)
        b.start(again=True)
        b.byte(0x10, 0)
        b.write(0x0F + k)
        b.start(again=True)
        b.byte(0x11, 0)
        b.byte(0x6C, 1)
        b.byte(k, 0)
        b.stop()
    cap = gen.quantize({"SCL": b.c, "SDA": b.d}, 100e6, b.t + 1e-5, np.random.default_rng(2))
    from wireskein import _core
    lines = [(c.name, int(c.initial), np.ascontiguousarray(c.edges, dtype=np.int64)) for c in cap.channels]
    (c,) = json.loads(_core.analyze(float(cap.rate), int(cap.n_samples), lines, "null", upper=True))
    assert (c["protocol"], c["verdict"], c["roles"]) == ("i3c", "confirmed", {"scl": "SCL", "sda": "SDA"})
    rows = c["layers"]["frames"]
    assert [r["text"] for r in rows[:3]] == ["all: RSTDAA", "0x08 write: 0f", "0x08 read: 6c 00"]
    assert len(rows) == 25 and all(r["ok"] for r in rows)
