"""A capture begun inside an SPI transfer: its first bits went before the capture, so its bytes are counted from its
end - counted from the first bit seen, a transfer of text read as other bytes, and a card's command was made of them.
Waveforms made here."""
import numpy as np
import pytest

from wireskein import decode
from wireskein._engine.model import Capture, Channel

HALF = 25
TEXT = b"Kein sample is lost, whatever the bit"
MORE = [b"\x9f\x00\x00\x00", b"\x03\x00\x10\x00 and one more", b"\x05\x00"]


def bus(transfers, rest=2000):
    """The transfers on SCK, MOSI, MISO and CS (low while one goes on), and each one's rises."""
    k, o, i, c, rises, t = [], [], [], [], [], 1000
    level = {"o": 0, "i": 0}
    for sent in transfers:
        c.append(t)
        t += 2 * HALF
        rises.append([])
        for a in sent:
            for n in range(7, -1, -1):
                for line, name, v in ((o, "o", a >> n & 1), (i, "i", (a ^ 0x5A) >> n & 1)):
                    if v != level[name]:
                        line.append(t)
                        level[name] = v
                k += [t + HALF, t + 2 * HALF]
                rises[-1].append(t + HALF)
                t += 2 * HALF
        t += HALF
        c.append(t)
        t += rest
    return {"SCK": (0, k), "MOSI": (0, o), "MISO": (0, i), "CS": (1, c)}, rises, t


def cut(transfers, bits, select=True):
    """The capture begun after so many bits of the first transfer."""
    lines, rises, end = bus(transfers)
    a = rises[0][bits] - 5
    out = []
    for name, (first, edges) in lines.items():
        e = np.array(edges)
        gone = int(np.searchsorted(e, a))
        if name != "CS" or select:
            out.append(Channel(name, first ^ (gone & 1), e[gone:] - a))
    return Capture(10e6, end - a, out), [r - a for r in rises[0]]


def read(cap, hints=None):
    (c,) = decode.export(decode.analyze(cap, hints), cap, mode="all", depth="frames")["claims"]
    assert c["protocol"] == "spi", c
    return c


@pytest.mark.parametrize("select", [True, False])
@pytest.mark.parametrize("bits", [1, 13, 30, 47])
def test_the_bytes_are_counted_from_its_end(bits, select):
    cap, rises = cut([TEXT, *MORE], bits, select)
    layers = read(cap)["layers"]
    whole = -(-bits // 8)           # the bytes the capture cut or missed
    first, *others = layers["transfers"]
    assert bytes.fromhex(first["MOSI"]) == TEXT[whole:]
    assert bytes.fromhex(first["MISO"]) == bytes(b ^ 0x5A for b in TEXT[whole:])
    assert (first["s"], first["e"]) == (rises[8 * whole], rises[-1])
    assert [bytes.fromhex(t["MOSI"]) for t in others] == MORE
    words = [w for w in layers["words"] if w["pin"] == "MOSI"]
    assert bytes(w["value"] for w in words) == TEXT[whole:] + b"".join(MORE)
    assert words[0]["s"] == rises[8 * whole]


def test_whole_bytes_missed_move_nothing():
    """Whole bytes gone before the capture: nothing to move."""
    cap, rises = cut([TEXT, *MORE], 16)
    first = read(cap)["layers"]["transfers"][0]
    assert (bytes.fromhex(first["MOSI"]), first["s"]) == (TEXT[2:], rises[16])


def test_words_of_the_bits_given():
    """Words of 16 bits, where the hints say so."""
    cap, rises = cut([TEXT[:36], *MORE], 21)
    hints = {"buses": [{"protocol": "spi", "pins": {"clk": "SCK", "cs": "CS", "mosi": "MOSI", "miso": "MISO"},
                        "params": {"word_bits": 16}}]}
    layers = read(cap, hints)["layers"]
    assert bytes.fromhex(layers["transfers"][0]["MOSI"]) == TEXT[4:36]
    assert layers["transfers"][0]["s"] == rises[32]
    first = next(w for w in layers["words"] if w["pin"] == "MOSI")
    assert (first["value"], first["s"]) == (int.from_bytes(TEXT[4:6], "big"), rises[32])
