"""SD commands in SPI mode on the bus between a host (the DUT) and a card."""

import numpy as np
import pytest

from wireskein import _fileformat as fileformat
from wireskein import decode, verify
from wireskein._engine import fileio, gen, periph
from wireskein.runlog import sd_spi


def _cmd(idx, arg, crc=None):
    b = bytes([0x40 | idx]) + arg.to_bytes(4, "big")
    return b + bytes([(periph.crc7(b) << 1 | 1) if crc is None else crc])


def _exchange(steps):
    """(mosi, miso) of the steps (host bytes, card bytes), the shorter side filled with 0xFF."""
    mo, mi = bytearray(), bytearray()
    for host, card in steps:
        n = max(len(host), len(card))
        mo += host.ljust(n, b"\xff")
        mi += card.ljust(n, b"\xff")
    return bytes(mo), bytes(mi)


def _cap(steps, rest=0.0):
    clk, mosi, miso, cs = gen.Wave(0), gen.Wave(1), gen.Wave(1), gen.Wave(1)
    mo, mi = _exchange(steps)
    end = gen.spi(clk, mosi, miso, cs, 5e-6, [(mo, mi)], 2e6, rest=rest)
    return gen.quantize({"SCK": clk, "MOSI": mosi, "MISO": miso, "CS": cs}, 20e6, end + 5e-6,
                        np.random.default_rng(0))


BLOCK = bytes(range(256)) * 2
INIT = [(_cmd(0, 0), b""), (b"\xff", b"\x01"),
        (_cmd(8, 0x1AA), b""), (b"\xff" * 5, b"\x01\x00\x00\x01\xaa"),
        (_cmd(55, 0, 0x01), b""), (b"\xff", b"\x01"), (_cmd(41, 0x40000000, 0x01), b""), (b"\xff", b"\x00"),
        (_cmd(58, 0, 0x01), b""), (b"\xff" * 5, b"\x00\xc0\xff\x80\x00"),
        (_cmd(17, 0, 0x01), b""), (b"\xff" * 2, b"\xff\x00"), (b"\xff" * 3, b"\xff\xff\xfe"),
        (b"\xff" * 514, BLOCK + periph.crc16(BLOCK).to_bytes(2, "big"))]


def test_init_and_a_block_read():
    cap = _cap(INIT)
    want = [{"cmd": 0, "r1": 1}, {"cmd": 8, "arg": 0x1AA, "r1": 1, "resp": "000001aa"}, {"cmd": 55},
            {"acmd": 41, "r1": 0}, {"cmd": 58, "resp": "c0ff8000"}, {"cmd": 17, "r1": 0, "data": [BLOCK.hex()]}]
    ok, got, why = verify._judge(cap, sd_spi("SCK", "MOSI", "MISO", "CS", want), {"SCK", "MOSI", "MISO", "CS"})
    assert ok is True, why
    assert [c["cmd"] for c in got["commands"]] == [0, 8, 55, 41, 58, 17] and got["commands"][3]["acmd"]
    ok, _, why = verify._judge(cap, sd_spi("SCK", "MOSI", "MISO", "CS", mode=None), {"SCK", "MOSI", "MISO", "CS"})
    assert ok is True, why


def test_a_bad_cmd8_crc_and_no_answer():
    cap = _cap([(_cmd(0, 0), b""), (b"\xff", b"\x01"), (_cmd(8, 0x1AA, 0x01), b""), (b"\xff" * 12, b"")])
    ok, _, why = verify._judge(cap, sd_spi("SCK", "MOSI", "MISO", "CS"), {"SCK", "MOSI", "MISO", "CS"})
    assert ok is False and "CMD8" in why and "CRC7" in why and "no R1" in why, why


def test_a_block_write_with_its_data_response():
    blk = bytes(512)
    mo = _cmd(24, 8, 0x01) + b"\xff\xff" + b"\xff\xfe" + blk + periph.crc16(blk).to_bytes(2, "big") + b"\xff" * 5
    mi = b"\xff" * 6 + b"\xff\x00" + b"\xff" * (2 + 512 + 2) + b"\x05\x00\x00\x00\xff"
    rows = [(i, a, b, 0) for i, (a, b) in enumerate(zip(mo, mi))]
    (c,) = periph.sd_spi(rows)["commands"]
    (b,) = c["blocks"]
    assert (c["cmd"], c["r1"], b["token"], b["crc_ok"], b["data_response"], b["busy_bytes"]) == (24, 0, 0xFE, True, 5, 3)


def test_analyze_reads_sd_commands_on_spi():
    from wireskein import _engines
    from wireskein._engine import export
    res = _engines.main(_cap(INIT))
    (c,) = [c for c in res.claims if c.protocol == "spi"]
    fin = export.final_of(c.node, export.layers_of(c.node, c.upper), c.upper)
    assert [x["cmd"] for x in fin["sd"]] == ["CMD0", "CMD8", "CMD55", "ACMD41", "CMD58", "CMD17"]
    assert fin["sd"][-1]["blocks"][0]["crc_ok"] is True


@pytest.mark.parametrize("rest", [0.0, 0.6e-6])
def test_a_bus_that_says_little_between_its_idle_bytes(rest, monkeypatch):
    """A command to a card and a block that is nearly all 0xFF: a public recording's CMD17, its two data lines one value
    nine times in ten. With a rest between the bytes, most of MOSI's few changes come where the clock stands still."""
    from wireskein import _engines, decode
    rng = np.random.default_rng(3)
    block = bytearray(b"\xff" * 512)
    for i in rng.integers(0, 512, 16):
        block[i] = int(rng.integers(0, 256))
    cap = _cap([(bytes([0x51] + [0xFF, 0x00] * 10), b""), (b"\xff" * 2, b"\xff\x00"), (b"\xff" * 300, b""),
                (b"\xff" * 513, b"\xfe" + bytes(block))], rest=rest)
    for env in ({"WIRESKEIN_RUST": "none"}, {_engines.ENGINE_ENV: "rust"}):
        for k in ("WIRESKEIN_RUST", _engines.ENGINE_ENV):
            monkeypatch.delenv(k, raising=False)
        for k, v in env.items():
            monkeypatch.setenv(k, v)
        (c,) = decode.export(decode.analyze(cap), cap)["claims"]
        assert c["protocol"] == "spi" and c["verdict"] in ("confirmed", "likely"), c
        assert set(c["roles"].values()) == {"SCK", "MOSI", "MISO", "CS"}


def _read(steps, drop=()):
    """The bus as the analysis reads it: its commands in words, and all of the claim."""
    cap = _cap(steps)
    cap.channels[:] = [c for c in cap.channels if c.name not in drop]
    (c,) = decode.export(decode.analyze(cap), cap, mode="all", depth="device")["claims"]
    return [x["text"] for x in c["layers"].get("sd", [])], c


def _block(data):
    return [(b"\xff" * 3, b"\xff\xff\xfe"), (b"\xff" * (len(data) + 2), data + periph.crc16(data).to_bytes(2, "big"))]


def test_what_each_command_does_in_words():
    csd = bytes.fromhex("400e00325b590000ee7f7f800a404000")                     # (a card of 32 GB)
    cid = bytes.fromhex("0353445355333247801234567800e601")
    more = [(_cmd(9, 0, 1), b""), (b"\xff" * 2, b"\xff\x00"), *_block(csd),
            (_cmd(10, 0, 1), b""), (b"\xff" * 2, b"\xff\x00"), *_block(cid),
            (_cmd(16, 512, 1), b""), (b"\xff" * 2, b"\xff\x04")]
    said, c = _read(INIT + more)
    assert said == ["CMD0 reset: idle", "CMD8 check voltage: ok", "CMD55 an ACMD follows", "ACMD41 start: ready",
                    "CMD58 read OCR: SDHC / SDXC", "CMD17 read block 0", "CMD9 read CSD: 32.0 GB", "CMD10 read CID: SU32G",
                    "CMD16 set block length 512: refused (unknown command)"]
    sd = c["layers"]["sd"]
    assert all(a["s"] < a["e"] < b["s"] for a, b in zip(sd, sd[1:]))


@pytest.mark.parametrize("drop", [(), ("MISO",)])
def test_a_card_that_never_answers(drop):
    """CMD0 again and again, the card's line at rest or not recorded: an SD card's all the same, and no other part's
    table (an MCP2515's `load to send`)."""
    said, c = _read([(_cmd(0, 0), b""), (b"\xff" * 9, b"")] * 4, drop)
    assert said == ["CMD0 reset: no answer"] * 4
    assert not c["layers"].get("devices") and all(x["answered"] is False for x in c["layers"]["sd"])
    # (a bit of it another: nobody's)
    assert not _read([(_cmd(0, 4, 0x95), b""), (b"\xff" * 9, b"")] * 4, drop)[0]


@pytest.mark.parametrize("woken", [False, True])
def test_a_card_and_a_sensor_on_one_bus(woken, tmp_path):
    """Each on a select of its own: the card's commands and the sensor's name are said of theirs, also where the card is
    woken by clocks that no select has (the card's select was left out, its commands and the sensor's one bus)."""
    clk, mosi, miso = gen.Wave(0), gen.Wave(1), gen.Wave(1)
    sd, bme, nobody = gen.Wave(1), gen.Wave(1), gen.Wave(1)
    t = 5e-6
    if woken:
        t = gen.spi(clk, mosi, miso, nobody, t, [(b"\xff" * 10, b"\xff" * 10)], 2e6) + 20e-6
    for a, b, answer in ((0, 0, b"\x01"), (8, 0x1AA, b"\x01\x00\x00\x01\xaa"), (55, 0, b"\x01"),
                         (41, 0x40000000, b"\x00")):
        t = gen.spi(clk, mosi, miso, sd, t, [_exchange([(_cmd(a, b), b""), (b"\xff", b""), (b"", answer)])], 2e6) + 20e-6
    for host, answer in ((b"\xd0", b"\x60"), (b"\xf3", b"\x00"), (b"\xf7", b"\x51\x2a\x40\x83\x9c\x10\x6f\x21"),
                         (b"\xf7", b"\x51\x2a\x60\x83\x9b\xf0\x6f\x1c")):
        t = gen.spi(clk, mosi, miso, bme, t, [(host + bytes(len(answer)), b"\xff" + answer)], 2e6) + 20e-6
    cap = gen.quantize({"SCK": clk, "MOSI": mosi, "MISO": miso, "CS_SD": sd, "CS_BME": bme}, 20e6, t + 5e-6,
                       np.random.default_rng(0))
    path = tmp_path / "bus.wireskein"
    fileformat.write(path, int(cap.rate), parts=[fileformat.Part([fileio.to_channel(c, cap.n_samples)
                                                                  for c in cap.channels], {"start_ns": 0}, 0)])
    claims = decode.analyze_file(path, mode="all", depth="device")["parts"][0]["claims"]
    by = {c["roles"].get("cs"): c for c in claims}
    assert set(by) == {"CS_SD", "CS_BME"} and all(c["verdict"] == "confirmed" for c in claims)
    assert [x["text"] for x in by["CS_SD"]["layers"]["sd"]] == [
        "CMD0 reset: idle", "CMD8 check voltage: ok", "CMD55 an ACMD follows", "ACMD41 start: ready"]
    assert [d["device"] for d in by["CS_BME"]["layers"]["devices"]] == ["BME280"]
    assert not any("stopped" in c["reading"] for c in claims)
