"""PS/2 (_engine/ps2.py, the Rust core's ps2.rs): a keyboard's scan codes, 11 clocks a byte with odd parity, the device's
clock at 12.5 kHz in bursts; the host's bytes, and what they all say. Waveforms made here."""
import numpy as np
import pytest

from wireskein import decode
from wireskein._engine import gen


def frame(clk, dat, t, byte, f=12.5e3):
    """One byte device to host: data set while the clock is high, read on its fall; the line idles high."""
    bits = [0] + [(byte >> i) & 1 for i in range(8)] + [1 - (bin(byte).count("1") & 1), 1]
    h = 0.5 / f
    for b in bits:
        dat.set(t, b)
        clk.set(t + 0.5 * h, 0)
        clk.set(t + 1.5 * h, 1)
        t += 2 * h
    dat.set(t, 1)
    return t


def test_scan_codes():
    rng = np.random.default_rng(4)
    codes = []
    for k in rng.integers(1, 0x84, 12).tolist():
        codes += [k, 0xF0, k]                       # make, break
    clk, dat = gen.Wave(1), gen.Wave(1)
    t = 100e-6
    for x in codes:
        t = frame(clk, dat, t, x) + float(rng.uniform(0.5e-3, 3e-3))
    cap = gen.quantize({"CLK": clk, "DATA": dat}, 1e6, t + 1e-3, rng)
    ex = decode.export(decode.analyze(cap), cap)
    (c,) = [c for c in ex["claims"] if c["verdict"] in ("confirmed", "likely")]
    assert c["protocol"] == "ps2" and c["roles"] == {"clk": "CLK", "data": "DATA"}
    assert [f["data"] for f in c["result"]["frames"]] == codes


def test_a_few_scan_codes_beat_the_unknown_reading():
    """Nine bytes (three keys): the same lines read as an unknown clocked bus of 11-bit frames scored a little above
    PS/2, whose start, parity and stop hold in every frame (2026-11-21, synth-protocols-277)."""
    rng = np.random.default_rng(9)
    codes = []
    for k in rng.integers(1, 0x84, 3).tolist():
        codes += [k, 0xF0, k]
    clk, dat = gen.Wave(1), gen.Wave(1)
    f = float(rng.uniform(10e3, 16.7e3))
    t = gen.ps2(clk, dat, 100e-6, bytes(codes), freq=f, gaps=[float(x) for x in rng.uniform(0.3e-3, 5e-3, 9)])
    cap = gen.quantize({"CLK": clk, "DATA": dat}, 1e6, t + 1e-3, rng, jitter_s=0.1e-6)
    ex = decode.export(decode.analyze(cap), cap)
    (c,) = ex["claims"]
    assert c["protocol"] == "ps2" and [f["data"] for f in c["result"]["frames"]] == codes


def said(sent, wait=0.6e-3, held=False, at_once=None):
    """What is read of a port's bytes: `sent` a number from the device, (number,) from the host. held: the host holds
    the clock low after each of the device's, as many do; at_once: for 500 us, this long after its last clock's low."""
    clk, dat, t = gen.Wave(1), gen.Wave(1), 1e-3
    for x in sent:
        if isinstance(x, tuple):
            t = gen.ps2_host(clk, dat, t, x[0], wait=wait)
            continue
        t = gen.ps2(clk, dat, t, bytes([x]), gaps=[0.2e-3])
        if held:
            clk.set(t, 0)
            clk.set(t + 100e-6, 1)
        if at_once is not None:
            clk.set(clk.times[-1] + at_once, 0)
            clk.set(clk.times[-1] + 500e-6, 1)
        t += 0.8e-3
    cap = gen.quantize({"CLK": clk, "DATA": dat}, 2e6, t + 1e-3, np.random.default_rng(1))
    (c,) = decode.export(decode.analyze(cap), cap)["claims"]
    assert c["protocol"] == "ps2" and c["verdict"] == "confirmed"
    f = c["result"]["frames"]
    assert all(x["ok"] for x in f)
    assert [(x["data"],) if x.get("host") else x["data"] for x in f] == sent
    return [x["text"] for x in f if "text" in x]


@pytest.mark.parametrize("how", [{}, {"held": True}, {"at_once": 0.7e-6}, {"wait": 60e-6}, {"wait": 5e-3}])
def test_a_keyboard_and_the_host_s_bytes(how):
    """Caps Lock pressed and its LED set by the host, whose bytes are read at the clock's rises."""
    assert said([0x1C, 0xF0, 0x1C, 0x58, (0xED,), 0xFA, (0x04,), 0xFA, 0xF0, 0x58, 0xE0, 0x75, 0xE0, 0xF0, 0x75],
                **how) == ["A", "A released", "Caps Lock", "set LEDs", "ACK", "LEDs: Caps", "ACK",
                           "Caps Lock released", "Up", "Up released"]


def test_a_mouse():
    assert said([(0xFF,), 0xFA, 0xAA, 0x00, (0xF3,), 0xFA, (100,), 0xFA, (0xF4,), 0xFA,
                 0x09, 0x05, 0x02, 0x18, 0xFB, 0x00, 0x28, 0x00, 0xF0]) == [
        "reset", "ACK", "self-test passed", "mouse", "set rate", "ACK", "rate 100", "ACK", "enable", "ACK",
        "left, x +5, y +2", "x -5", "y -16"]
    # a wheel's four bytes, no command seen
    assert said([0x08, 0x01, 0x02, 0x00, 0x08, 0x00, 0x00, 0xFF, 0x0C, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x01]) == [
        "x +1, y +2", "wheel -1", "middle", "wheel +1"]
