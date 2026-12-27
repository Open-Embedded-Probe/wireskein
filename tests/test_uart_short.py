"""A word or two alone on a UART's line at 8N1: read as sent. A few characters fit a length of fewer bits by chance as
well ("AT\\r\\n" was read as five characters of six bits)."""
import importlib.util
import os

import numpy as np
import pytest

from wireskein import _engines, _rust, decode
from wireskein._engine.model import Capture, Channel

HAS_CORE = importlib.util.find_spec("wireskein._core") is not None
ENGINES = [{}, {_engines.ENGINE_ENV: "rust"}] if HAS_CORE else [{}]
BIT = 87


def _claims(env, text: bytes, bits: int = 8, gap: int = 0):
    """`text` once in characters of `bits` data bits and no parity, `gap` bits of rest after each."""
    level, t, edges = 1, 20 * BIT, []
    for c in text:
        for b in [0, *(c >> k & 1 for k in range(bits)), 1]:
            if b != level:
                edges.append(t)
                level = b
            t += BIT
        t += gap * BIT
    cap = Capture(10e6, t + 20 * BIT, [Channel("TX", 1, np.asarray(edges, np.int64))])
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
@pytest.mark.parametrize("text", [b"AT\r\n", b"OK\r\n", b"42\r\n", b"hello\n", b"ERROR\r\n"])
def test_a_word_is_read_at_8n1(env, text):
    (c,) = _claims(env, text)
    assert (c["protocol"], c["params"]["L"]) == ("uart", 10)
    assert bytes(x["value"] for x in c["layers"]["chars"]) == text


@pytest.mark.parametrize("env", ENGINES, ids=lambda e: "rust" if e else "python")
def test_seven_bits_and_a_rest_are_no_eight(env):
    (c,) = _claims(env, b"seven bits, no parity, a rest after each\r\n", bits=7, gap=3)
    assert (c["protocol"], c["params"]["L"]) == ("uart", 9)


@pytest.mark.parametrize("env", ENGINES, ids=lambda e: "rust" if e else "python")
def test_a_meters_lines_of_zeros_are_text(env):
    (c,) = _claims(env, b"000000;80:0\r\n" * 5)     # two values are most of it, and it is five whole lines
    assert (c["protocol"], c["params"]["L"], c["verdict"]) == ("uart", 10, "confirmed")
