"""One I2C transfer alone, its address and nothing more - is it there? -: read whatever the address is. One whose ones
are together (0x20, 0x3C) changes SDA four times in all, and was not looked at."""
import importlib.util
import os

import numpy as np
import pytest

from wireskein import _engines, _rust, decode
from wireskein._engine import gen

HAS_CORE = importlib.util.find_spec("wireskein._core") is not None
ENGINES = [{}, {_engines.ENGINE_ENV: "rust"}] if HAS_CORE else [{}]


@pytest.mark.parametrize("env", ENGINES, ids=lambda e: "rust" if e else "python")
@pytest.mark.parametrize("addr", [0x08, 0x20, 0x27, 0x3C, 0x55, 0x68, 0x70])
@pytest.mark.parametrize("acked", [True, False])
def test_an_address_alone(env, addr, acked, monkeypatch):
    for k in (_rust.RUST_ENV, _engines.ENGINE_ENV):
        monkeypatch.delenv(k, raising=False)
    for k, v in (env or {_rust.RUST_ENV: "none"}).items():
        monkeypatch.setitem(os.environ, k, v)
    scl, sda = gen.Wave(1), gen.Wave(1)
    end = gen.i2c(scl, sda, 200e-6, [{"addr": addr, "rw": "write", "bytes": b"", **({} if acked else {"nack_at": 0})}], 1e5)
    cap = gen.quantize({"SCL": scl, "SDA": sda}, 4e6, end + 2e-4, np.random.default_rng(1))
    (c,) = decode.export(decode.analyze(cap), cap, mode="all")["claims"]
    assert (c["protocol"], c["verdict"], c["roles"]) == ("i2c", "likely", {"scl": "SCL", "sda": "SDA"})
    (x,) = c["layers"]["transactions"]
    assert (x["addr"], x["rw"], x["addr_ack"]) == (addr, "write", acked)
