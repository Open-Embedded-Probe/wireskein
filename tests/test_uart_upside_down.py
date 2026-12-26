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
