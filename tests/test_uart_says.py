"""A board that says the same short thing again and again: its rises are at a few distances only, clock-like by that,
yet every character frames and every change is on the bit grid. Read as sure as a long text, and no DMX512 (a UART of
another rate read at 250 kbaud, its idle a break of the other level). Waveforms made here."""
import numpy as np
import pytest

from wireskein import decode
from wireskein._engine import gen

RATE = 1e7


def _claims(text, baud, times=20):
    w = gen.Wave(1)
    t = 1e-3
    for _ in range(times):
        t = gen.uart(w, t, text, baud) + 5e-3
    cap = gen.quantize({"TX": w}, RATE, t, np.random.default_rng(0))
    return decode.export(decode.analyze(cap), cap, mode="final", depth="frames")["claims"]


@pytest.mark.parametrize("text", [b"READY\r\n", b"AT\r\n", b"PASS\r\n", b"OK\r\n", b"ok 42\r\n"])
@pytest.mark.parametrize("baud", [9600, 115200])
def test_a_short_text_again_and_again_is_confirmed(text, baud):
    cl = _claims(text, baud)
    assert [(c["protocol"], c["verdict"]) for c in cl] == [("uart", "confirmed")], cl
    assert abs(cl[0]["params"]["baud"] / baud - 1) < 0.01
