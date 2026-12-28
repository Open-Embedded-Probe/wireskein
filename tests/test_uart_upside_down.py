"""A UART's line that is at the other level longer than at its rest - its sender gone after a line of text, not yet there
before it -: read as it was sent, not upside down. Text sent without a pause frames both ways (its top bits are 0)."""
import importlib.util
import os

import numpy as np
import pytest

from wireskein import _engines, _rust, decode
from wireskein._engine.model import Capture, Channel

HAS_CORE = importlib.util.find_spec("wireskein._core") is not None
ENGINES = [{}, {_engines.ENGINE_ENV: "rust"}] if HAS_CORE else [{}]
BIT, TEXT = 87, b"boot v1.2 ready\r\n"


def _line(rest: int, before: int, after: int):
    """TEXT once, the line resting at `rest`, 30 bits of it on both sides; at the other level `before` bits first and
    `after` bits last."""
    level, t, edges = rest ^ 1 if before else rest, before * BIT, []
    first = level

    def put(v, bits):
        nonlocal level, t
        if v != level:
            edges.append(t)
            level = v
        t += bits * BIT
    put(rest, 30)
    for c in TEXT:
        for b in [0, *(c >> k & 1 for k in range(8)), 1]:
            put(b ^ rest ^ 1, 1)
    put(rest, 30)
    if after:
        put(rest ^ 1, after)
    return Capture(10e6, t, [Channel("TX", first, np.asarray(edges, np.int64))])


@pytest.mark.parametrize("env", ENGINES, ids=lambda e: "rust" if e else "python")
@pytest.mark.parametrize("rest", [1, 0])
@pytest.mark.parametrize("before, after", [(0, 0), (0, 400), (400, 0), (0, 4000)])
def test_the_text_is_read_as_sent(env, rest, before, after):
    keep = {k: os.environ.pop(k, None) for k in (_rust.RUST_ENV, _engines.ENGINE_ENV)}
    os.environ.update(env or {_rust.RUST_ENV: "none"})
    try:
        cap = _line(rest, before, after)
        claims = decode.export(decode.analyze(cap), cap, mode="all")["claims"]
    finally:
        for k in keep:
            os.environ.pop(k, None)
            if keep[k] is not None:
                os.environ[k] = keep[k]
    assert [(c["protocol"], c["params"]["idle"]) for c in claims] == [("uart", rest)]
    assert claims[0]["verdict"] != "ambiguous"
    assert bytes(x["value"] & 0xFF for x in claims[0]["layers"]["chars"]) == TEXT


def _stream(rest: int, gap: int, data: bytes, first: int):
    """`data` sent with `gap` bits between its characters, taken from its change `first` on to 900 changes later: a
    capture begun and ended inside the stream, the line resting nowhere in it."""
    level, t, edges = rest, 0, []
    for c in data:
        for b, bits in [(0, 1), *((c >> k & 1, 1) for k in range(8)), (1, 1 + gap)]:
            if b ^ rest ^ 1 != level:
                edges.append(t)
                level ^= 1
            t += bits * BIT
    e = np.asarray(edges, np.int64)
    a, b = int(e[first]) - 5, int(e[first + 900]) + 4
    return Capture(10e6, b - a, [Channel("TX", rest ^ (first & 1), e[(e >= a) & (e < b)] - a)])


@pytest.mark.parametrize("env", ENGINES, ids=lambda e: "rust" if e else "python")
@pytest.mark.parametrize("rest", [1, 0])
@pytest.mark.parametrize("gap", [0, 1, 2, 3])
def test_a_capture_begun_inside_a_stream_is_read_as_sent(monkeypatch, env, rest, gap):
    # (it may frame at either level all the same: told by what it carries, with the baud given and without)
    for k in (_rust.RUST_ENV, _engines.ENGINE_ENV):
        monkeypatch.delenv(k, raising=False)
    for k, v in (env or {_rust.RUST_ENV: "none"}).items():
        monkeypatch.setenv(k, v)
    sent = b"".join(b"T=%d.%d C, line %d\r\n" % (20 + k % 7, k % 10, k) for k in range(60))
    for first in (300, 407):
        cap = _stream(rest, gap, sent, first)
        for hints in (None, {"pins": {"TX": {"protocol": "uart", "baud": 115200}}}):
            claims = decode.export(decode.analyze(cap, hints), cap, mode="all")["claims"]
            assert [(c["protocol"], c["params"]["idle"]) for c in claims] == [("uart", rest)], (first, hints)
            read = bytes(x["value"] & 0xFF for x in claims[0]["layers"]["chars"])
            assert len(read) > 100 and read[12:-2] in sent, (first, hints, read[:40])
