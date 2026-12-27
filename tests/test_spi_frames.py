"""Parts on SPI that are spoken to in words of their own (the Rust core's spiframes.rs, max7219.rs), and two radios told
by their tables. Waveforms made here."""
import json

import numpy as np
import pytest

from wireskein import _engines
from wireskein._engine import gen

pytestmark = pytest.mark.skipif(not _engines._rust.built(), reason="the Rust core's alone")


def found(frames, drop=(), gap=30e-6):
    """The parts named, their messages' words; frames: (sent, answered) of each transfer."""
    clk, mosi, miso, cs = gen.Wave(0), gen.Wave(0), gen.Wave(0), gen.Wave(1)
    frames = [(bytes(s), bytes(a).ljust(len(s), b"\0")) for s, a in frames]
    t = gen.spi(clk, mosi, miso, cs, 20e-6, frames, 1e6, gap=gap)
    waves = {"SCK": clk, "MOSI": mosi, "MISO": miso, "CS": cs}
    cap = gen.quantize({k: w for k, w in waves.items() if k not in drop}, 20e6, t + 20e-6, np.random.default_rng(4))
    from wireskein import _core
    lines = [(c.name, int(c.initial), np.ascontiguousarray(c.edges, dtype=np.int64)) for c in cap.channels]
    claims = json.loads(_core.analyze(float(cap.rate), int(cap.n_samples), lines, "null", upper=True))
    (c,) = [c for c in claims if c["protocol"] == "spi"]
    return {d["device"]: (d["level"], [m["text"] for m in d["messages"]]) for d in c["layers"].get("devices", [])}


def turned(*b):
    """Bytes as a reader that takes the highest bit first has those sent the lowest bit first."""
    return bytes(int(f"{x:08b}"[::-1], 2) for x in b)


def strip(*leds, bright=31):
    return bytes(4) + b"".join(bytes([0xE0 | bright, b, g, r]) for r, g, b in leds) + b"\xff" * 4


def test_a_strip_of_leds_with_a_clock():
    """No select line, and nothing answers."""
    colours = [(255, 0, 0), (0, 255, 0), (0, 0, 255), (16, 32, 48)]
    got = found([(strip(*colours[k:], *colours[:k], bright=8), b"") for k in range(4)], drop=("MISO", "CS"), gap=400e-6)
    level, texts = got["APA102 / SK9822"]
    assert level == "consistent" and len(got) == 1
    assert texts[0] == "4 LEDs at 8/31: #ff0000, #00ff00, #0000ff, #102030"


def asked(control, value):
    return (control, 0, 0), (0, value << 3 >> 8, value << 3 & 255)


def test_a_touch_panel():
    got = found([asked(c, v) for k in range(5) for c, v in ((0xD0, 1800 + 7 * k), (0x90, 900 - 5 * k))])
    level, texts = got["XPT2046 / ADS7846"]
    assert level == "consistent" and len(got) == 1
    assert texts[:4] == ["x 1800", "y 900", "x 1807", "y 895"]


def test_a_port_expander():
    got = found([((0x40, 0x0A, 0x20), ()), ((0x40, 0x00, 0x00, 0xFF), ()), ((0x40, 0x0D, 0xFF), ()),
                 ((0x40, 0x12, 0x55), ()), ((0x41, 0x13, 0), (0, 0, 0xA7)), ((0x40, 0x12, 0xAA), ())])
    level, texts = got["MCP23S17"]
    assert level == "consistent" and len(got) == 1
    assert texts == ["write IOCON: 20", "write IODIRA: 00 ff", "write GPPUB: ff", "write GPIOA: 55", "read GPIOB: a7",
                     "write GPIOA: aa"]


def test_led_digits_and_keys():
    segments = (0x06, 0, 0x5B, 1, 0x4F, 0, 0x66, 0, 0x6D, 0, 0x7D, 1, 0x07, 0, 0x7F, 0)
    told = [(0x8A,), (0x40,), (0xC0, *segments), (0x44,), (0xC1, 1), (0xC0, 0x3F), (0x42, 0, 0x10, 0, 0)]
    got = found([(turned(*b), b"") for b in told], drop=("MISO",))
    _, texts = got["TM1638"]
    assert texts == ["brightness 3/8", "write in a row", '"12345678", LEDs 2 6', "write one place", "LED 1 on",
                     'digit 1: "0"', "keys: 6"] and len(got) == 1


def pn532(*data):
    n = len(data)
    return [0, 0, 0xFF, n, -n & 0xFF, *data, -sum(data) & 0xFF, 0]


def test_an_nfc_reader():
    card = pn532(0xD5, 0x4B, 1, 1, 0, 4, 8, 4, 0xDE, 0xAD, 0xBE, 0xEF)
    asks = [([1, *pn532(0xD4, 0x4A, 1, 0)], []), ([2, 0], [0, 1]), ([3] + [0] * 6, [0, 0, 0, 0xFF, 0, 0xFF, 0]),
            ([2, 0], [0, 0]), ([2, 0], [0, 1]), ([3] + [0] * len(card), [0, *card])]
    got = found([(turned(*s), turned(*a)) for s, a in asks])
    assert got == {"PN532": ("identified", ["look for a card: 01 00", "ready", "ACK", "not ready", "ready",
                                            "card de ad be ef"])}


def test_a_stepper_motor_s_driver():
    got = found([((0x04, 0, 0, 0, 0), ()), ((0x80, 0, 0, 0, 4), (9, 0x30, 0, 0, 0x40)),
                 ((0x90, 0, 6, 0x1F, 0x0A), (9,)), ((0xEC, 0x04, 1, 0, 0xC3), (9,)),
                 ((0x6F, 0, 0, 0, 0), (9,)), ((0x6F, 0, 0, 0, 0), (9, 0x80, 0x1F, 0, 0))])
    level, texts = got["TMC5160 / TMC2160"]
    assert level == "identified" and len(got) == 1
    assert texts[1:4] == ["write GCONF: 00000004; IOIN is 30000040",
                          "write IHOLD_IRUN: 00061f0a (hold 11/32, run 32/32)",
                          "write CHOPCONF: 040100c3 (16 microsteps)"]
    assert texts[5] == "read DRV_STATUS; DRV_STATUS is 801f0000 (standing still)"


def test_a_platinum_thermometer():
    once = [((0, 0), (0, 0x90)), ((0x80, 0xB0), ()), ((1, 0, 0), (0, 0x41, 0x20)), ((0, 0), (0, 0x90))]
    got = found([((0x80, 0x90), ())] + once * 2)
    level, texts = got["MAX31865"]
    assert level == "consistent" and len(got) == 1
    assert texts[3] == "0.2544 of the reference: 24.1 °C at 430 ohm"


def test_an_ethernet_controller():
    asks = [((0xFF,), ()), ((0x48, 0), ()), ((0x49, 6), ()), ((0xBF, 3), ()), ((0x9F, 2), ()), ((0x40, 0x0D), ()),
            ((0xBF, 3), ()), ((0x9F, 3), ()), ((0x12, 0), (0, 6)), ((0x1C, 0), (0, 8)), ((0x3A, 0, 0, 0), (0, 1, 2, 3))]
    level, texts = found(asks)["ENC28J60"]
    assert level == "consistent"
    assert texts[5] == "write MACON1: 0d" and texts[8] == "read EREVID: 06" and texts[10] == "read memory: 01 02 03"


def test_a_game_pad():
    asks = [(turned(1, 0x42, 0, 0, 0), turned(0xFF, 0x41, 0x5A, *pressed)) for pressed in ((0xFF, 0xFF), (0xEF, 0xBF))]
    assert found(asks * 3) == {"PlayStation controller": ("identified", ["nothing pressed", "up, cross"] * 3)}


def test_two_radios():
    """A LoRa one by its commands' lengths, an FSK one by its version."""
    asks = [((0x80, 0), ()), ((0x8A, 1), ()), ((0x86, 0x36, 0x41, 0x99, 0x9A), ()), ((0x95, 4, 7, 0, 1), ()),
            ((0x8E, 0x16, 4), ()), ((0x8B, 7, 4, 1, 0), ()), ((0x8C, 0, 8, 0, 5, 1, 0), ()), ((0x0E, 0, 72, 105), ()),
            ((0x83, 0, 0, 0), ()), ((0x12, 0, 0, 0), (0xA2, 0xA2, 0, 1)), ((0x02, 0, 1), ())]
    level, texts = found(asks)["SX1262"]
    assert level == "consistent"
    assert texts[2] == "set the frequency: 36 41 99 9a" and texts[7] == "write the buffer at 0x00: 48 69"
    assert texts[9] == "interrupts: 00 01"
    asks = [((0x10, 0), (0, 0x24)), ((0x81, 4), ()), ((0x87, 0x6C, 0x80, 0), ()), ((0x27, 0), (0, 0x80))]
    level, texts = found(asks)["RFM69"]
    assert (level, texts[2]) == ("identified", "write RegFrfMsb: 6c 80 00")


@pytest.mark.parametrize("seed", range(3))
def test_no_name_for_random_bytes(seed):
    rng = np.random.default_rng(seed)
    frames = [tuple(rng.integers(0, 256, int(n), dtype=np.uint8).tobytes() for _ in "ab")
              for n in rng.integers(2, 9, 60)]
    assert found(frames) == {}


def test_a_clock_on_three_wires():
    """A DS1302: its select is high, and what it answers is on the line it is asked on."""
    from wireskein import _core
    clk, dat, ce = gen.Wave(0), gen.Wave(0), gen.Wave(0)
    t = 50e-6
    for k in range(4):
        for b in ((0x81, 0x06 + k), (0x83, 0x25), (0x85, 0x14), (0x87, 0x28), (0x89, 0x12), (0x8B, 1), (0x8D, 0x26)):
            ce.set(t, 1)
            t += 5e-6
            for x in b:
                for i in range(8):
                    dat.set(t, x >> i & 1)
                    clk.set(t + 2e-6, 1)
                    clk.set(t + 4e-6, 0)
                    t += 4e-6
            dat.set(t + 1e-6, 0)
            ce.set(t + 3e-6, 0)
            t += 30e-6
        t += 1e-3
    cap = gen.quantize({"CLK": clk, "DAT": dat, "RST": ce}, 4e6, t, np.random.default_rng(1))
    lines = [(c.name, int(c.initial), np.ascontiguousarray(c.edges, dtype=np.int64)) for c in cap.channels]
    (c,) = json.loads(_core.analyze(float(cap.rate), int(cap.n_samples), lines, "null", upper=True))
    (d,) = c["layers"]["devices"]
    assert (d["device"], d["level"]) == ("DS1302", "consistent")
    assert [m["text"] for m in d["messages"][:7:3]] == [
        "read second: 6", "read day: 28", "read year: 26 (2026-12-28 14:25:06)"]


def _memory(write, read, asked=True):
    said = [((6,), ()), (write, ()), ((5, 0), (0, 3)), ((5, 0), (0, 0)), read]
    return [f for f in said if asked or f[0][0] in (2, 3)]


def test_a_memory_whose_addresses_are_not_a_flash_s():
    text = b"Hello world"
    got = found(_memory((2, 1, 0x20, *text), ((3, 1, 0x20, *bytes(11)), (0, 0, 0, *text))))
    level, texts = got["EEPROM / FRAM (25LC256 and alike)"]
    assert level == "consistent" and len(got) == 1
    assert texts[1:] == ["write 0x0120: 48 65 6c 6c 6f 20 77 6f ... (11 bytes)", "status: 0x03 (busy, writing enabled)",
                         "status: 0x00", "read 0x0120: 48 65 6c 6c 6f 20 77 6f ... (11 bytes)"]
    # (a flash's stays one; the same with no leave asked for is a RAM's)
    flash = (2, 1, 0x20, 7, *text), ((3, 1, 0x20, 7, *bytes(11)), (0, 0, 0, 0, *text))
    assert list(found(_memory(*flash))) == ["SPI NOR flash"]
    assert list(found(_memory(*flash, asked=False) * 2)) == ["Serial RAM (23LC1024 and alike)"]


def _words(*w):
    return [((x >> 8, x & 255), ()) for x in w]


def test_converters_an_angle_and_a_wave():
    got = found(_words(*(0x3000 | 201 * k for k in range(20))))
    assert list(got) == ["MCP4921 / MCP4922"]
    assert got["MCP4921 / MCP4922"][1][10] == "output A: 2010 of 4096, 49.1 %"
    assert list(found(_words(*(0x1100 | 9 * k for k in range(20))))) == ["MCP41010 / MCP42010"]
    got = found(_words(0x2100, 0x69F1, 0x4000, 0xC000, 0x2000))
    assert got["AD9833"][1][2] == "frequency 0: 1000.0 Hz at a clock of 25 MHz"

    def even(v):
        return v | (v.bit_count() & 1) << 15
    answers = [even(4096 + 37 * k) for k in range(12)]
    got = found([((0xFF, 0xFF), (a >> 8, a & 255)) for a in answers])
    assert got["AS5047 / AS5048"][0] == "identified" and got["AS5047 / AS5048"][1][2] == "angle 91.63°"
    conf = [0xC38B, 0xD38B] * 4
    got = found([((c >> 8, c & 255, 0, 0), (0x20 + k, 0, c >> 8 & 0x7F, c & 255)) for k, c in enumerate(conf)])
    assert got["ADS1118"][0] == "identified"
    assert got["ADS1118"][1][1] == "AIN0: 1.0560 V; next: AIN1, ±4.096 V"


def test_a_thermocouple_a_clock_and_sound():
    got = found([((0x81, 3), ())] + [((0x0C, 0, 0, 0), (0, 0x19, 0x08 * k, 0)) for k in range(6)])
    assert got["MAX31856"][1][:3] == ["write CR1: 03 (type K)", "temperature 400.00 °C", "temperature 400.50 °C"]
    got = found([(bytes(8), (0, 0x20 + k, 0x14, 0x16, 1, 0x28, 0x12, 0x26)) for k in range(6)])
    assert got["DS3234 / DS1306"][1][1] == "read time: 2026-12-28 16:14:21"
    got = found([((2, 0, 0x08, 0x04), ()), ((3, 1, 0, 0), (0, 0, 0, 0x40)), ((2, 3, 0x60, 0), ()),
                 ((2, 11, 0x20, 0x20), ())])
    assert list(got) == ["VS1053"] and got["VS1053"][1][3] == "volume -16.0 dB"


def test_converters_that_mostly_answer():
    """The controller's line says nothing in most transfers: it is the controller's all the same."""
    from wireskein import _core
    clk, mosi, miso, cs = gen.Wave(0), gen.Wave(0), gen.Wave(0), gen.Wave(1)
    said = [((6,), ()), ((0x43, 0x81, 4, 0x10, 0), ()), ((0x23, 0, 0, 0, 0), (0, 0x81, 4, 0x10, 0)), ((8,), ())]
    said += [((0, 0, 0), (0x12, 0x34, 9 * k)) for k in range(12)]
    t = gen.spi(clk, mosi, miso, cs, 20e-6, [(bytes(a), bytes(b).ljust(len(a), b"\0")) for a, b in said], 1e6)
    cap = gen.quantize({"SCK": clk, "MOSI": mosi, "MISO": miso, "CS": cs}, 20e6, t, np.random.default_rng(4))
    lines = [(c.name, int(c.initial), np.ascontiguousarray(c.edges, dtype=np.int64)) for c in cap.channels]
    (c,) = json.loads(_core.analyze(float(cap.rate), int(cap.n_samples), lines, "null", upper=True))
    assert (c["roles"]["mosi"], c["roles"]["miso"]) == ("MOSI", "MISO")
    (d,) = c["layers"]["devices"]
    assert (d["device"], d["messages"][4]["text"]) == ("ADS1220", "result 1192960 (14.221 % of the range)")


def test_parts_by_their_tables():
    got = found([((0x0B, 0, 0, 0), (0, 0, 0xAD, 0x1D)), ((0x0A, 0x2D, 2), ())]
                + [((0x0B, 0x0E, *bytes(6)), (0, 0, k, 0, 2, 0, 3, 1)) for k in range(6)])
    assert list(got) == ["ADXL362"]
    assert got["ADXL362"][1][1:3] == ["write POWER_CTL: 02", "read XDATA_L: 00 00 02 00 03 01"]
    got = found([((0xFF,), ()), ((0x9F, 0, 0, 0, 0), (0, 0, 0xEF, 0xAA, 0x21)), ((0x13, 0, 0, 5), ()),
                 ((0x0F, 0xC0, 0), (0, 0, 1)), ((3, 0, 0, 0, *bytes(5)), (0, 0, 0, 0, *b"nand!"))])
    assert list(got) == ["SPI NAND flash"]
    assert got["SPI NAND flash"][1][2:] == ["fetch page 0x000005", "read status: 0x01 (busy)", "read at 0x0000: 6e 61 6e 64 21"]
    got = found([((0x88, 3), ()), ((0x20,), ())] + [((0x60, *bytes(4)), (0, 0, 0, 1, k)) for k in range(6)])
    assert got["LS7366R"][1][:3] == ["write MDR0: 03", "count from zero", "count: 00 00 01 00"]
    got = found([((0, 0), (0, 0x42))] + [((0x50, *bytes(7)), (0, 0x80, 0, 5 + k, 0, 0xFE, 0xFF, 60)) for k in range(6)])
    assert got["PMW3360"][0] == "identified" and "dx 6, dy -2" in got["PMW3360"][1][2]


def test_a_synthesizer():
    """433.92 MHz: 25 MHz * (138 + 1068 / 1250) / 8."""
    n, mod = divmod(433.92 * 8 / 25, 1)
    words = (0x580005, 0x8C803C | 3 << 20, 0x4B3, 0x4E42, 1 << 15 | 1250 << 3 | 1, int(n) << 15 | round(mod * 1250) << 3)
    got = found([(w.to_bytes(4, "big"), ()) for w in words], drop=("MISO",))
    assert got["ADF4351 / ADF4350"][1][0] == "register 5: 0x00580005"
    assert got["ADF4351 / ADF4350"][1][-1] == "433.9200 MHz at a clock of 25 MHz"


@pytest.mark.parametrize("whole", [False, True])
def test_an_avr_written_by_a_programmer(whole):
    """Its RESET is the select: held for all of it, or not there and each instruction by itself."""
    said = [((0xAC, 0x53, 0, 0), (0, 0xAC, 0x53, 0))]
    said += [((0x30, 0, k, 0), (0, 0x30, 0, v)) for k, v in enumerate((0x1E, 0x95, 0x0F))]
    said += [((0x40, 0, 3, 0x0C), ()), ((0x48, 0, 3, 0x94), ()), ((0x4C, 0, 0x40, 0), ())]
    if whole:
        said = [(sum((s for s, _ in said), ()), sum((tuple(a) or (0,) * 4 for _, a in said), ()))]
    level, texts = found(said, drop=() if whole else ("CS",), gap=400e-6)["AVR (ISP)"]
    assert level == "identified"
    every = ["start programming", "signature byte 0: 1e", "signature byte 1: 95", "signature byte 2: 0f",
             "load 0x06: 0c", "load 0x07: 94", "write the page at 0x0080"]
    assert texts == ([", ".join(every[:6]) + ", and 1 more"] if whole else every)
