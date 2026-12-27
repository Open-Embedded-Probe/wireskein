"""A Nintendo 64's and a GameCube's controllers (the Rust core's joybus.rs). Waveforms made here."""
import json

import numpy as np
import pytest

from wireskein import _engines
from wireskein._engine import gen

pytestmark = pytest.mark.skipif(not _engines._rust.built(), reason="the Rust core's alone")


def claims(exchanges, rate=12e6, bit=4e-6):
    from wireskein import _core
    line, t = gen.Wave(1), 1e-3
    for said in exchanges:
        for b, stop in zip(said, (1e-6, 2e-6)):
            for k in range(8 * len(b)):
                line.set(t, 0)
                line.set(t + (bit / 4 if b[k // 8] >> (7 - k % 8) & 1 else 3 * bit / 4), 1)
                t += bit
            line.set(t, 0)
            line.set(t + stop, 1)
            t += stop + 3e-6
        t += 5e-3
    cap = gen.quantize({"DATA": line}, rate, t, np.random.default_rng(2))
    lines = [(c.name, int(c.initial), np.ascontiguousarray(c.edges, dtype=np.int64)) for c in cap.channels]
    return json.loads(_core.analyze(float(cap.rate), int(cap.n_samples), lines, "null", upper=True))


def test_what_is_pressed():
    pad = [(b"\x00", bytes([5, 0, 2]))] + [(b"\x01", bytes([0x80 >> k, 0, k, 256 - 3 * k - 1])) for k in range(8)]
    for rate in (4e6, 12e6):
        (c,) = claims(pad, rate)
        assert (c["protocol"], c["verdict"], c["roles"]) == ("joybus", "confirmed", {"data": "DATA"})
        texts = [f["text"] for f in c["layers"]["frames"]]
        assert texts[:3] == ["a Nintendo 64 controller", "A, stick 0, -1", "B, stick 1, -4"]
    (c,) = claims([(b"\x40\x03\x00", bytes([1, 0x88, 130, 128, 128, 120, 0, 0]))] * 5, bit=5e-6)
    assert c["params"]["console"] == "gamecube"
    assert c["layers"]["frames"][0]["text"] == "A + up, stick 2, 0, C stick 0, -8"


def test_nobody_answers():
    assert not [c for c in claims([(b"\x01",)] * 12) if c["protocol"] == "joybus"]
