"""MDIO (an Ethernet PHY's management, IEEE 802.3 clauses 22 and 45), declared in decl/mdio.toml. A clause 22 frame
is 64 clocks, eight whole SPI words: the SPI reading of the same bits is no rival to it. Waveforms made here."""
import numpy as np

from wireskein import decode
from wireskein._engine import gen

RATE = 20e6


def _read(frames, freq=1e6, rate=RATE):
    mdc, md = gen.Wave(0), gen.Wave(1)
    end = gen.mdio(mdc, md, 10e-6, frames, freq)
    cap = gen.quantize({"MDC": mdc, "MDIO": md}, rate, end + 10e-6, np.random.default_rng(0))
    ex = decode.export(decode.analyze(cap), cap, mode="final", depth="frames")
    return [c for c in ex["claims"] if c["verdict"] in ("confirmed", "likely")]


def test_clause_22_reads_and_writes():
    rng = np.random.default_rng(1)
    frames = [{"op": int(rng.choice([1, 2])), "phy": 1, "reg": int(rng.integers(0, 32)), "data": int(rng.integers(0, 2 ** 16))}
              for _ in range(12)]
    (c,) = _read(frames)
    assert c["protocol"] == "mdio" and c["verdict"] == "confirmed"
    assert [(f["op"], f["phy"], f["reg"], f["data"]) for f in c["result"]["frames"]] == \
        [("W" if f["op"] == 1 else "R", f["phy"], f["reg"], f["data"]) for f in frames]


def test_a_phy_s_registers_at_few_samples_a_period():
    """The controller's bits change as MDC falls, the PHY's as it rises: as many here as there."""
    rng = np.random.default_rng(4)
    frames = [{"op": 2, "phy": 1, "reg": k, "data": int(rng.integers(0, 2 ** 16))} for k in range(32)]
    (c,) = _read(frames, 2e6, 12e6)
    assert c["protocol"] == "mdio"
    assert [(f["reg"], f["data"]) for f in c["result"]["frames"]] == [(f["reg"], f["data"]) for f in frames]


def test_clause_45():
    frames = []
    for k in range(6):
        frames += [{"clause": 45, "op": 0, "phy": 0, "dev": 1, "data": 0xA016 + k},
                   {"clause": 45, "op": 3, "phy": 0, "dev": 1, "data": 2 * k}]
    (c,) = _read(frames)
    assert c["protocol"] == "mdio"
    assert [(f["op"], f["dev"], f["data"]) for f in c["result"]["frames"]] == \
        [({0: "ADDR", 3: "R"}[f["op"]], f["dev"], f["data"]) for f in frames]


def test_clause_45_addresses_followed():
    """A read and its address: ADDR sets a device's register address, a read-and-increment steps it after reading
    (sigrok's mdio shows 8001, 8002, ... so)."""
    frames = [{"clause": 45, "op": 0, "phy": 0, "dev": 1, "data": 0x8000}]
    frames += [{"clause": 45, "op": 2, "phy": 0, "dev": 1, "data": 0x10 + k} for k in range(5)]
    frames += [{"clause": 45, "op": 0, "phy": 0, "dev": 3, "data": 0x0020},
               {"clause": 45, "op": 1, "phy": 0, "dev": 3, "data": 0x1234},
               {"clause": 45, "op": 3, "phy": 0, "dev": 1, "data": 0x55}]
    (c,) = _read(frames)
    got = [(f["op"], f["dev"], f.get("addr")) for f in c["result"]["frames"] if f["op"] != "ADDR"]
    assert got == [("RINC", 1, 0x8000 + k) for k in range(5)] + [("W", 3, 0x20), ("R", 1, 0x8005)]


def test_a_clock_stopped_now_and_then_is_no_mdio():
    """Beside a clock that runs on, another that stops for a while and goes on: once in a while its bits are a frame's."""
    rng, half = np.random.default_rng(8), 0.5e-6
    mdc, other, t = gen.Wave(0), gen.Wave(1), 10e-6

    def bits(n):
        return rng.integers(0, 2, n).tolist()
    runs = [[1] * 32 + [0, 1, 1, 0] + bits(10) + [1, 0] + bits(16) + [1] * 8 if k % 12 == 6 else
            [1] * int(rng.integers(3, 60)) + bits(40) for k in range(80)]
    for b in (b for r in runs for b in r):
        other.set(t, b)
        mdc.set(t + half, 1)
        mdc.set(t + 2 * half, 0)
        t += 2 * half
    cap = gen.quantize({"CLK": mdc, "GATED": other}, RATE, t + 10e-6, rng)
    ex = decode.export(decode.analyze(cap), cap)
    assert "mdio" not in [c["protocol"] for c in ex["claims"] if c["verdict"] in ("confirmed", "likely")]
