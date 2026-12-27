"""A line whose changes one way come late - a slow rise through a weak pull-up, an opto-coupler, a level shifter, a
threshold off the middle -: its highs all shorter than whole bits by as much as its lows are longer. A receiver, which
samples the middle of each bit from the start's change, reads it to nearly half a bit; so do both engines."""
import importlib.util
import os

import numpy as np
import pytest

from wireskein import _engines, _rust, decode
from wireskein._engine import gen
from wireskein._engine.model import Capture, Channel

HAS_CORE = importlib.util.find_spec("wireskein._core") is not None
ENGINES = [{}, {_engines.ENGINE_ENV: "rust"}] if HAS_CORE else [{}]
RATE = 24e6


def _claims(env, wave, end: float, late: float):
    """The claims of a line whose rises come `late` seconds after they should (its falls, where it is negative)."""
    level, edges = wave.initial, []
    for t in wave.times:
        level ^= 1
        edges.append(round((t + (late if level else 0) - min(late, 0)) * RATE))
    cap = Capture(RATE, round(end * RATE), [Channel("RX", wave.initial, np.asarray(edges, np.int64))])
    keep = {k: os.environ.pop(k, None) for k in (_rust.RUST_ENV, _engines.ENGINE_ENV)}
    os.environ.update(env or {_rust.RUST_ENV: "none"})
    try:
        return decode.export(decode.analyze(cap), cap, mode="all")["claims"]
    finally:
        for k in keep:
            os.environ.pop(k, None)
            if keep[k] is not None:
                os.environ[k] = keep[k]


@pytest.mark.parametrize("env", ENGINES, ids=lambda e: "rust" if e else "python")
@pytest.mark.parametrize("share", [-0.4, -0.2, 0.0, 0.2, 0.4])
@pytest.mark.parametrize("parity", ["none", "even"])
def test_a_uart_of_uneven_bits(env, share, parity):
    text, w = b"hello world, 25.5C\r\n", gen.Wave(1)
    end = gen.uart(w, 1e-3, text, 115200, parity=parity)
    (c,) = _claims(env, w, end + 1e-3, share / 115200)
    assert (c["protocol"], c["verdict"]) == ("uart", "confirmed")
    assert c["params"]["baud"] == pytest.approx(115200, rel=0.005)
    assert bytes(x["value"] & 0x7F for x in c["layers"]["chars"]) == text
    assert c["evidence"].get("uneven", 0) == pytest.approx(share, abs=0.03)


@pytest.mark.parametrize("env", ENGINES, ids=lambda e: "rust" if e else "python")
@pytest.mark.parametrize("share", [0.2, 0.35])
def test_uneven_bits_after_a_long_low(env, share):
    # (low until its sender is up, longer than it rests high: the characters frame upside down too)
    text, w = b"boot v1.2 ready\r\n", gen.Wave(0)
    w.set(20e-3, 1)
    end = 25e-3
    for x in text:
        for v in [0, *(x >> k & 1 for k in range(8)), 1]:
            w.set(end, v)
            end += 1 / 115200
    (c,) = _claims(env, w, end + 1e-3, share / 115200)
    assert c["verdict"] != "ambiguous" and c["params"]["idle"] == 1
    assert bytes(x["value"] for x in c["layers"]["chars"]) == text


@pytest.mark.parametrize("env", ENGINES, ids=lambda e: "rust" if e else "python")
@pytest.mark.parametrize("share", [-0.35, 0.0, 0.35])
def test_a_can_of_uneven_bits(env, share):
    w, t = gen.Wave(1), 1e-4
    for k in range(4):
        t = gen.can(w, t, [{"id": 0x120 + k, "ext": False, "data": b"\1\2\3\4"}], 500e3) + 1e-4
    (c,) = _claims(env, w, t, share / 500e3)
    assert (c["protocol"], c["verdict"]) == ("can", "confirmed")
    assert [f["id"] for f in c["layers"]["frames"]] == [0x120, 0x121, 0x122, 0x123]


@pytest.mark.parametrize("env", ENGINES, ids=lambda e: "rust" if e else "python")
def test_pulses_of_one_width_are_no_bits(env):
    w = gen.Wave(0)
    gen.pwm(w, 1e-4, 20e-3, 20e3, 0.35)
    assert _claims(env, w, 20e-3, 0.0) == []
