"""Digital calipers (caliper.rs): 24 bits, six nibbles, the lowest bit first; Mitutoyo's Digimatic. Waveforms made here,
by the two formats as they are told."""
import numpy as np
import pytest

from wireskein import _engines, decode
from wireskein._engine.model import Capture, Channel

pytestmark = pytest.mark.skipif(not _engines._rust.built(), reason="the Rust core's alone")


@pytest.fixture(autouse=True)
def _rust_core(monkeypatch):
    monkeypatch.delenv("WIRESKEIN_RUST", raising=False)
    monkeypatch.setenv(_engines.ENGINE_ENV, "rust")


def bits24(value, inch=False):
    n = abs(value) | (value < 0) << 20 | inch << 23
    return [n >> k & 1 for k in range(24)]


def digimatic(digits, places, inch=False, sign=0):
    return [d >> k & 1 for d in [15] * 4 + [sign, *digits, places, int(inch)] for k in range(4)]


def _cap(sent, up=1, apart=190, every=72_000):
    """At 1 MS/s: the clock rests high and is low for 130 us a bit, the data set 25 us before it comes back."""
    clk, dat, level = [], [], 1
    for i, bits in enumerate(sent):
        t = 20_000 + every * i
        for k, b in enumerate([*bits, None]):
            if b is None:
                b, at = 1, t + 500      # (the data line back to where it rests)
            else:
                clk += [t, t + 130]
                at = t + 105
                t += 180 + (apart if k % 4 == 3 else 0)
            if b != level:
                dat.append(at)
                level = b
    n = 20_000 + every * len(sent)
    lines = [Channel(name, up, np.array(e, np.int64)) for name, e in (("CLK", clk), ("DATA", dat))]
    return Capture(1e6, n, lines, {})


def _claims(cap):
    return [c for c in decode.export(decode.analyze(cap), cap)["claims"] if c["verdict"] in ("confirmed", "likely")]


@pytest.mark.parametrize("up", [1, 0])
def test_a_calipers_readings(up):
    sent = [12345, 12345, -12345, 0, 7]
    (c,) = _claims(_cap([bits24(v) for v in sent], up))
    assert (c["protocol"], c["verdict"], c["roles"]) == ("caliper", "confirmed", {"clk": "CLK", "data": "DATA"})
    texts = [r["text"] for r in c["result"]["readings"]]
    assert texts == ["123.45 mm", "123.45 mm", "-123.45 mm", "0.00 mm", "0.07 mm"]
    assert [r["value"] for r in c["result"]["readings"]] == [v / 100 for v in sent]
    assert c["params"].get("inverted", False) is (up == 0)


def test_inches():
    (c,) = _claims(_cap([bits24(v, True) for v in (1111, -1, 2000)]))
    assert [r["text"] for r in c["result"]["readings"]] == ["0.5555 in", "-0.0005 in", "1.0000 in"]


def test_a_digimatic():
    sent = [digimatic([0, 0, 1, 2, 3, 4], 2), digimatic([0, 0, 5, 5, 5, 5], 4, True, 8)]
    (c,) = _claims(_cap(sent, apart=0))
    assert c["params"]["format"] == "digimatic"
    assert [(r["value"], r["unit"], r["text"]) for r in c["result"]["readings"]] == \
        [(12.34, "mm", "12.34 mm"), (-0.5555, "in", "-0.5555 in")]


def test_three_bytes_of_an_spi_are_none():
    assert all(c["protocol"] != "caliper" for c in _claims(_cap([bits24(v) for v in range(0, 5000, 500)], apart=0)))
    # (nor bits a caliper never sets)
    assert all(c["protocol"] != "caliper" for c in _claims(_cap([bits24(v | 1 << 21) for v in range(0, 5000, 500)])))


def test_by_hand(tmp_path):
    decode._save(tmp_path / "a.wireskein", _cap([bits24(v) for v in (1, 2, 3)]))
    spec = {"buses": [{"protocol": "caliper", "pins": {"clk": "CLK", "data": "DATA"}}]}
    (b,) = decode.decode_file(tmp_path / "a.wireskein", spec)["parts"][0]["buses"]
    assert [r["value"] for r in b["result"]["readings"]] == [0.01, 0.02, 0.03]
