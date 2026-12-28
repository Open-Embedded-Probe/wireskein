"""LIN as cars' and appliances' buses have it: both checksums, headers that no slave answers. Waveforms made here."""
import importlib.util

import numpy as np
import pytest

from wireskein import _engines, decode
from wireskein._engine import gen


def frames(sent, classic=False, baud=19200.0):
    """What is read of a master's headers and the answers to them (None: nobody's)."""
    w, t, bit = gen.Wave(1), 1e-3, 1 / baud
    for ident, data in sent:
        w.set(t, 0)
        w.set(t + 13 * bit, 1)
        pid = gen.lin_pid(ident)
        t = gen.uart(w, t + 14 * bit, bytes([0x55, pid]), baud)
        if data is not None:
            check = gen.lin_checksum(data, None if classic or ident >= 0x3C else pid)
            t = gen.uart(w, t + 0.4e-3, data + bytes([check]), baud)
        t += 5e-3
    cap = gen.quantize({"LIN": w}, 1e6, t, np.random.default_rng(1))
    (c,) = decode.export(decode.analyze(cap), cap)["claims"]
    assert (c["protocol"], c["verdict"]) == ("lin", "confirmed")
    f = c["result"]["frames"]
    assert all(x["ok"] for x in f)
    assert [(x["id"], None if x.get("answered") is False else bytes.fromhex(x["data"])) for x in f] == sent
    return [x.get("checksum") for x in f]


DATA = bytes([1, 2, 3, 4])


@pytest.mark.parametrize("baud", [9600.0, 19200.0])
def test_both_checksums(baud):
    sent = [(0x10, DATA), (0x11, DATA[:2]), (0x3C, b"\0" + b"\xff" * 7)]
    assert frames(sent, baud=baud) == [None] * 3
    assert frames(sent, classic=True, baud=baud) == ["classic", "classic", None]


def test_headers_nobody_answers():
    frames([(0x10, DATA), (0x11, None), (0x12, DATA), (0x13, None)])
    # a master alone on its line
    frames([(0x10 + k, None) for k in range(4)])


def test_a_line_that_repeats_itself_is_no_lin():
    """One header over and over, nobody answering, is one header's evidence: a display's data line does so."""
    w, bit, t = gen.Wave(1), 1 / 9600, 1e-3
    for _ in range(15):
        w.set(t, 0)
        w.set(t + 13 * bit, 1)
        t = gen.uart(w, t + 14 * bit, bytes([0x55, gen.lin_pid(0x35)]), 9600.0) + 5e-3
    cap = gen.quantize({"D7": w}, 1e6, t, np.random.default_rng(1))
    assert all(c["verdict"] != "confirmed" for c in decode.export(decode.analyze(cap), cap)["claims"])


@pytest.mark.skipif(importlib.util.find_spec("wireskein._core") is None, reason="the Rust core reads a frame alone")
@pytest.mark.parametrize("sent, baud", [((0x21, b"\x10\x20"), 19200.0), ((0x12, b"\x55\x7f"), 9600.0),
                                        ((0x30, bytes(range(1, 9))), 19200.0), ((0x05, b"\x00"), 10417.0)])
def test_a_frame_alone(monkeypatch, sent, baud):
    """Too few characters to tell the rate by: the frame's own sync byte gives it."""
    monkeypatch.delenv("WIRESKEIN_RUST", raising=False)
    monkeypatch.setenv(_engines.ENGINE_ENV, "rust")
    w = gen.Wave(1)
    t = gen.lin(w, 1e-3, [sent], baud)
    cap = gen.quantize({"LIN": w}, 1e6, t + 1e-3, np.random.default_rng(1))
    (c,) = decode.export(decode.analyze(cap), cap)["claims"]
    assert (c["protocol"], c["verdict"]) == ("lin", "likely")
    assert [(x["id"], bytes.fromhex(x["data"])) for x in c["result"]["frames"]] == [sent]


def test_a_manchester_code_is_no_lin():
    """A long low, then a code's lead-in of ones: a break and a sync byte, and no more of LIN."""
    rng = np.random.default_rng(3)
    for _ in range(6):
        w, t, half = gen.Wave(1), 2e-3, 250e-6
        for _ in range(2):
            w.set(t, 0)
            t += 13 * half
            for bit in [1] * 16 + rng.integers(0, 2, 32).tolist():
                w.set(t, bit)
                w.set(t + half, 1 - bit)
                t += 2 * half
            w.set(t, 1)
            t += 30e-3
        cap = gen.quantize({"L0": w}, 1e6, t, np.random.default_rng(1))
        assert all(c["protocol"] != "lin" for c in decode.export(decode.analyze(cap), cap)["claims"])
