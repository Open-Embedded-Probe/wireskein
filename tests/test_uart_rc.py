"""A radio receiver's frames on a UART (`rc`): SBUS, iBUS and CRSF - the frames made here, the CRC a register's bits."""
import numpy as np
import pytest

from wireskein import decode
from wireskein._engine import gen

STICKS = [1500, 1200, 988, 1700, 2012, 1000, 1000, 1500] * 2


def raw(us):
    return [round((x - 1500) * 1.6) + 992 for x in us]


def packed(ch):
    return sum(x << 11 * k for k, x in enumerate(ch)).to_bytes(22, "little")


def sbus(us, flags=0):
    return b"\x0f" + packed(raw(us)) + bytes([flags, 0])


def ibus(us):
    b = b"\x20\x40" + b"".join(x.to_bytes(2, "little") for x in us[:14])
    return b + (0xFFFF - sum(b)).to_bytes(2, "little")


def crsf(kind, data, to=0xC8):
    c = 0
    for x in bytes([kind]) + data:
        for k in range(7, -1, -1):
            top = c >> 7 & 1
            c = c << 1 & 0xFF
            if top ^ (x >> k & 1):
                c ^= 0xD5
    return bytes([to, len(data) + 2, kind]) + data + bytes([c])


def read(frames, baud, every=7e-3, idle=1, **how):
    w, t = gen.Wave(idle), 300e-6
    for k, f in enumerate(frames):
        gen.uart(w, t + k * every, f, baud, **how)
    cap = gen.quantize({"RX": w}, 8e6, len(frames) * every, np.random.default_rng(1))
    (c,) = [c for c in decode.export(decode.analyze(cap), cap)["claims"] if c["protocol"] == "uart"]
    return c


def moved(k):
    return [x + 3 * k if x < 1900 else x for x in STICKS]


@pytest.mark.parametrize("idle", [0, 1], ids=["inverted", "as a UART"])
def test_sbus(idle):
    c = read([sbus(moved(k), 12 if k == 4 else 0) for k in range(6)], 100e3, idle=idle, parity="even", stop_bits=2)
    assert c["verdict"] == "confirmed" and list(c["result"]) == ["rc"]
    got = c["result"]["rc"]
    assert len(got) == 6 and got[0]["kind"] == "SBUS" and got[1]["channels"] == raw(moved(1))
    assert got[0]["text"] == "SBUS: " + " ".join(map(str, STICKS)) + " us"
    assert got[4]["text"].endswith(" us, a frame lost, failsafe") and got[4]["failsafe"] and got[4]["lost"]
    assert "lost" not in got[3]


def test_ibus():
    c = read([ibus(moved(k)) for k in range(5)], 115200)
    assert c["verdict"] == "confirmed" and list(c["result"]) == ["rc"]
    assert [m["channels"] for m in c["result"]["rc"]] == [moved(k)[:14] for k in range(5)]
    assert c["result"]["rc"][0]["text"] == "iBUS: " + " ".join(map(str, STICKS[:14])) + " us"


def test_crsf():
    said = [crsf(0x16, packed(raw(moved(k)))) for k in range(4)]
    said[2:2] = [crsf(0x14, bytes([60, 0, 99, 0xF7, 0, 4, 2, 70, 98, 8])), crsf(0x21, b"ANGL\0", 0xEA),
                 crsf(0x08, bytes([0, 168, 0, 123, 0, 4, 210, 61])), crsf(0x77, b"\x01\x02")]
    c = read(said, 420e3, 4e-3)
    assert c["verdict"] == "confirmed" and list(c["result"]) == ["rc"]
    got = c["result"]["rc"]
    assert [m["text"] for m in got[2:6]] == [
        "CRSF: link: quality 99 %, -60 dBm, SNR -9 dB", "CRSF: flight mode: ANGL",
        "CRSF: battery: 16.8 V, 12.3 A, 1234 mAh used, 61 % left", "CRSF: type 0x77: 01 02"]
    assert [m["channels"] for m in got if "channels" in m] == [raw(moved(k)) for k in range(4)]


def test_what_is_no_receiver():
    r = np.random.default_rng(5)
    for baud in (100e3, 115200, 420e3):
        assert "rc" not in read([bytes(r.integers(0, 256, 25).tolist()) for _ in range(20)], baud)["result"]
    # frames whose checks fail
    assert "rc" not in read([ibus(moved(k))[:-1] + b"\x01" for k in range(5)], 115200)["result"]
