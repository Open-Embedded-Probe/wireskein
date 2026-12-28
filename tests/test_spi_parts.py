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
    ("BMI323", [("80 00 00 00", "00 00 43 00"), ("20 0e40",), ("80 00 00 00", "00 00 43 00")],
     ["read CHIP_ID: 43 00", "write ACC_CONF: 0e 40", "read CHIP_ID: 43 00"]),
    ("BMP388", [("80", "00 00 50"), ("1b33",), ("84", "00 00 112233")],
     ["read CHIP_ID: 50", None, "read PRESS_DATA: 11 22 33"]),
    # (the first half of its registers after 0x73 is written with 0x10 in it)
    ("BME680 / BME688", [("7300",), ("d0", "0061"), ("7310",), ("7201",), ("f3", "0010"), ("7300",), ("d0", "0061")],
     ["write status: 00", "read id: 61", "write status: 10", "write ctrl_hum: 01", "read status: 10",
      "write status: 00", "read id: 61"]),
    ("BMI088 accelerometer", [("80", "00 00 1e"), ("80", "00 00 1e")], ["read ACC_CHIP_ID: 1e"] * 2),
    ("ADXL355 / ADXL357", [("01", "00 ad1ded"), ("5a00",), ("11", "00 012340")],
     ["read DEVID_AD: ad 1d ed", "write POWER_CTL: 00", "read XDATA3: 01 23 40"]),
    ("AD7124", [("45", "0014"), ("010580",), ("42", "00 800000"), ("098001",)],
     ["read ID: 14", "write ADC_CONTROL: 05 80", "read DATA: 80 00 00", "write CHANNEL_0: 80 01"]),
    ("MAX3421E", [("90", "0013"), ("8a10",), ("ea00",), ("c8", "0020")],
     ["read REVISION: 13", "write PINCTL: 10", "write HCTL: 00", "read HIRQ: 20"]),
    ("CC2500", [("30",), ("f000", "0080"), ("f100", "0003"), ("0206",), ("36",)],
     ["SRES", "read PARTNUM: 80", "read VERSION: 03", "write IOCFG0: 06", "SIDLE"]),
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


def test_a_chip_id_read_as_many_things_is_not_one():
    """A register that counts comes by a chip's id once; a part that wakes up says one other thing before its own."""
    regs = [ask("8000", f"00 {v:02x}") for v in range(1, 0x10)]
    assert not [d for d, (level, _) in parts(regs).items() if level == "identified"]
    woke = [ask("8000", f"00 {v:02x}") for v in [0x00, 0xFF, 0x23, 0x0F, 0x0F]]
    assert [level for d, (level, _) in parts(woke).items() if "BMI088" in d] == ["identified"]


@pytest.mark.parametrize("frame", ["42", "46b92952", "0ab787df", "30ec64f03b17", "8b259a6d", "5cf3c264",
                                   "030012340000"])
def test_one_transfer_sent_again_and_again_is_no_part(frame):
    """Its first byte is in some table by chance: that is told once, not forty times."""
    assert parts([ask(frame)] * 40) == {}


@pytest.mark.parametrize("seed", range(4))
def test_no_name_for_random_bytes(seed):
    rng = np.random.default_rng(seed)
    frames = []
    for _ in range(60):
        n = int(rng.integers(2, 9))
        frames.append(tuple(rng.integers(0, 256, n, dtype=np.uint8).tobytes() for _ in "ab"))
    assert parts(frames, seed) == {}


def thermocouple(hot: float, chip: float, fault: int = 0) -> bytes:
    """A MAX31855's 32 bits."""
    bits = (int(hot * 4) & 0x3FFF) << 18 | (int(chip * 16) & 0xFFF) << 4 | bool(fault) << 16 | fault
    return bits.to_bytes(4, "big")


@pytest.mark.parametrize("name, frames, drop, said", [
    ("MAX31855", [(b"\0" * 4, thermocouple(100 + k * 1.25, 24 + k / 16)) for k in range(8)]
     + [(b"\0" * 4, thermocouple(0, 25, 1))], ("MOSI",),
     {0: "temperature 100.00 °C, chip 24.00 °C", 7: "temperature 108.75 °C, chip 24.44 °C",
      8: "thermocouple not connected"}),
    ("MAX31855", [(b"\0" * 4, thermocouple(-5 - k * 1.25, 24 + k / 16)) for k in range(8)], (),
     {0: "temperature -5.00 °C, chip 24.00 °C"}),
    ("MAX6675", [(b"\0" * 2, (90 + k << 3).to_bytes(2, "big")) for k in range(9)], ("MOSI",),
     {0: "temperature 22.50 °C", 1: "temperature 22.75 °C"}),
    ("MCP3008", [(bytes([1, 0x80 | k << 4, 0]), (512 + 13 * k).to_bytes(3, "big")) for k in range(6)], (),
     {0: "channel 0: value 512", 5: "channel 5: value 577"}),
    ("MCP3208", [(bytes([6 | k >> 2, (k & 3) << 6, 0]), (2512 + 13 * k).to_bytes(3, "big")) for k in range(6)], (),
     {0: "channel 0: value 2512", 5: "channel 5: value 2577"}),
])
def test_a_part_of_readings_alone(name, frames, drop, said):
    """No commands: every transfer of one length, the bits that must be so in each; no other part's name beside it."""
    got = parts(frames, drop=drop)
    assert list(got) == [name]
    level, texts = got[name]
    assert level == "consistent" and len(texts) == len(frames)
    assert {k: texts[k] for k in said} == said


def test_few_or_the_same_readings_are_no_part():
    one = thermocouple(100, 24)
    assert parts([(b"\0" * 4, one)] * 12, drop=("MOSI",)) == {}
    assert parts([(b"\0" * 4, thermocouple(100 + k, 24)) for k in range(4)], drop=("MOSI",)) == {}


def test_the_line_of_a_part_that_only_answers():
    """A thermocouple's converter on three lines: its data line is the controller's input."""
    clk, miso, cs = gen.Wave(0), gen.Wave(0), gen.Wave(1)
    frames = [(b"\0" * 4, thermocouple(100 + k * 1.25, 24)) for k in range(8)]
    t = gen.spi(clk, gen.Wave(0), miso, cs, 20e-6, frames, 1e6, gap=30e-6)
    cap = gen.quantize({"SCK": clk, "SO": miso, "CS": cs}, 20e6, t + 20e-6, np.random.default_rng(1))
    claims = decode.export(decode.analyze(cap), cap, "all")["claims"]
    rust_upper.same(cap, claims)
    (c,) = [c for c in claims if c["protocol"] == "spi"]
    assert c["roles"]["miso"] == "SO" and "data0" not in c["roles"] and "direction" not in c["params"]


ETHERNET = [ask("003900", "00000004"), ask("000104 c0a80101 ffffff00 02000000000a c0a80132"), ask("00000c01"),
            ask("00040c0050"), ask("00010c01"), ask("000308", "00000013"), ask("002648", "0000000012"),
            ask("000018", "000000 47455420"), ask("000014" + b"HTTP/1.1 20".hex()), ask("00010c20")]
ETHERNET_SAYS = [
    "read VERSIONR: 04", "write GAR: 192.168.1.1, SUBR: 255.255.255.0, SHAR: 02:00:00:00:00:0a, SIPR: 192.168.1.50",
    "socket 0: write Sn_MR: 01", "socket 0: write Sn_PORT: 80", "socket 0: write Sn_CR: 01 (open)",
    "socket 0: read Sn_SR: 13 (initialized)", "socket 2: read Sn_RX_RSR: 18",
    "socket 0: read receive buffer at 0x0000: 47 45 54 20",
    "socket 0: write transmit buffer at 0x0000: 48 54 54 50 2f 31 2e 31 ... (11 bytes)",
    "socket 0: write Sn_CR: 20 (send)"]


def test_an_ethernet_controller():
    """A W5500: its blocks of registers and buffers; told by its version, or by registers enough."""
    assert parts(ETHERNET) == {"W5500": ("identified", ETHERNET_SAYS)}
    assert parts(ETHERNET[1:]) == {"W5500": ("consistent", ETHERNET_SAYS[1:])}
    assert parts([ask("003900", "00000005"), *ETHERNET[1:]]) == {}
