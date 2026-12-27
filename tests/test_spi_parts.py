"""Parts on SPI by what they are sent and answer (_engine/spiparts.py): a flash, radios, a card reader, a CAN controller
by their commands, sensors by their registers and identity; each transfer in words, where it is. Waveforms made here."""
import numpy as np
import pytest
import rust_upper

from wireskein import decode
from wireskein._engine import gen


def parts(frames, seed=17, drop=()):
    """The SPI bus's device matches, each with its messages' words; frames: (sent, answered) of each transfer."""
    clk, mosi, miso, cs = gen.Wave(0), gen.Wave(0), gen.Wave(0), gen.Wave(1)
    t = gen.spi(clk, mosi, miso, cs, 20e-6, frames, 1e6, gap=30e-6)
    waves = {"SCK": clk, "MOSI": mosi, "MISO": miso, "CS": cs}
    cap = gen.quantize({k: w for k, w in waves.items() if k not in drop}, 20e6, t + 20e-6, np.random.default_rng(seed))
    claims = decode.export(decode.analyze(cap), cap, "all")["claims"]
    rust_upper.same(cap, claims)
    (c,) = [c for c in claims if c["protocol"] == "spi"]
    for d in c["layers"].get("devices", []):
        # (each message where its transfer is)
        spans = [(x["s"], x["e"]) for x in c["layers"]["transfers"]]
        assert all((m["s"], m["e"]) == spans[m["frame"]] for m in d["messages"] if "frame" in m)
    return {d["device"]: (d["level"], [m["text"] for m in d["messages"]]) for d in c["layers"].get("devices", [])}


def ask(sent: str, answer: str = "") -> tuple[bytes, bytes]:
    """A transfer: what is sent, what comes back after as many bytes of it as it is short."""
    s, a = bytes.fromhex(sent), bytes.fromhex(answer)
    whole = max(len(s), len(a))
    return s.ljust(whole, b"\0"), a.rjust(whole, b"\0")


FLASH = [ask("9f", "00 ef4018"), ask("06"), ask("05", "00 02"), ask("20001000"), ask("05", "00 03"), ask("06"),
         ask("02001000 48656c6c6f"), ask("03001000", "00000000 48656c6c6f0102030405"), ask("b9")]


def test_a_flash():
    (level, texts), = [parts(FLASH)["SPI NOR flash"]]
    assert level == "identified"
    assert texts == ["read ID: Winbond, 16 MB (ef 40 18)", "enable writing", "status: 0x02 (writing enabled)",
                     "erase 4 KB at 0x001000", "status: 0x03 (busy, writing enabled)", "enable writing",
                     "write 0x001000: 48 65 6c 6c 6f",
                     "read 0x001000: 48 65 6c 6c 6f 01 02 03 ... (10 bytes)", "power down"]


def test_a_sensor_on_spi_by_its_identity():
    """A BME280: its registers' numbers go without their highest bit, which says that they are read."""
    frames = [ask("d0", "0060"), ask("7427"), ask("f7", "00 6543a0 7ef520 8000"), ask("f4", "00 27")]
    level, texts = parts(frames)["BME280"]
    assert (level, texts[:2]) == ("identified", ["read id: 60", "write ctrl_meas: 27"])
    assert texts[2].startswith("read ") and "65 43 a0 7e f5 20 80 00" in texts[2]


@pytest.mark.parametrize("name, frames, said", [
    ("MFRC522", [("020f",), ("ee", "0092"), ("8c", "0014"), ("12 26",), ("ee", "0092")],
     ["write CommandReg: 0f", "read VersionReg: 92", "read ErrorReg: 14", "write FIFODataReg: 26",
      "read VersionReg: 92"]),
    ("SX1276", [("42", "0012"), ("8180",), ("06", "006c8000"), ("8b2b",)],
     ["read RegVersion: 12", "write RegOpMode: 80", "read RegFrfMsb: 6c 80 00", "write RegOcp: 2b"]),
    ("CC1101", [("30",), ("f100", "0014"), ("0206",), ("36",)],
     ["SRES", "read VERSION: 14", "write IOCFG0: 06", "SIDLE"]),
    ("ICM-42688-P", [("f5", "0047"), ("4e0f",), ("9f", "00 0010 fff0 0800")],
     ["read WHO_AM_I: 47", "write PWR_MGMT0: 0f", "read ACCEL_DATA: 00 10 ff f0 08 00"]),
    ("BMP388", [("80", "00 00 50"), ("1b33",), ("84", "00 00 112233")],
     ["read CHIP_ID: 50", None, "read PRESS_DATA: 11 22 33"]),
])
def test_by_an_identity(name, frames, said):
    level, texts = parts([ask(*f) for f in frames])[name]
    assert level == "identified"
    assert len(texts) == len(said) and all(w is None or t == w for t, w in zip(texts, said)), texts


def test_a_radio_by_how_long_its_registers_are():
    frames = ["200e", "2502", "2ae7e7e7e7e7", "30e7e7e7e7e7", "e1", "e2", "a0 0102030405060708", "2770"]
    level, texts = parts([ask(f, "0e") for f in frames])["nRF24L01"]
    assert level == "consistent"
    assert texts[2:7] == ["write RX_ADDR_P0: e7 e7 e7 e7 e7", "write TX_ADDR: e7 e7 e7 e7 e7", "empty what is to send",
                          "empty what was received", "send: 01 02 03 04 05 06 07 08"]


def test_a_can_controller():
    frames = [ask("c0"), ask("030e", "000080"), ask("022a03"), ask("050fe000"), ask("0231 2460000008 1122334455667788"),
              ask("81"), ask("a0", "0008")]
    level, texts = parts(frames)["MCP2515"]
    assert level == "consistent"
    assert texts == ["reset", "read CANSTAT: 80", "write CNF1: 03", "change bits of CANCTRL: e0 00",
                     "write TXB0SIDH: 24 60 00 00 08 11 22 33 ... (13 bytes)", "send buffers 1", "status: 08"]


def test_a_flash_only_read_is_no_can_controller():
    """The codes that both have tell nothing of the second."""
    rng = np.random.default_rng(5)
    frames = [ask(f"03{int(a):06x}", "00000000" + rng.integers(0, 256, 8, dtype=np.uint8).tobytes().hex())
              for a in rng.integers(0, 1 << 20, 8)]
    got = parts(frames)
    assert "MCP2515" not in got and got["SPI NOR flash"][0] == "consistent"


@pytest.mark.parametrize("seed", range(4))
def test_no_name_for_random_bytes(seed):
    rng = np.random.default_rng(seed)
    frames = []
    for _ in range(60):
        n = int(rng.integers(2, 9))
        frames.append(tuple(rng.integers(0, 256, n, dtype=np.uint8).tobytes() for _ in "ab"))
    assert parts(frames, seed) == {}
