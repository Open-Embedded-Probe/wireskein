"""An item the recording ends within (a LIN frame, a DCC packet, an LED strip's data ...) is told as cut (`complete:
false`): no error of the line's, nor a short one; one that is wrong in the middle stays an error. Both engines."""
from dataclasses import replace

import numpy as np
import pytest
import test_cut_recordings as made

from wireskein import _engines, decode
from wireskein._engine import gen

KINDS = {"lin": "frames", "dali": "frames", "dcc": "packets", "usb_pd": "packets", "sent": "messages",
         "dmx512": "packets", "rgb_led": "frames", "ir_nec": "frames", "swim": "transactions", "onewire": "resets"}


def some(rng, n):
    return bytes(int(x) for x in rng.integers(0, 256, n))


def dmx512(rng):
    w = gen.Wave(1)
    return {"D": w}, gen.dmx(w, 1e-3, [some(rng, 24) for _ in range(8)]), 2e6


def rgb_led(rng):
    w, t = gen.Wave(0), 1e-4
    for _ in range(8):
        t = gen.rgb_led(w, t, some(rng, 24))
    return {"D": w}, t, 20e6


def ir_nec(rng):
    w = gen.Wave(1)
    return {"D": w}, gen.nec(w, 1e-3, [{"addr": 4, "cmd": x} for x in some(rng, 6)], None), 1e6


def swim(rng):
    w = gen.Wave(1)
    ops = [{"cmd": ("WOTF", "ROTF")[i & 1], "addr": 0x5000 + i, "data": some(rng, 3)} for i in range(8)]
    return {"D": w}, gen.swim(w, 1e-4, ops), 24e6


BUSES = {b.__name__: b for b in (*made.BUSES, dmx512, rgb_led, ir_nec, swim)}


@pytest.fixture(params=["none", "rust"])
def engine(request, monkeypatch):
    if request.param == "rust":
        if not _engines._rust.built():
            pytest.skip("the Rust core is not built")
        monkeypatch.delenv("WIRESKEIN_RUST", raising=False)
    else:
        monkeypatch.setenv("WIRESKEIN_RUST", "none")
    return request.param


def items(cap, kind):
    claims = decode.export(decode.analyze(cap, hints={"protocols": [kind]}), cap)["claims"]
    return next((c["result"][KINDS[kind]] for c in claims if c["protocol"] == kind), [])


def sent(kind):
    # (with another seed a LIN frame's byte before the cut may be the checksum of those before it: one in 128)
    rng = np.random.default_rng(4)
    waves, end, rate = BUSES[kind](rng)
    return gen.quantize(waves, rate, end + 1e-3, rng)


@pytest.mark.parametrize("kind", KINDS)
def test_what_the_end_cuts_is_no_error(kind, engine):
    cap = sent(kind)
    whole = {x["s"]: x for x in items(cap, kind)}
    assert whole and not any(x.get("ok") is False or x.get("complete") is False for x in whole.values())
    cuts = 0
    for q in np.linspace(0.6, 0.97, 9):
        got = items(made.cut(cap, 0, int(cap.n_samples * q)), kind)
        assert got, q
        assert not [x for x in got if x.get("ok") is False or x.get("error")], q
        for x in got[:-1]:
            assert x == whole[x["s"]], q
        last = got[-1]
        if last.get("complete") is False:
            cuts += 1
            assert "ok" not in last and "answered" not in last and "crc" not in last and "cmd_ok" not in last, q
        elif kind == "onewire" and last["data"] != whole[last["s"]]["data"]:
            # (cut between two bytes: nothing on the line says that more follow)
            assert whole[last["s"]]["data"].startswith(last["data"]) and last["presence"], q
        else:
            assert last == whole[last["s"]], q
    assert cuts, "none of the places cut an item"


def test_a_lin_frame_wrong_long_before_the_end_stays_an_error(engine):
    w = gen.Wave(1)
    frames = [(0x12, bytes([1, 2, 3, 4])), (0x21, bytes([5, 6])), (0x12, bytes([4, 3, 2, 1]))]
    end = gen.lin(w, 1e-3, frames)
    cap = gen.quantize({"D": w}, 1e6, end + 20e-3, np.random.default_rng(1))
    # (its last character left out: the line high from there on)
    (ch,) = cap.channels
    e = np.asarray(ch.edges, np.int64)
    e = e[e < e[-1] - int(9.5e6 / 19200)]
    cap = replace(cap, channels=[replace(ch, edges=e if len(e) % 2 == 0 else e[:-1])])
    got = items(cap, "lin")
    assert [x["ok"] for x in got] == [True, True, False]


def test_a_1_wire_reset_at_the_end_is_not_unanswered(engine):
    w, t = gen.Wave(1), 1e-3
    for data in (b"\xcc\x44", b"\xcc\xbe\x91\x01\x4b\x46\x7f\xff\x0f\x10\x25", b"\xcc\x44"):
        last, t = t, gen.onewire(w, t, data) + 1e-3
    cap = gen.quantize({"DQ": w}, 1e6, t, np.random.default_rng(1))
    for after, told in ((20e-6, None), (90e-6, None), (490e-6, True)):
        end = int((last + 500e-6 + after) * 1e6)
        doc = decode.export(decode.analyze(made.cut(cap, 0, end)), cap)
        (bus,) = (c for c in doc["claims"] if c["protocol"] == "onewire")
        reset = bus["result"]["resets"][-1]
        assert reset.get("presence") is told, after
        assert (reset.get("complete") is False) is (told is None), after
        assert "no device" not in reset.get("text", ""), after
