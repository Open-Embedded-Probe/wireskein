"""A DHT11 / DHT22 (AM2302) humidity sensor's line (analyzers.pulse.DhtPlugin): 40 bits told by each high's length
after the host's start and the sensor's answer, the fifth byte the sum of the four. Waveforms made here (gen.dht)."""
import numpy as np
import pytest

from wireskein import decode
from wireskein._engine import gen
from wireskein._engine.model import Capture, Channel


def _read(readings, rate=1e6, start=1e-3):
    w = gen.Wave(1)
    end = gen.dht(w, 1e-3, readings, start=start, period=0.05)
    cap = gen.quantize({"SDA": w}, rate, end, np.random.default_rng(0))
    ex = decode.export(decode.analyze(cap), cap, mode="final", depth="frames")
    return [c for c in ex["claims"] if c["verdict"] in ("confirmed", "likely")]


@pytest.mark.parametrize("rate", [100e3, 1e6, 24e6])
def test_dht22_readings(rate):
    # 53.1 %, 25.5 C; 52.0 %, -3.2 C
    (c,) = _read([bytes([0x02, 0x13, 0x00, 0xff]), bytes([0x02, 0x08, 0x80, 0x20])] * 2, rate)
    assert c["protocol"] == "dht" and c["verdict"] == "confirmed" and c["params"]["model"] == "dht22"
    assert [(r["rh"], r["t"]) for r in c["result"]["readings"]] == [(53.1, 25.5), (52.0, -3.2)] * 2


def test_dht11_readings_and_one_alone():
    (c,) = _read([bytes([45, 0, 23, 4])] * 3)
    assert c["params"]["model"] == "dht11" and c["result"]["readings"][0]["rh"] == 45 and c["result"]["readings"][0]["t"] == 23.4
    (c,) = _read([bytes([45, 0, 23, 4])])
    assert c["verdict"] == "confirmed"


def test_which_of_the_two_it_is():
    # a DHT11 that gives tenths, one below zero; a DHT22 at 51.2 % and 0.5 C, whose second byte is 0
    (c,) = _read([bytes([40, 5, 23, 2]), bytes([41, 0, 3, 0x84])])
    assert c["params"]["model"] == "dht11"
    assert [(r["rh"], r["t"]) for r in c["result"]["readings"]] == [(40.5, 23.2), (41.0, -3.4)]
    (c,) = _read([bytes([2, 0, 0, 5])] * 2)
    assert (c["params"]["model"], c["result"]["readings"][0]["rh"]) == ("dht22", 51.2)


def test_a_short_start_is_one_where_the_sensor_answers():
    (c,) = _read([bytes([0x02, 0x13, 0x00, 0xff])] * 2, start=0.2e-3)
    assert c["protocol"] == "dht" and [r["rh"] for r in c["result"]["readings"]] == [53.1] * 2


@pytest.mark.parametrize("half", [40, 45])
def test_a_steady_wave_after_a_long_low_is_no_reading_of_zeros(half):
    # forty bits of one length are five bytes of zero, whose sum is right whatever the line is
    edges = 1000 + np.r_[0, 400 + np.arange(400) * half]
    cap = Capture(1e6, int(edges[-1]) + 1000, [Channel("Q", 1, edges.astype(np.int64))])
    ex = decode.export(decode.analyze(cap), cap, mode="all", depth="frames")
    assert not [c for c in ex["claims"] if c["protocol"] == "dht"]
