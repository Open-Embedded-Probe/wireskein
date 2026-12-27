"""A character display (an HD44780) behind an I2C port expander: its commands and its text. Waveforms made here."""
import numpy as np
import pytest

from wireskein import decode
from wireskein._engine import gen, lcd


def port(bytes_, init=True, light=8, together=False):
    """The expander's writes: each half of a byte put out, then with E high, then with E low."""
    out = []

    def half(n, rs):
        p = n << 4 | light | rs
        out.extend([[p, p | 4, p]] if together else [[p], [p | 4], [p]])
    if init:
        for n in (3, 3, 3, 2):
            half(n, 0)
    for rs, b in bytes_:
        half(b >> 4, rs)
        half(b & 15, rs)
    return out


def text(s):
    return [(1, b) for b in s.encode("latin1")]


SAID = [(0, 0x28), (0, 0x0C), (0, 0x01), (0, 0x06), (0, 0x80), *text("Temp 21.5\xdfC"), (0, 0xC4), *text("Hello")]


def bus(writes, addr=0x27, others=()):
    scl, sda, t = gen.Wave(1), gen.Wave(1), 0.1e-3
    for w in writes:
        t = gen.i2c(scl, sda, t, [{"addr": addr, "rw": "write", "bytes": bytes(w)}], 100e3)
    for o in others:
        t = gen.i2c(scl, sda, t, [o], 100e3)
    cap = gen.quantize({"SCL": scl, "SDA": sda}, 4e6, t + 0.1e-3, np.random.default_rng(2))
    (c,) = decode.export(decode.analyze(cap), cap, "all")["claims"]
    assert (c["protocol"], c["verdict"]) == ("i2c", "confirmed")
    return [d for d in c["layers"].get("devices", []) if d["level"] == "identified"]


@pytest.mark.parametrize("together", [False, True], ids=["one by one", "together"])
def test_what_the_display_is_sent(together):
    (d,) = bus(port(SAID, together=together), others=[{"addr": 0x48, "rw": "write", "bytes": b"\0"}])
    assert d["device"] == "HD44780" and d["evidence"]["address"] == 0x27 and d["evidence"]["unknown_commands"] == 0
    assert [m["text"] for m in d["messages"]] == [
        "8 data lines, 1 row"] * 3 + [
        "4 data lines, 1 row", "4 data lines, 2 rows", "display on", "clear", "text goes right", "row 1, column 1",
        '"Temp 21.5\u00b0C"', "row 2, column 5", '"Hello"']


def test_begun_between_the_halves_of_a_byte():
    writes = port(text("the quick brown fox"), init=False)
    (d,) = bus(writes[3:])
    assert [m["text"] for m in d["messages"]] == ['"he quick brown fox"']


def test_a_drawn_character_and_the_rows_of_a_larger_display():
    said = [(0, 0x48), *[(1, b) for b in (0, 10, 31, 31, 14, 4, 0, 0)], (0, 0x94), (1, 1), (0, 0xD4), *text("ok")]
    (d,) = bus(port(said))
    assert [m["text"] for m in d["messages"]][4:] == [
        "character 1 drawn", "pixels", "row 3, column 1", '"<01>"', "row 4, column 1", '"ok"']


def test_a_port_that_works_no_display():
    rng = np.random.default_rng(3)
    tx = [{"rw": "write", "addr": 0x27, "addr_ack": True, "bytes": [int(b)], "s": k, "end": k + 1}
          for k, b in enumerate(rng.integers(0, 256, 200))]
    assert lcd.read(tx) is None
    assert lcd.read([{**t, "bytes": [1 << k % 8]} for k, t in enumerate(tx)]) is None
