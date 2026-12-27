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


def modbus(*data):
    c = 0xFFFF
    for b in data:
        c ^= b
        for _ in range(8):
            c = c >> 1 ^ 0xA001 if c & 1 else c >> 1
    return [*data, c & 255, c >> 8]


def test_a_thermometer_that_speaks_modbus():
    (got,) = found([W(0x5C, 3, 0, 4), R(0x5C, *modbus(3, 4, 0x01, 0xF4, 0x80, 0x65)), W(0x5C, 3, 8, 2),
                    R(0x5C, *modbus(3, 2, 9, 0x20))])
    assert got == ("AM2320", "identified", ["read 4 registers from 0x00", "humidity 50.0 %, temperature -10.1 °C",
                                            "read 2 registers from 0x08", "registers: 09 20"])


def test_converters_told_by_their_settings():
    (got,) = found([W(0x68, 0x9C), *[R(0x68, 1, 0, 9 * k, 0x1C) for k in range(3)], R(0x68, 0xFE, 0, 0, 0x9C)])
    assert got[:2] == ("MCP3421 / MCP3424", "consistent")
    assert got[2][:2] == ["channel 1, 18 bits, gain 1, on and on", "channel 1: 1.024000 V"]
    assert got[2][-1] == "channel 1: -2.048000 V (no new one)"
    (got,) = found([x for k in range(4) for x in (W(0x48, 0x40 | k), R(0x48, 128, 64 + k))])
    assert got[:2] == ("PCF8591", "consistent") and got[2][6:] == ["channel 3", "channel 3: 26.2 %"]
    (got,) = found([x for k in range(4) for x in (W(0x48, 0x84 | (k & 1) << 6 | k >> 1 << 4), R(0x48, 64 * k))])
    assert got[0] == "ADS7830" and got[2][6:] == ["measure channel 3", "channel 3: 75.0 %"]


def test_four_outputs():
    (got,) = found([W(0x60, 0x40, 0x88, 0, 0x42, 0x94, 0, 0x44, 0x08, 0, 0x46, 0x60, 0), W(0x60, 0x58, 0x88, 0)])
    assert got == ("MCP4728", "consistent", [
        "output A: 1.0240 V, output B: 1.0240 V, output C: 50.0 %, output D: off", "output A: 1.0240 V (kept)"])


def test_a_barometer_by_its_calibration():
    """The numbers of the data sheet's example: 2007 and 100009 there, cut off."""
    words = [0, 40127, 36924, 23317, 23282, 33464, 28312, 0]
    c = 0
    for w in words:
        for b in (w >> 8, w & 255):
            c ^= b
            for _ in range(8):
                c = (c << 1 ^ (0x3000 if c & 0x8000 else 0)) & 0xFFFF
    words[7] |= c >> 12
    txs = [W(0x77, 0x1E)] + [x for k, w in enumerate(words) for x in (W(0x77, 0xA0 + 2 * k), R(0x77, w >> 8, w & 255))]
    for ask, raw in ((0x58, 8569150), (0x48, 9085466)):
        txs += [W(0x77, ask), W(0x77, 0), R(0x77, *raw.to_bytes(3, "big"))]
    (got,) = found(txs)
    assert got[:2] == ("MS5611", "identified")
    assert got[2][-4] == "temperature 20.08 °C" and got[2][-1] == "pressure 1000.09 hPa"


def test_radios():
    pll = round((99.9e6 + 225e3) / 8192)
    (got,) = found([W(0x60, pll >> 8, pll & 255, 0xB0, 0x10, 0), R(0x60, 0x80 | pll >> 8, pll & 255, 0xB1, 0xA0, 0)])
    assert got == ("TEA5767", "consistent", ["tune to 99.90 MHz", "99.90 MHz, stereo, level 10 of 15"])
    regs = {0: 0x1242, 1: 0x1253, 5: 0x0015, 0xA: 0x0123, 0xB: 62}
    ring = [regs.get(k % 16, 0) for k in range(10, 26)]
    (got,) = found([R(0x10, *b"".join(v.to_bytes(2, "big") for v in ring)), W(0x10, 0x40, 1, 0x80, 70)])
    assert got == ("Si4702 / Si4703", "identified", ["93.70 MHz, stereo, signal 35 dBµV", "tune to 94.50 MHz"])


def test_a_camera_for_heat():
    (got,) = found([W(0x33, 0x24, 0), R(0x33, *bytes(16)), W(0x33, 0x80, 0x0D, 0x19, 0x01), W(0x33, 0x80, 0),
                    R(0x33, 0, 9), W(0x33, 4, 0), R(0x33, *range(32))])
    assert got == ("MLX90640 / MLX90641", "consistent", [
        "read from 0x2400", "calibration from 0x2400: 8 words", "2 half pictures a second, 18 bits, chess pattern",
        "read from 0x8000", "half picture 1 is new", "read from 0x0400", "picture from 0x0400: 16 words"])


def test_audio_converters_and_plain_lines():
    said = [(15, 0), (25, 0x0C0), (26, 0x1E0), (7, 2), (4, 0), (10, 0x1FF), (11, 0x1FF), (2, 0x179)]
    (got,) = found([W(0x1A, r << 1 | v >> 8, v & 255) for r, v in said])
    assert got[:2] == ("WM8960", "consistent")
    assert got[2][:3] == ["reset", "power 1: 0x0c0", "power 2: 0x1e0"]
    (got,) = found([W(0x21, 1 << k) for k in range(8)] + [R(0x21, 0xF0)])
    assert got == ("PCF8574", "consistent", [f"set to {1 << k:08b}" for k in range(8)] + ["reads 11110000"])


def test_parts_by_what_they_are_told():
    (got,) = found([W(0x69, 0, 0), W(0x69, 1, 0x3F), W(0x69, 2, 0), W(0x69, 0x0E), R(0x69, 0x90, 1), W(0x69, 0x80),
                    R(0x69, *[x for k in range(16) for x in (90 + k, 0)])])
    assert got[0] == "AMG8833" and "board 25.00 °C" in got[2][3]
    (got,) = found([W(0x70, 0, 0x51), W(0x70, 2), R(0x70, 0, 123), W(0x70, 0, 0x51), W(0x70, 2), R(0x70, 0, 125)])
    assert got[0] == "SRF02 / SRF08" and "range 123 cm" in got[2][1]


def pec(*sent):
    c = 0
    for b in sent:
        c ^= b
        for _ in range(8):
            c = (c << 1 ^ 7) & 0xFF if c & 0x80 else c << 1
    return c


def supply(addr, code, *data, check=True):
    """What a power supply answers to a command, with its check byte or without."""
    last = [pec(addr << 1, code, addr << 1 | 1, *data)] if check else []
    return [W(addr, code), R(addr, *data, *last)]


def test_a_power_supply_with_its_check():
    mode = pec(0x80, 0x00, 1)
    (got,) = found([W(0x40, 0, 1, mode), *supply(0x40, 0x20, 0x17), *supply(0x40, 0x88, 0x10, 0xE3),
                    *supply(0x40, 0x8B, 0x99, 0x01), *supply(0x40, 0x8D, 0x19, 0), *supply(0x40, 0x79, 0x40, 0x08),
                    *supply(0x40, 0x99, 3, 65, 66, 67)])
    assert got[:2] == ("PMBus", "identified")
    assert got[2] == ["set page: 0x01", "output voltage's scale: 0x17", "input voltage: 49.000 V",
                      "output voltage: 0.799 V", "temperature: 25 °C", "status: off, power not good", "maker: ABC"]


def test_a_power_supply_without_a_check():
    asked = [*supply(0x5A, 0x88, 0x10, 0xE3, check=False), *supply(0x5A, 0x8C, 0x20, 0xC3, check=False),
             *supply(0x5A, 0x8D, 0x19, 0, check=False)]
    (got,) = found(asked * 2)
    assert got[:2] == ("PMBus", "consistent")
    assert found(asked) == []


def test_a_monitors_settings():
    def sent(to, sender, *body):
        b = [sender, 0x80 | len(body), *body]
        return [*b, int(np.bitwise_xor.reduce([to, *b]))]
    (got,) = found([W(0x37, *sent(0x6E, 0x51, 1, 0x10)), R(0x37, *sent(0x50, 0x6E, 2, 0, 0x10, 0, 0, 100, 0, 40)),
                    W(0x37, *sent(0x6E, 0x51, 3, 0x10, 0, 60)), R(0x37, *sent(0x50, 0x6E)),
                    W(0x37, *sent(0x6E, 0x51, 3, 0x60, 0, 0x11))])
    assert got == ("DDC/CI", "identified", ["ask brightness", "brightness 40 of 100", "set brightness to 60",
                                            "nothing to say", "set input: 0x11"])


def test_a_motion_sensor_with_messages_of_its_own():
    ask = [0xFD, 5, 0, 0, 0, *(20000).to_bytes(4, "little"), *[0] * 8]
    turned = [0xFB, 0, 0, 0, 0, 5, 7, 3, 0, *np.array([0, 0, 11585, 11585, 0], "<i2").tobytes()]

    def said(channel, n, body):
        return [len(body) + 4, 0, channel, n, *body]
    (got,) = found([W(0x4A, *said(2, 1, ask)), R(0x4A, *said(3, 9, turned)[:4]), R(0x4A, *said(3, 9, turned)),
                    W(0x4A, *said(2, 2, [0xF9, 0])), R(0x4A, 0, 0, 0, 0)])
    assert got == ("BNO085 / BNO080", "consistent",
                   ["report orientation every 20 ms", "19 bytes wait, reports",
                    "orientation 0.000 0.000 0.707 0.707", "ask what it is", "nothing to say"])
