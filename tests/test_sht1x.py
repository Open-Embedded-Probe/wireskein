"""Sensirion's SHT1x and SHT7x (sht1x.rs): two lines like an I2C's that are none. Waveforms made here, by the data
sheet."""
import numpy as np
import pytest

from wireskein import _engines, decode
from wireskein._engine.model import Capture, Channel

pytestmark = pytest.mark.skipif(not _engines._rust.built(), reason="the Rust core's alone")


@pytest.fixture(autouse=True)
def _rust_core(monkeypatch):
    monkeypatch.delenv("WIRESKEIN_RUST", raising=False)
    monkeypatch.setenv(_engines.ENGINE_ENV, "rust")


def check(data, status=0):
    crc = int(f"{status & 15:08b}"[::-1], 2)
    for b in data:
        crc ^= b
        for _ in range(8):
            crc = (crc << 1 ^ (0x31 if crc & 0x80 else 0)) & 0xFF
    return int(f"{crc:08b}"[::-1], 2)


class Bus:
    """At 1 MS/s, 100 us a half of the clock."""

    def __init__(self):
        self.t, self.sck, self.data, self.up = 0, [], [], True

    def set(self, up):
        if up != self.up:
            self.data.append(self.t)
            self.up = up

    def send(self, *data, last=True, waits=60_000):
        self.t += 20_000
        self.set(True)
        self.sck += [self.t + 100, self.t + 300, self.t + 400, self.t + 600]
        self.data += [self.t + 200, self.t + 500]
        self.t += 700
        for i, b in enumerate(data):
            acknowledge = int(last and i + 1 == len(data))
            for bit in [*(b >> k & 1 for k in range(7, -1, -1)), acknowledge]:
                self.t += 50
                self.set(bool(bit))
                self.sck += [self.t + 50, self.t + 150]
                self.t += 150
            if i == 0 and len(data) > 1:
                # (the sensor lets the line go, measures, and takes it low)
                self.set(True)
                self.t += waits
                self.set(False)
                self.t += 100
        self.t += 50
        self.set(True)

    def whole(self, *data, status=0):
        self.send(*data, check(data, status))

    def cap(self):
        lines = [Channel("DATA", 1, np.array(self.data, np.int64)), Channel("SCK", 0, np.array(self.sck, np.int64))]
        return Capture(1e6, self.t + 20_000, lines, {})


def _claims(cap):
    return [c for c in decode.export(decode.analyze(cap), cap)["claims"] if c["verdict"] in ("confirmed", "likely")]


def test_a_temperature_and_a_humidity():
    b = Bus()
    for _ in range(3):
        b.whole(3, 0x19, 0x9A)
        b.whole(5, 0x03, 0x6A)
    (c,) = _claims(b.cap())
    assert (c["protocol"], c["verdict"], c["roles"]) == ("sht1x", "confirmed", {"clk": "SCK", "data": "DATA"})
    rows = c["result"]["readings"]
    assert [r["text"] for r in rows] == ["25.9 °C", "28.9 %"] * 3
    assert [r["values"] for r in rows[:2]] == [
        [{"name": "temperature", "value": 25.94, "unit": "°C"}], [{"name": "humidity", "value": 28.89, "unit": "%"}]]
    assert all(r["ok"] for r in rows)


def test_what_goes_wrong_is_told():
    b = Bus()
    b.whole(3, 0x19, 0x9A)
    b.whole(3, 0x19, 0x9B)
    b.send(3, 0x19, 0x9A, 0x55)     # (a check that does not hold)
    b.send(5)                       # (no sensor there)
    (c,) = _claims(b.cap())
    assert [(r["text"], r["ok"]) for r in c["result"]["readings"]] == \
        [("25.9 °C", True), ("25.9 °C", True), ("25.9 °C", False), ("humidity: no answer", False)]


def test_the_coarse_ones_after_the_status():
    b = Bus()
    b.send(6, 1, last=False, waits=100)
    b.whole(3, 0x06, 0x60, status=1)
    b.whole(5, 0x00, 0x40, status=1)
    (c,) = _claims(b.cap())
    assert [r["text"] for r in c["result"]["readings"]] == ["write status: 0x01", "25.7 °C", "33.9 %"]


def test_by_hand(tmp_path):
    b = Bus()
    b.whole(3, 0x19, 0x9A)
    decode._save(tmp_path / "a.wireskein", b.cap())
    spec = {"buses": [{"protocol": "sht1x", "pins": {"clk": "SCK", "data": "DATA"}}]}
    (bus,) = decode.decode_file(tmp_path / "a.wireskein", spec)["parts"][0]["buses"]
    assert [r["text"] for r in bus["result"]["readings"]] == ["25.9 °C"]
