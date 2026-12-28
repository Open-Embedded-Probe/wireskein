"""An SWD target drives its ACK and read data on the rising edge of SWCLK that clocks them out, and the host reads
each bit on the next rising edge; captured at a few samples a bit, the target's change falls on the rising edge's
own sample. The value latched there is the one before (an STLink's SWD: 47 of 183 requests read, its ACKs and
parities off by a bit). Waveforms made here."""
import numpy as np
import pytest

from wireskein import decode
from wireskein._engine import gen
from wireskein._engine.model import Capture, Channel
from wireskein._engine.swd_connect import SWITCH

RATE = 8e6


def test_target_bits_changing_on_the_rising_edge_are_read_before_it():
    rng = np.random.default_rng(5)
    packets = [{"apndp": int(rng.integers(0, 2)), "rnw": int(rng.integers(0, 2)), "a": int(rng.integers(0, 4)),
                "ack": 1, "data": int(rng.integers(0, 2 ** 32))} for _ in range(40)]
    clk, dio = gen.Wave(0), gen.Wave(1)
    end = gen.swd(clk, dio, 10e-6, packets, 1e6, target_on_rise=True)
    cap = gen.quantize({"SWCLK": clk, "SWDIO": dio}, RATE, end + 20e-6, rng)
    ex = decode.export(decode.analyze(cap), cap, mode="final", depth="frames")
    (c,) = [c for c in ex["claims"] if c["protocol"] == "swd"]
    got = [(p["rnw"], p["ack"], p.get("data")) for p in c["result"]["packets"]]
    assert got == [("R" if p["rnw"] else "W", "OK", p["data"]) for p in packets]


def lines(bits, targets, clock):
    """The bits as samples: `clock` (low, high) samples of each SWCLK period; the host's bits change at SWCLK's fall,
    the target's at the rise before."""
    clk, dio, t, level, high = [], [], 40, 1, 0
    for k, (b, target) in enumerate(zip(bits, targets)):
        at = t - (high if target else 0)
        low, high = clock(k)
        if b != level:
            dio.append(at)
            level = b
        clk += [t + low, t + low + high]
        t += low + high
    ends = [Channel("SWCLK", 0, np.array(clk)), Channel("SWDIO", 1, np.array(dio))]
    return Capture(RATE, t + 200, ends)


def connection(n, rng, idle=8):
    """A debugger's connection: a line reset, the switch from JTAG, a line reset, DPIDR read, then n - 1 packets."""
    bits, targets, want = [], [], []

    def out(b, target=False):
        bits.extend(b)
        targets.extend([target] * len(b))

    out([1] * 52 + SWITCH + [1] * 52 + [0] * 8)
    for k in range(n):
        ap, rnw, a = (0, 1, 0) if k == 0 else (int(x) for x in rng.integers(0, [2, 2, 4]))
        data = 0x2BA01477 if k == 0 else int(rng.integers(0, 2 ** 32))
        word = [data >> i & 1 for i in range(32)]
        word.append(sum(word) & 1)
        head = [ap, rnw, a & 1, a >> 1]
        out([1, *head, sum(head) & 1, 0, 1, 1])
        out([1, 0, 0], True)
        if rnw:
            out(word, True)
            out([1])
        else:
            out([1, *word])
        out([0] * idle)
        want.append(("R" if rnw else "W", "OK", data))
    return bits, targets, want


def packets(cap):
    ex = decode.export(decode.analyze(cap), cap, mode="final", depth="frames")
    c = ex["claims"][0]
    return c["protocol"], c["verdict"], [(p["rnw"], p["ack"], p.get("data")) for p in c["result"]["packets"]]


# an ST-Link's clock at 8 MS/s: lows of a sample or two, highs of three or four; an FTDI adapter's at 4 MS/s: two and
# two, now and then a sample more; a slow clock
CLOCKS = {"short lows": lambda k: (1 + (k % 5 in (1, 3)), 3 + (k % 7 in (2, 5))),
          "two and two": lambda k: (2, 2 + (k % 25 == 7)),
          "slow": lambda k: (20, 20)}


@pytest.mark.parametrize("clock", CLOCKS)
def test_the_host_changes_at_the_fall_and_the_target_at_the_rise(clock):
    bits, targets, want = connection(40, np.random.default_rng(8))
    assert packets(lines(bits, targets, CLOCKS[clock])) == ("swd", "confirmed", want)


@pytest.mark.parametrize("clock", CLOCKS)
def test_a_connection_of_one_packet(clock):
    bits, targets, want = connection(1, np.random.default_rng(8))
    assert packets(lines(bits, targets, CLOCKS[clock])) == ("swd", "confirmed", want)


@pytest.mark.parametrize("clock", CLOCKS)
def test_the_same_connection_again(clock):
    """A debugger that connects again and again, one packet each time."""
    bits, targets, want = (x * 3 for x in connection(1, np.random.default_rng(8)))
    assert packets(lines(bits, targets, CLOCKS[clock])) == ("swd", "confirmed", want)
