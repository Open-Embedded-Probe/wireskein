"""I2C as public recordings show it: SDA set up under a sample before SCL rises, both changing in one sample; and one
byte read again and again, SDA as even as a clock divided."""

import importlib.util
import os

import numpy as np
import pytest

from wireskein import _engines, _rust, decode
from wireskein._engine.model import Capture, Channel

HAS_CORE = importlib.util.find_spec("wireskein._core") is not None
ENGINES = [{}, {_engines.ENGINE_ENV: "rust"}] if HAS_CORE else [{}]
both = pytest.mark.parametrize("env", ENGINES, ids=lambda e: "rust" if e else "python")


def bus(transactions, low: int, high: int, together: bool = False, rest: int = 60) -> Capture:
    """Transactions (address byte, bytes) of SCL lows and highs of so many samples. together: SDA's rises come in the
    very sample SCL rises (its slow rise), its falls as SCL falls."""
    scl, sda = [1] * rest, [1] * rest
    def put(c, d, n):
        scl.extend([c] * n)
        sda.extend([d] * n)
    for bytes_ in transactions:
        put(1, 0, high)
        level = 0
        for b in bytes_:
            for bit in [(b >> k) & 1 for k in range(7, -1, -1)] + [0]:
                if together and bit and not level:
                    put(0, 0, low)
                else:
                    put(0, level, 0 if together else 1)
                    put(0, bit, low if together else low - 1)
                put(1, bit, high)
                level = bit
        put(0, 0, low)
        put(1, 0, high)
        put(1, 1, rest)
    chans = []
    for name, x in (("SCL", scl), ("SDA", sda)):
        x = np.asarray(x)
        chans.append(Channel(name, int(x[0]), (np.flatnonzero(np.diff(x)) + 1).astype(np.int64)))
    return Capture(2e6, len(scl), chans)


def claims(cap, env, monkeypatch):
    for k in (_rust.RUST_ENV, _engines.ENGINE_ENV):
        monkeypatch.delenv(k, raising=False)
    for k, v in (env or {_rust.RUST_ENV: "none"}).items():
        monkeypatch.setitem(os.environ, k, v)
    got = decode.export(decode.analyze(cap), cap, mode="all")["claims"]
    return [c for c in got if c["protocol"] == "i2c"]


def said(claim) -> list:
    return [[t["addr"] << 1 | (t["rw"] == "read")] + list(bytes.fromhex(t["bytes"]))
            for t in claim["layers"]["transactions"]]


@both
def test_sda_rising_in_the_sample_scl_rises_is_a_bit(env, monkeypatch):
    sent = [[0x4A, b] for b in (0x01, 0x92, 0xA5, 0x5A, 0x3C, 0xF0, 0x55, 0x24)]
    got = claims(bus(sent, 4, 2, together=True), env, monkeypatch)
    assert got and got[0]["verdict"] == "confirmed" and said(got[0]) == sent, got[:1]


@both
def test_one_byte_again_and_again_is_no_divided_clock(env, monkeypatch):
    sent = [[0x30, 0x00], [0x31] + [0x1E] * 60]
    got = claims(bus(sent, 7, 6), env, monkeypatch)
    assert got and got[0]["verdict"] in ("confirmed", "likely") and said(got[0]) == sent, got[:1]
    assert got[0]["score"] >= 0.75
