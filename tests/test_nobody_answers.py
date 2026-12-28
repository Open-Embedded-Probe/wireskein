"""A bus with nobody on the other side is read as what it is: MDIO with no PHY, SWD with no target, an SD slot with no
card. All that is on the lines is what the host asks and the pull-up's ones."""
import numpy as np
import pytest

from wireskein import decode
from wireskein._engine import gen
from wireskein._engine.swd_connect import DPIDR, SWITCH

SPEED = 1e6


def _clocked(bursts, freq=SPEED, gap=50e-6):
    """Two lines: a clock with a period for each bit, stopped between bursts, and the bits, set after its fall."""
    c, d = gen.Wave(0), gen.Wave(1)
    t, h = 1e-3, 0.5 / freq
    for bits in bursts:
        for b in bits:
            d.set(t + 0.1 * h, b)
            c.set(t + h, 1)
            c.set(t + 2 * h, 0)
            t += 2 * h
        d.set(t + h, 1)
        t += gap
    return c, d, t


def _claims(lines, t, rate=20e6):
    cap = gen.quantize(lines, rate, t + 1e-3, np.random.default_rng(1))
    return decode.export(decode.analyze(cap), cap)["claims"]


def _bits(v, n):
    return [v >> i & 1 for i in range(n - 1, -1, -1)]


def _mdio_read(phy, reg, ta=3, data=0xFFFF):
    return [1] * 32 + [0, 1, 1, 0] + _bits(phy, 5) + _bits(reg, 5) + _bits(ta, 2) + _bits(data, 16)


@pytest.mark.parametrize("asked", [[(p, 2) for p in range(8)], [(0, 1)] * 8])
def test_mdio_without_a_phy(asked):
    c, d, t = _clocked([_mdio_read(*a) for a in asked])
    (claim,) = _claims({"MDC": c, "MDIO": d}, t)
    assert (claim["protocol"], claim["verdict"]) == ("mdio", "confirmed")
    f = claim["result"]["frames"]
    assert [(x["phy"], x["reg"]) for x in f] == asked
    assert all(x["answered"] is False for x in f)


def test_a_link_s_status_polled():
    """The same register read again and again, the same value each time, is no SPI."""
    c, d, t = _clocked([_mdio_read(1, 1, 2, 0x782D)] * 20)
    (claim,) = _claims({"MDC": c, "MDIO": d}, t)
    assert (claim["protocol"], claim["verdict"]) == ("mdio", "confirmed")
    assert not any("answered" in x for x in claim["result"]["frames"])


@pytest.mark.parametrize("switch", [True, False])
@pytest.mark.parametrize("idle", [2, 8])
def test_swd_without_a_target(switch, idle):
    reset = [1] * 51
    one = (reset + SWITCH if switch else []) + reset + [0] * idle + DPIDR + [1] * 37 + [0] * 8
    c, d, t = _clocked([one] * 4)
    (claim,) = _claims({"SWCLK": c, "SWDIO": d}, t)
    assert (claim["protocol"], claim["verdict"]) == ("swd", "confirmed")
    p = claim["result"]["packets"]
    assert [(x["rnw"], x["a"], x["ack"], x["answered"]) for x in p] == [("R", 0, "NONE", False)] * 4


def test_swd_answered_at_the_second_try():
    c, d, t = _clocked([[1] * 51 + SWITCH + [1] * 51 + [0] * 8 + DPIDR + [1] * 4])
    t = gen.swd(c, d, t, [{"apndp": 0, "rnw": 1, "a": 0, "ack": 1, "data": 0x2BA01477},
                          {"apndp": 0, "rnw": 0, "a": 0, "ack": 1, "data": 0x1E},
                          {"apndp": 0, "rnw": 1, "a": 1, "ack": 1, "data": 0xF0000040},
                          {"apndp": 1, "rnw": 1, "a": 3, "ack": 1, "data": 0x24770011}], SPEED)
    (claim,) = _claims({"SWCLK": c, "SWDIO": d}, t)
    assert (claim["protocol"], claim["verdict"]) == ("swd", "confirmed")
    assert [x["ack"] for x in claim["result"]["packets"]] == ["NONE", "OK", "OK", "OK", "OK"]


@pytest.mark.parametrize("data, read", [(0x2BA01477, True), (0x2BA01476, False)])
def test_swd_s_first_read_alone(data, read):
    """A debugger that asks who is there and no more: a line reset and one read of DPIDR (whose bit 0 is 1)."""
    c, d = gen.Wave(0), gen.Wave(1)
    t = gen.swd(c, d, 1e-3, [{"apndp": 0, "rnw": 1, "a": 0, "ack": 1, "data": data}], SPEED)
    got = [(x["protocol"], x["verdict"]) for x in _claims({"SWCLK": c, "SWDIO": d}, t)]
    assert got == ([("swd", "likely")] if read else [])


SD_INIT = [(0, 0), (8, 0x1AA), (55, 0), (55, 0), (1, 0)]


def test_an_empty_sd_slot():
    c, d = gen.Wave(0), gen.Wave(1)
    t = gen.sdmmc(c, d, 1e-3, [gen.sd_frame(1, *x) for x in SD_INIT], 400e3)
    (claim,) = _claims({"CLK": c, "CMD": d}, t)
    assert (claim["protocol"], claim["verdict"]) == ("sdmmc", "confirmed")
    f = claim["result"]["frames"]
    assert [(x["index"], x["arg"], x["answered"]) for x in f] == [(*x, False) for x in SD_INIT]


def test_an_sd_card_on_spi_is_no_cmd_line():
    """The same commands on MOSI, a select around each."""
    c, d, s = gen.Wave(0), gen.Wave(1), gen.Wave(1)
    t = 1e-3
    for x in SD_INIT:
        s.set(t - 2e-6, 0)
        t = gen.sdmmc(c, d, t, [gen.sd_frame(1, *x)], 400e3)
        s.set(t + 2e-6, 1)
        t += 20e-6
    assert [x["protocol"] for x in _claims({"CLK": c, "MOSI": d, "CS": s}, t)] == ["spi"]


def test_a_1_wire_master_no_device_answers():
    """A conversion started and the scratchpad read on a line with no sensor: all it reads is ones."""
    w, t = gen.Wave(1), 1e-3
    for data in (b"\xcc\x44", b"\xcc\xbe" + b"\xff" * 9) * 2:
        t = gen.onewire(w, t, data, presence=False) + 5e-3
    (claim,) = _claims({"DQ": w}, t, 1e6)
    assert (claim["protocol"], claim["verdict"]) == ("onewire", "confirmed")
    assert [x["presence"] for x in claim["result"]["resets"]] == [False] * 4


def _sd_on_spi(select, answers, block):
    """An SD card brought up on SPI: each command's 6 bytes between fillers, the R1 on MISO, then a block's read."""
    r = np.random.default_rng(3)
    c, mo, mi, cs = gen.Wave(0), gen.Wave(1), gen.Wave(1), gen.Wave(1)
    t = 1e-3
    asks = ((0, 0), (8, 0x1AA), (55, 0), (41, 1 << 30), (55, 0), (41, 1 << 30), (58, 0), (16, 512), (17, 0))
    for i, arg in asks:
        ask = np.packbits(np.array(gen.sd_frame(1, i, arg), np.uint8)).tobytes()
        out, back = b"\xff" + ask + b"\xff" * 6, b"\xff" * 8 + b"\x01" + b"\xff" * 4
        if block and i == 17:
            out += b"\xff" * 515
            back += b"\xfe" + r.integers(0, 256, 512, dtype=np.uint8).tobytes() + b"\x12\x34"
        t = gen.spi(c, mo, mi, cs, t, [(out, back)], 4e5, 0) + 20e-6
    lines = {"SCK": c, "MOSI": mo, **({"MISO": mi} if answers else {}), **({"CS": cs} if select else {})}
    return lines, t


@pytest.mark.parametrize("select", [True, False])
@pytest.mark.parametrize("answers", [True, False])
@pytest.mark.parametrize("block", [True, False])
def test_a_card_on_spi_is_no_other_bus(select, answers, block):
    """Whatever of its lines is captured: no empty SD slot (it goes on past what a host asks one), no SWD in its
    commands, no TDM whose sync is the card's answers."""
    lines, t = _sd_on_spi(select, answers, block)
    claims = _claims(lines, t, 10e6)
    assert [c["protocol"] for c in claims] == ["spi"]


@pytest.mark.parametrize("length", [3, 6, 32])
@pytest.mark.parametrize("mode", [0, 3])
def test_a_bus_s_clock_alone_is_no_led_string(length, mode):
    """A clock of 1 MHz, 24 bits a transfer (or as many times that): high for half of its period, no dark string's."""
    c, d = gen.Wave(mode >> 1), gen.Wave(0)
    t = gen.spi(c, d, None, None, 1e-3, [(bytes(length), bytes(length))] * 12, 1e6, mode, gap=50e-6)
    assert _claims({"SCK": c}, t, 24e6) == []
