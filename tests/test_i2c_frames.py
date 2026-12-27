"""Parts on I2C that are spoken to in frames or commands of their own (the Rust core's i2cframes.rs). Waveforms made
here."""
import json

import numpy as np
import pytest

from wireskein import _engines
from wireskein._engine import gen

pytestmark = pytest.mark.skipif(not _engines._rust.built(), reason="the Rust core's alone")


def W(addr, *b):
    return {"addr": addr, "rw": "write", "bytes": bytes(b)}


def R(addr, *b):
    return {"addr": addr, "rw": "read", "bytes": bytes(b)}


def found(txs):
    scl, sda, t = gen.Wave(1), gen.Wave(1), 0.1e-3
    for x in txs:
        t = gen.i2c(scl, sda, t, [x], 400e3)
    cap = gen.quantize({"SCL": scl, "SDA": sda}, 8e6, t + 0.1e-3, np.random.default_rng(3))
    from wireskein import _core
    lines = [(c.name, int(c.initial), np.ascontiguousarray(c.edges, dtype=np.int64)) for c in cap.channels]
    (c,) = json.loads(_core.analyze(float(cap.rate), int(cap.n_samples), lines, "null", upper=True))
    assert (c["protocol"], c["verdict"]) == ("i2c", "confirmed")
    return [(d["device"], d["level"], [m["text"] for m in d["messages"]])
            for d in c["layers"].get("devices", []) if d["level"] != "address_only"]


def pn532(*data):
    n = len(data)
    return [0, 0, 0xFF, n, -n & 0xFF, *data, -sum(data) & 0xFF, 0]


def test_an_nfc_reader():
    card = pn532(0xD5, 0x4B, 1, 1, 0, 4, 8, 4, 0xDE, 0xAD, 0xBE, 0xEF)
    (got,) = found([W(0x24, *pn532(0xD4, 0x4A, 1, 0)), R(0x24, 1), R(0x24, 1, 0, 0, 0xFF, 0, 0xFF, 0), R(0x24, 0),
                    R(0x24, 1, *card)])
    assert got == ("PN532", "identified", ["look for a card: 01 00", "ready", "ACK", "not ready", "card de ad be ef"])


def test_a_key_chip():
    (got,) = found([R(0x60, 4, 0x11, 0x33, 0x43), W(0x60, 3, 7, 0x30, 0, 0, 0, 3, 0x5D),
                    R(0x60, 7, 0, 0, 0x60, 2, 0x80, 0x38), W(0x60, 1)])
    assert got == ("ATECC608", "identified", ["awake", "which revision", "revision 00006002", "sleep"])


def test_a_satellite_receiver():
    body = "GNGLL,4717.11,N,00833.91,E,092321.00,A,A"
    line = f"${body}*{np.bitwise_xor.reduce(list(body.encode())):02X}\r\n".encode()
    (got,) = found([W(0x42, 0xFD), R(0x42, 0, len(line)), W(0x42, 0xFF), R(0x42, *line[:32]), R(0x42, *line[32:])])
    assert got[:2] == ("u-blox", "identified")
    assert got[2][1] == f"{len(line)} bytes to read" and "4717.11" in got[2][-1]


def test_a_bridge_to_1_wire():
    (got,) = found([W(0x18, 0xF0), W(0x18, 0xD2, 0xE1), W(0x18, 0xB4), R(0x18, 2), W(0x18, 0xA5, 0xCC),
                    W(0x18, 0xA5, 0xBE), W(0x18, 0x96), W(0x18, 0xE1, 0xE1), R(0x18, 0x91)])
    assert got == ("DS2482 / DS2484", "consistent",
                   ["reset", "set up: 0x1", "1-Wire: reset", "somebody is there", "1-Wire: skip ROM",
                    "1-Wire: write 0xbe", "1-Wire: read a byte", "read from there", "0x91"])
