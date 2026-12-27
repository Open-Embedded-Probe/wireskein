"""A recording begun and ended in the middle of what is sent: the piece cut at each end is no error of the line's, and
the reading as sure as without it. Waveforms made here (gen), each cut at places all over its first and last quarter."""
from dataclasses import replace

import numpy as np
import pytest

from wireskein import _engines, decode
from wireskein._engine import gen

pytestmark = pytest.mark.skipif(not _engines._rust.built(), reason="the Rust core's alone")


@pytest.fixture(autouse=True)
def the_core(monkeypatch):
    monkeypatch.delenv("WIRESKEIN_RUST", raising=False)


def cut(cap, a, b):
    """The part from tick a to tick b."""
    out = []
    for ch in cap.channels:
        e = np.asarray(ch.edges, np.int64)
        initial = int(ch.initial ^ (int(np.sum(e <= a)) & 1))
        out.append(replace(ch, initial=initial, edges=e[(e > a) & (e < b)] - a))
    return replace(cap, n_samples=b - a, channels=out)


def dali(rng):
    w = gen.Wave(1)
    f = [(int(rng.integers(0, 65536)) & 0xFEFF, 16, 12e-3) for _ in range(8)]
    return {"D": w}, gen.dali(w, 5e-3, f), 100e3


def dcc(rng):
    w = gen.Wave(0)
    return {"D": w}, gen.dcc(w, 1e-3, [[int(rng.integers(1, 127)), int(rng.integers(0, 256))] for _ in range(10)]), 1e6


def cec(rng):
    w = gen.Wave(1)
    msgs = [[0x40, 0x83, int(rng.integers(0, 256)), int(rng.integers(0, 256))] for _ in range(6)]
    return {"D": w}, gen.cec(w, 5e-3, msgs), 100e3


def ps2(rng):
    c, d = gen.Wave(1), gen.Wave(1)
    data = bytes(int(x) for x in rng.integers(1, 0x84, 16))
    return {"C": c, "D": d}, gen.ps2(c, d, 1e-3, data, gaps=[0.4e-3] * len(data)), 1e6


def usb_pd(rng):
    w = gen.Wave(0)
    msgs = [(0x1161 | i % 8 << 9, [int(rng.integers(0, 2 ** 32))]) for i in range(8)]
    return {"D": w}, gen.usb_pd(w, 100e-6, msgs), 12e6


def wiegand(rng):
    a, b = gen.Wave(1), gen.Wave(1)
    cards = [gen.wiegand26(int(rng.integers(0, 256)), int(rng.integers(0, 65536))) for _ in range(6)]
    return {"A": a, "B": b}, gen.wiegand(a, b, 5e-3, cards), 1e6


def jtag(rng):
    w = {k: gen.Wave(0) for k in ("TCK", "TMS", "TDI", "TDO")}
    scans = []
    for _ in range(14):
        scans.append({"type": "IR", "bits": 5, "tdi": int(rng.integers(0, 32)),
                      "tdo": int(rng.integers(0, 8)) << 2 | 1})
        scans.append({"type": "DR", "bits": 32, "tdi": int(rng.integers(0, 2 ** 32)),
                      "tdo": int(rng.integers(0, 2 ** 32))})
    return w, gen.jtag(w["TCK"], w["TMS"], w["TDI"], w["TDO"], 10e-6, scans, 1e6), 10e6


def cjtag(rng):
    """Two lines (IEEE 1149.7): its activation is before the cut."""
    c, d = gen.Wave(1), gen.Wave(1)
    scans = []
    for _ in range(16):
        scans.append({"type": "IR", "bits": 5, "tdi": int(rng.integers(0, 32)),
                      "tdo": int(rng.integers(0, 8)) << 2 | 1})
        scans.append({"type": "DR", "bits": 32, "tdi": int(rng.integers(0, 2 ** 32)),
                      "tdo": int(rng.integers(0, 2 ** 32))})
    return {"C": c, "D": d}, gen.cjtag(c, d, 10e-6, scans), 20e6


def mdio(rng):
    c, d = gen.Wave(0), gen.Wave(1)
    frames = [{"clause": 22, "op": 1 + i % 2, "phy": 1, "reg": i, "data": int(rng.integers(0, 65536))}
              for i in range(12)]
    return {"C": c, "D": d}, gen.mdio(c, d, 10e-6, frames, 2.5e6), 25e6


def can(rng):
    w = gen.Wave(1)
    frames = [{"id": int(rng.integers(0, 2048)), "ext": False, "data": bytes(int(x) for x in rng.integers(0, 256, 8)),
               "ack": True} for _ in range(8)]
    return {"D": w}, gen.can(w, 100e-6, frames, 500e3), 10e6


def usb(rng):
    p, m = gen.Wave(1), gen.Wave(0)
    packets = []
    for i in range(6):
        packets += [{"pid": "IN", "addr": 5, "endp": 1},
                    {"pid": "DATA1" if i % 2 else "DATA0", "data": [int(x) for x in rng.integers(0, 256, 8)]},
                    {"pid": "ACK"}]
    return {"P": p, "M": m}, gen.usb(p, m, 5e-6, packets), 96e6


def sent(rng):
    w = gen.Wave(1)
    return {"D": w}, gen.sent(w, 1e-3, [[int(x) for x in rng.integers(0, 16, 6)] for _ in range(24)]), 5e6


def j1850(rng):
    w = gen.Wave(0)
    frames = [bytes(int(x) for x in rng.integers(0, 256, 6)) for _ in range(8)]
    return {"D": w}, gen.j1850(w, 1e-3, frames), 1e6


def uart(rng):
    """Characters one after another now and then, and gaps between."""
    w, t = gen.Wave(1), 1e-3
    for _ in range(8):
        t = gen.uart(w, t, bytes(int(x) for x in rng.integers(0, 256, 12)), 115200) + float(rng.uniform(0.1e-3, 0.4e-3))
    return {"D": w}, t, 2e6


def i2c(rng):
    c, d = gen.Wave(1), gen.Wave(1)
    said = [{"addr": 0x3C, "rw": "write", "bytes": [int(x) for x in rng.integers(0, 256, 4)]} for _ in range(12)]
    return {"C": c, "D": d}, gen.i2c(c, d, 20e-6, said, 400e3), 10e6


def spi(rng):
    w = {k: gen.Wave(k == "S") for k in ("C", "O", "I", "S")}
    frames = [(bytes(int(x) for x in rng.integers(0, 256, 4)), bytes(int(x) for x in rng.integers(0, 256, 4)))
              for _ in range(12)]
    return w, gen.spi(w["C"], w["O"], w["I"], w["S"], 10e-6, frames, 1e6), 20e6


def swd(rng):
    c, d = gen.Wave(0), gen.Wave(1)
    said = [{"apndp": i % 2, "rnw": 1, "a": i % 4, "ack": 1, "data": int(rng.integers(0, 2 ** 32))} for i in range(16)]
    return {"C": c, "D": d}, gen.swd(c, d, 10e-6, said, 1e6), 20e6


def i2s(rng):
    b, s, d = gen.Wave(0), gen.Wave(0), gen.Wave(0)
    at = rng.integers(-9000, 9000, 2)
    said = []
    for _ in range(64):
        at = at + rng.integers(-600, 600, 2)
        said.append((int(at[0]), int(at[1])))
    return {"B": b, "W": s, "D": d}, gen.i2s(b, s, d, 10e-6, said, 48e3), 50e6


def onewire(rng):
    w, t = gen.Wave(1), 1e-3
    for _ in range(8):
        t = gen.onewire(w, t, bytes([0xCC, 0xBE]) + bytes(int(x) for x in rng.integers(0, 256, 4))) + 1e-3
    return {"D": w}, t, 1e6


def spdif(rng):
    w = gen.Wave(0)
    return {"D": w}, gen.spdif(w, 10e-6, [(int(x), int(y)) for x, y in rng.integers(0, 2 ** 20, (200, 2))]), 50e6


def lin(rng):
    w = gen.Wave(1)
    frames = [(int(rng.integers(0, 60)), bytes(int(x) for x in rng.integers(0, 256, 4))) for _ in range(8)]
    return {"D": w}, gen.lin(w, 1e-3, frames), 1e6


NAMES = {"cjtag": "jtag"}
BUSES = [uart, i2c, spi, swd, i2s, onewire, spdif, lin, dali, dcc, cec, ps2, usb_pd, wiegand, jtag, cjtag, mdio, can, usb,
         sent, j1850]


@pytest.mark.parametrize("bus", BUSES, ids=lambda b: b.__name__)
def test_what_the_ends_cut_is_no_error(bus):
    rng = np.random.default_rng(17)
    waves, end, rate = bus(rng)
    cap = gen.quantize(waves, rate, end, rng)
    for _ in range(12):
        a = int(rng.uniform(0.02, 0.25) * cap.n_samples)
        b = int(rng.uniform(0.75, 0.98) * cap.n_samples)
        part = cut(cap, a, b)
        claims = decode.export(decode.analyze(part), part)["claims"]
        got = [(c["protocol"], c["verdict"], round(c["score"], 3)) for c in claims if c["verdict"] != "ambiguous"]
        assert [g[:2] for g in got] == [(NAMES.get(bus.__name__, bus.__name__), "confirmed")], (a, b, got)


def once():
    """What is sent once, alone in its recording."""
    w = gen.Wave(1)
    yield "cec", {"D": w}, gen.cec(w, 5e-3, [[0x40, 0x83, 0x10, 0x00]]) + 5e-3, 100e3
    w = gen.Wave(0)
    yield "usb_pd", {"D": w}, gen.usb_pd(w, 100e-6, [(0x1161, [0x2601912C])]) + 1e-4, 12e6
    a, b = gen.Wave(1), gen.Wave(1)
    yield "wiegand", {"A": a, "B": b}, gen.wiegand(a, b, 5e-3, [gen.wiegand26(12, 3456)]) + 5e-3, 1e6
    w = gen.Wave(1)
    frame = {"id": 0x123, "ext": False, "data": b"\1\2\3\4", "ack": True}
    yield "can", {"D": w}, gen.can(w, 1e-4, [frame], 5e5) + 1e-4, 1e7
    w = gen.Wave(0)
    yield "j1850", {"D": w}, gen.j1850(w, 1e-3, [bytes([0x68, 0x6A, 0xF1, 1, 0])]) + 1e-3, 1e6
    c, d = gen.Wave(0), gen.Wave(1)
    frame = {"clause": 22, "op": 2, "phy": 1, "reg": 2, "data": 0x22}
    yield "mdio", {"C": c, "D": d}, gen.mdio(c, d, 1e-5, [frame], 2.5e6) + 1e-5, 25e6
    w = gen.Wave(1)
    yield "lin", {"D": w}, gen.lin(w, 1e-3, [(0x12, bytes([1, 2, 3, 4]))]) + 1e-3, 1e6


@pytest.mark.parametrize("bus,waves,end,rate", list(once()), ids=lambda x: x if isinstance(x, str) else "")
def test_one_alone_is_read(bus, waves, end, rate):
    cap = gen.quantize(waves, rate, end, np.random.default_rng(5))
    claims = decode.export(decode.analyze(cap), cap)["claims"]
    assert [c["protocol"] for c in claims if c["verdict"] in ("confirmed", "likely")] == [bus]


def test_a_few_characters_caught_close_are_no_cut_line():
    """A bit of rest before a UART's characters and not two after them, its longest run low: it rests high all the same."""
    w = gen.Wave(1)
    end = gen.uart(w, 1 / 4800, b"\x10\x20\x30\x40\x10\x08", 4800)
    cap = gen.quantize({"TX": w}, 2e6, end + 0.7 / 4800, np.random.default_rng(1))
    claims = decode.export(decode.analyze(cap), cap)["claims"]
    assert [(c["protocol"], c["params"]["idle"]) for c in claims if c["verdict"] != "ambiguous"] == [("uart", 1)]


def test_a_remote_control_s_zeros_are_no_lin():
    """A code's zeros read as a 0x55 at some 1700 baud after a long low, its bytes and their complements as a checksum
    now and then: a remote control's (its receiver's lows 40 us long), as sure as any other."""
    for cmd in (3, 28, 31, 44, 224, 231, 255):
        w = gen.Wave(1)
        end = gen.nec(w, 1e-3, [{"addr": 0, "cmd": cmd}, {"repeat": True}], carrier_hz=None)
        cap = gen.quantize({"IR": w}, 1e6, end + 5e-3, np.random.default_rng(1))
        (ch,) = cap.channels
        edges = np.array(ch.edges, np.int64)
        edges[1::2] += 40
        cap = replace(cap, channels=[replace(ch, edges=edges)])
        claims = decode.export(decode.analyze(cap), cap)["claims"]
        assert [(c["protocol"], c["verdict"]) for c in claims] == [("ir_nec", "confirmed")], cmd
