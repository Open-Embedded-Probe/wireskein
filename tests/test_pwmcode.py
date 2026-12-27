"""Lines whose bits are highs of two widths: DShot (a motor's commands) and a radio remote's code. Waveforms made
here."""
import numpy as np
import pytest

from wireskein import decode
from wireskein._engine import gen

CODE = 0xA5C3F1


def read(w, end, rate, **kw):
    cap = gen.quantize({"X": w}, rate, end, np.random.default_rng(5), **kw)
    return decode.export(decode.analyze(cap), cap)["claims"]


@pytest.mark.parametrize("kbit, rate", [(150, 8e6), (300, 24e6), (600, 24e6), (1200, 24e6)])
def test_dshot(kbit, rate):
    w, said = gen.Wave(0), [0, 0, 48, 85, 700, 1047, 2047, 1500]
    (c,) = read(w, gen.dshot(w, 1e-3, said, kbit, every=250e-6), rate)
    assert (c["protocol"], c["verdict"], c["roles"], c["params"]["rate"]) == ("dshot", "confirmed", {"data": "X"}, kbit)
    rows = c["result"]["frames"]
    assert [r["throttle"] for r in rows] == said and all(r["ok"] and not r["telemetry"] for r in rows)


def test_a_motor_at_one_speed():
    w = gen.Wave(0)
    (c,) = read(w, gen.dshot(w, 1e-3, [300] * 40), 24e6)
    assert (c["protocol"], c["verdict"]) == ("dshot", "confirmed")


@pytest.mark.parametrize("bits, code, unit", [(24, CODE, 350e-6), (24, 0x555154, 150e-6), (32, 0x9A00F0C3, 500e-6)])
def test_a_remotes_code(bits, code, unit):
    w = gen.Wave(0)
    (c,) = read(w, gen.ook(w, 1e-3, [code] * 5, bits, unit) + 5e-3, 1e6)
    assert (c["protocol"], c["verdict"], c["params"]["bits"]) == ("ook", "confirmed", bits)
    rows = c["result"]["frames"]
    assert [int(r["value"], 16) for r in rows] == [code] * 5
    assert rows[0]["data"] == format(code, f"0{bits}b")


def test_a_code_sent_once_is_not_told():
    w = gen.Wave(0)
    assert not [c for c in read(w, gen.ook(w, 1e-3, [CODE]) + 5e-3, 1e6) if c["verdict"] == "confirmed"]


def test_a_receivers_noise_round_the_code():
    rng, w, t = np.random.default_rng(8), gen.Wave(0), 1e-3
    for part in range(2):
        for x in rng.exponential(400e-6, 200):
            w.set(t, 1)
            w.set(t + max(60e-6, x), 0)
            t += max(60e-6, x) + max(60e-6, float(rng.exponential(400e-6)))
        if part == 0:
            t = gen.ook(w, t, [CODE] * 6)
    cs = [c for c in read(w, t, 1e6) if c["verdict"] != "ambiguous"]
    assert [c["protocol"] for c in cs] == ["ook"]
    assert sum(r["value"] == f"{CODE:06x}" for r in cs[0]["result"]["frames"]) == 6
