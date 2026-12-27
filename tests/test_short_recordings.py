"""A word on a UART, one LED lit once: few bits, but at the times their makers give. Told as likely, not left open."""
import importlib.util
import os

import numpy as np
import pytest

from wireskein import _engines, _rust, decode
from wireskein._engine import gen

HAS_CORE = importlib.util.find_spec("wireskein._core") is not None
ENGINES = [{}, {_engines.ENGINE_ENV: "rust"}] if HAS_CORE else [{}]


@pytest.fixture(params=ENGINES, ids=lambda e: "rust" if e else "python")
def claims(request, monkeypatch):
    for k in (_rust.RUST_ENV, _engines.ENGINE_ENV):
        monkeypatch.delenv(k, raising=False)
    for k, v in (request.param or {_rust.RUST_ENV: "none"}).items():
        monkeypatch.setitem(os.environ, k, v)

    def of(waves, end):
        cap = gen.quantize(waves, 24e6, end, np.random.default_rng(1))
        return decode.export(decode.analyze(cap), cap, mode="all")["claims"]
    return of


@pytest.mark.parametrize("text", [b"OK\r\n", b"hello\n", b"ready\r\n"])
def test_a_word_at_a_usual_speed(claims, text):
    w = gen.Wave(1)
    end = gen.uart(w, 1e-3, text, 115200)
    (c,) = claims({"TX": w}, end + 1e-3)
    assert (c["protocol"], c["verdict"]) == ("uart", "likely")
    assert bytes(x["value"] for x in c["layers"]["chars"]) == text
    assert c["layers"]["lines"] == [text.decode().strip()]


def test_a_word_at_another_speed_is_told_by_its_length_alone(claims):
    w = gen.Wave(1)
    end = gen.uart(w, 1e-3, b"OK\r\n", 131000)
    assert [c["verdict"] for c in claims({"TX": w}, end + 1e-3)] in ([], ["ambiguous"])


def _led(data, t0h, t1h, bit):
    w, t = gen.Wave(0), 50e-6
    for x in data:
        for k in range(8):
            w.set(t, 1)
            w.set(t + (t1h if x >> (7 - k) & 1 else t0h), 0)
            t += bit
    return w, t + 100e-6


@pytest.mark.parametrize("times", [(0.4e-6, 0.8e-6, 1.25e-6), (0.3e-6, 0.6e-6, 1.25e-6)], ids=["WS2812B", "SK6812"])
def test_one_led_lit_once(claims, times):
    w, end = _led(b"\x10\x20\x30", *times)
    (c,) = claims({"DIN": w}, end)
    assert (c["protocol"], c["verdict"]) == ("rgb_led", "likely")
    assert c["layers"]["frames"][0]["data"] == "102030"


def test_pulses_no_led_takes_are_told_by_their_number_alone(claims):
    w, end = _led(b"\x10\x20\x30", 0.6e-6, 1.2e-6, 2.0e-6)
    assert [c["verdict"] for c in claims({"DIN": w}, end)] in ([], ["ambiguous"])


@pytest.mark.parametrize("data,verdict", [
    (b"\xcc\x44", "likely"), (b"\xcc\xbe\x91\x01\x4b\x46\x7f\xff\x0c\x10\x25", "confirmed")], ids=["convert", "read"])
def test_one_exchange_with_a_1_wire_thermometer(claims, data, verdict):
    w = gen.Wave(1)
    end = gen.onewire(w, 1e-3, data)
    (c,) = claims({"DQ": w}, end + 1e-3)
    assert (c["protocol"], c["verdict"]) == ("onewire", verdict)
    assert c["layers"]["resets"][0]["data"] == data.hex()
