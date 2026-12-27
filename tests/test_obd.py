"""A car's diagnostics on CAN (OBD-II): what is asked and answered, in words. Waveforms made here."""
import numpy as np

from wireskein import decode
from wireskein._engine import gen


def said(frames):
    w = gen.Wave(1)
    t = gen.can(w, 50e-6, [{"id": i, "ext": i > 0x7FF, "data": bytes.fromhex(d), "ack": True} for i, d in frames],
                500e3, 40)
    cap = gen.quantize({"RX": w}, 20e6, t + 100e-6, np.random.default_rng(2))
    (c,) = decode.export(decode.analyze(cap), cap)["claims"]
    assert c["protocol"] == "can"
    return c["result"]["frames"]


def test_what_is_asked_and_answered():
    f = said([(0x7DF, "02010c5555555555"), (0x7E8, "04410c1af8555555"),
              (0x7DF, "0201055555555555"), (0x7E8, "0341057baaaaaaaa"),
              (0x120, "0341057baaaaaaaa"),                                   # (no diagnostics' identifier)
              (0x7DF, "0209025555555555"), (0x7E8, "1014490201314731"), (0x7E0, "3000005555555555"),
              (0x7E8, "214a433534343452"), (0x7E8, "2237323532333637"),
              (0x7DF, "0103555555555555"), (0x7E8, "0643020133c10000"),
              (0x7E0, "0322f19055555555"), (0x7E8, "037f2231aaaaaaaa"),
              (0x18DB33F1, "02010d5555555555"), (0x18DAF110, "03410d32aaaaaaaa")])
    assert [x.get("text") for x in f] == [
        "engine speed?", "engine speed 1726 rpm", "coolant?", "coolant 83 \u00b0C", None,
        "VIN?", "first part of 20 bytes", "go on", "next part", "VIN: 1G1JC5444R7252367",
        "stored codes", "stored codes: P0133, U0100", "read data f1 90", "refused: read data, out of range",
        "speed?", "speed 50 km/h"]
    assert f[1]["values"] == [{"name": "engine speed", "value": 1726.0, "unit": "rpm"}]


def test_several_at_once_and_the_status():
    f = said([(0x7E0, "0401040c11555555"), (0x7E8, "10084104800c0fa0"), (0x7E8, "2111ffaaaaaaaaaa"),
              (0x7E8, "0641018207e80000"), (0x7E8, "064100be1fa81300"), (0x7E8, "0241"), (0x7E8, "2205aaaaaaaaaaaa")])
    assert [x.get("text") for x in f] == [
        "engine load, engine speed, throttle?", "first part of 8 bytes",
        "engine load 50.2 %, engine speed 1000 rpm, throttle 100 %", "lamp on, 2 codes",
        "supported: 01 03 04 05 06 07 0c 0d 0e 0f 10 11 13 15 1c 1f 20", None, None]
