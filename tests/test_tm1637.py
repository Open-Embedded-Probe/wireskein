"""A TM1637 (the four digit clock displays): two wires framed as I2C is, with no address and each byte its lowest bit
first. Its commands and what its digits show are read, from lines put together here as the usual libraries drive them."""
import importlib.util

import numpy as np
import pytest

from wireskein import _engines, decode, summary
from wireskein._engine import tm1637
from wireskein._engine.model import Capture, Channel

HAS_CORE = importlib.util.find_spec("wireskein._core") is not None
RATE, HALF = 1e6, 50


def _display(commands, ack=0):
    """Each of commands (bytes) between a start and a stop, every byte acknowledged (`ack` 1: nobody there)."""
    level, edges, t = {"CLK": 1, "DIO": 1}, {"CLK": [], "DIO": []}, 1000

    def put(name, v):
        nonlocal t
        if level[name] != v:
            level[name] = v
            edges[name].append(t)
        t += HALF // 2
    for command in commands:
        put("DIO", 0)
        for b in command:
            for bit in [*(b >> k & 1 for k in range(8)), ack]:
                put("CLK", 0)
                put("DIO", bit)
                put("CLK", 1)
                t += HALF // 2
        put("CLK", 0)
        put("DIO", 0)
        put("CLK", 1)
        put("DIO", 1)
        t += 10 * HALF
    return Capture(RATE, t + 1000, [Channel(n, 1, np.asarray(e, np.int64)) for n, e in edges.items()])


@pytest.mark.parametrize("env", [{}, {_engines.ENGINE_ENV: "rust"}] if HAS_CORE else [{}])
def test_what_a_display_shows_is_read(env, monkeypatch):
    for k, v in env.items():
        monkeypatch.setenv(k, v)
    cap = _display([b"\x40", bytes([0xC0, 0x06, 0xDB, 0x4F, 0x66]), b"\x8a"] * 2)
    res = decode.analyze(cap)
    claims = decode.export(res, cap, "all")["claims"]
    assert [(c["protocol"], c["verdict"], c["roles"]) for c in claims] == [
        ("i2c", "confirmed", {"scl": "CLK", "sda": "DIO"})]
    assert claims[0]["params"]["device"] == "TM1637"
    (d,) = claims[0]["layers"]["devices"]
    assert (d["device"], d["level"]) == ("TM1637", "identified")
    assert [m["text"] for m in d["messages"]] == ["write digits", '"12.34"', "brightness 3/8"] * 2
    assert d["messages"][1]["bytes"] == "06db4f66" and d["messages"][1]["digit"] == 1


@pytest.mark.parametrize("env", [{}, {_engines.ENGINE_ENV: "rust"}] if HAS_CORE else [{}])
def test_one_that_is_not_there_is_said_by_its_name(env, monkeypatch):
    """It has no address: what an I2C reader takes for one is not said."""
    for k, v in env.items():
        monkeypatch.setenv(k, v)
    cap = _display([b"\x40", bytes([0xC0, 0x06, 0xDB, 0x4F, 0x66]), b"\x8a"] * 2, ack=1)
    (c,) = decode.export(decode.analyze(cap), cap)["claims"]
    b = summary.bus_of_document(0, c, RATE)
    assert b["no_answer"] == {"device": "TM1637"}
    assert summary._no_answer_text(b["no_answer"]) == "no answer from TM1637"


def test_a_sensor_s_bus_is_none():
    def t(addr, rw, data=b""):
        return {"s": 0, "addr": addr, "rw": rw, "addr_ack": True, "bytes": list(data)}
    assert tm1637.read([t(1, "write"), t(1, "read", b"\xfc")]) is not None
    assert tm1637.read([t(1, "write"), t(1, "read", b"\xfc"), t(0x48, "write", b"\0")]) is None
    assert tm1637.read([t(0x48, "write", b"\0"), t(0x48, "read", b"\x19\x80")]) is None
