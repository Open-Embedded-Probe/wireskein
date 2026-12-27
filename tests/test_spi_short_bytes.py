"""A few bytes on an SPI with no select, sent by a program with a short rest after each: an AVR's programmer reads a
fuse with one command of four bytes, its clock resting 3.6 half periods between them - under the pause a transfer's end
is told by, so there was no transfer at all. Waveforms made here."""
import numpy as np
import pytest

from wireskein import decode
from wireskein._engine.model import Capture, Channel

HALF = 35


def programmer(commands, rest):
    """Commands of four bytes, each with its answer: MOSI and MISO change at SCK's fall."""
    k, o, i, t = [], [], [], 1000
    level = {"o": 1, "i": 0}
    for command, answer in commands:
        for a, b in zip(command, answer):
            for n in range(7, -1, -1):
                for line, name, v in ((o, "o", a >> n & 1), (i, "i", b >> n & 1)):
                    if v != level[name]:
                        line.append(t)
                        level[name] = v
                k += [t + HALF, t + 2 * HALF]
                t += 2 * HALF
            t += rest
    lines = [Channel("SCK", 0, np.array(k)), Channel("MOSI", 1, np.array(o)), Channel("MISO", 0, np.array(i))]
    return Capture(8e6, t + 2000, lines)


@pytest.mark.parametrize("rest", [60, 90])
def test_a_command_of_four_bytes_is_read(rest):
    cap = programmer([(b"\x58\x00\x00\x00", b"\x00\x58\x00\x3f")], rest)
    (c,) = decode.export(decode.analyze(cap), cap, mode="final", depth="frames")["claims"]
    assert c["protocol"] == "spi" and c["roles"]["clk"] == "SCK"
    assert sorted(v for r, v in c["roles"].items() if r != "clk") == ["MISO", "MOSI"]


def test_a_rest_of_less_than_a_clock_after_each_byte():
    """A controller that sends word by word, 2.5 half periods between them: 256 bytes were one transfer standing alone,
    and nothing was said (a public recording that counts)."""
    sent = bytes(range(256))
    cap = programmer([(sent[k:k + 4], sent[k:k + 4][::-1]) for k in range(0, 256, 4)], 50)
    (c,) = decode.export(decode.analyze(cap), cap, mode="final", depth="frames")["claims"]
    assert c["protocol"] == "spi" and c["verdict"] == "confirmed" and c["roles"]["clk"] == "SCK"
