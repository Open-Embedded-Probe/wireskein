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
    asks = [((0x80, 0), ()), ((0x8A, 1), ()), ((0x86, 0xB8, 0x9D, 0x89), ()), ((0x8F, 0, 0), ()),
            ((0x8B, 0x70, 0x0A, 1), ()), ((0x8C, 12, 0, 128, 32, 64, 0, 0), ()), ((0x8E, 0x1F, 0xE0), ()),
            ((0x1A, 0, 72, 105), ()), ((0x83, 2, 0, 0x64), ()), ((0x15, 0, 0, 0), (0x44, 0x44, 0, 1)),
            ((0x97, 0xFF, 0xFF), ())]
    level, texts = found(asks)["SX1280"]
    assert level == "consistent" and texts[2] == "set the frequency: b8 9d 89" and texts[9] == "interrupts: 00 01"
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


def test_a_stepper_driver_of_single_bytes():
    """An L6470: the select goes up after every byte."""
    said = [((0xD0, 0, 0), (0, 0x7E, 0x03)), ((0x07, 0x00, 0x20), ()), ((0x05, 0x00, 0x8A), ()), ((0x16, 0x07), ()),
            ((0x51, 0x00, 0x34, 0x6E), ()), ((0xD0, 0, 0), (0, 0x7E, 0x70)), ((0x21, 0, 0, 0), (0, 0x3F, 0xFF, 0x9C)),
            ((0x60, 0, 0x0C, 0x80), ()), ((0xB0,), ())]
    each = [((x,), (a[k:k + 1] or (0,))) for b, a in said for k, x in enumerate(b)]
    got = found(each, gap=5e-6)
    assert list(got) == ["L6470 / L6472"]
    assert got["L6470 / L6472"][1] == [
        "status: stopped, bridges off", "write MAX_SPEED: 488.3 steps/s", "write ACC: 2008 steps/s\u00b2",
        "write STEP_MODE: 128 microsteps", "run forward at 200.0 steps/s", "status: running forward",
        "read ABS_POS: -100", "go to 3200", "slow down and stop"]
    # a light that runs along a shift register's outputs, a counter's bytes, small numbers
    small = np.random.default_rng(1).integers(0, 26, (20, 30)).tolist()
    for k in ([1 << n % 8 for n in range(40)], range(64), *small):
        assert found([((x,), ()) for x in k], gap=5e-6) == {}


def test_gate_drivers():
    def ask(a, v):
        return (0x80 | a << 3, 0), (v >> 8, v & 0xFF)

    def put(a, v):
        return (a << 3 | v >> 8, v & 0xFF), ()
    got = found([ask(3, 0x3FF), ask(4, 0x7FF), put(2, 0x20), ask(2, 0x20), put(5, 0x159), ask(5, 0x159), put(6, 0x2C0),
                 ask(0, 0), ask(0, 0x620)])
    assert list(got) == ["DRV8323 / DRV8353"]
    level, texts = got["DRV8323 / DRV8353"]
    assert level == "identified" and texts[2] == "write driver control: 020 (3 PWM inputs)"
    assert texts[4] == "write overcurrent protection: 159 (dead time 100 ns)"
    assert texts[-1] == "read fault status 1: 620 (fault, overcurrent, A high side)"
    # the answer in the next transfer
    asked, sent = None, []
    has = {0: 0, 1: 1, 2: 0x00A, 3: 0x008}
    for w in (0x100A, 0x1808, 0x8000, 0x8800, 0x9000, 0x9800, 0x8000):
        a = 0 if asked is None else asked << 11 | has[asked]
        sent.append(((w >> 8, w & 0xFF), (a >> 8, a & 0xFF)))
        asked = w >> 11 & 15 if w >> 15 else None
    got = found(sent)
    assert list(got) == ["DRV8301 / DRV8303"]
    assert got["DRV8301 / DRV8303"][1][-1] == "read status 1; control 2: 008 (gain 40)"


def test_a_converter_that_tells_its_state():
    said = [((0x78,), (0x17,)), ((0x79, 0, 0), (0x16, 0, 0x0F)), ((0x46, 0xE3, 0x0C), (0x16,)),
            ((0x52, 0xF0), (0x16,)), ((0x5A, 0x01), (0x16,)), ((0x68,), (0x16,))]
    said += [((0x41, *bytes(4)), (0x12, 0, 0x40, 0, k)) for k in range(3)]
    level, texts = found(said)["MCP3564"]
    assert level == "identified"
    assert texts[:6] == ["reset", "read ID 000f (MCP3564)", "write CONFIG0 e3, CONFIG1 0c", "write CONFIG3 f0",
                         "write MUX 01 (CH0 against CH1)", "start converting"]
    assert texts[6] == "result of input 0 4194304 (50.000 % of the range)"


def test_a_synthesizer():
    """433.92 MHz: 25 MHz * (138 + 1068 / 1250) / 8."""
    n, mod = divmod(433.92 * 8 / 25, 1)
    words = (0x580005, 0x8C803C | 3 << 20, 0x4B3, 0x4E42, 1 << 15 | 1250 << 3 | 1,
             int(n) << 15 | round(mod * 1250) << 3)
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


def test_adjustable_resistors_with_registers():
    """Every command is answered with ones; without the answers two resistors are told, not one (any two bytes)."""
    frames = [((0x00, 0x40), (0xFF, 0xFF)), ((0x11, 0x00), (0xFF, 0xFF)), ((0x04,), (0xFF,)), ((0x18,), (0xFF,)),
              ((0x0C, 0), (0xFE, 0x41))]
    level, texts = found(frames)["MCP4131 / MCP4251"]
    assert level == "identified"
    assert texts == ["resistor 0: 64", "resistor 1: 256", "resistor 0: up by 1", "resistor 1: down by 1",
                     "read resistor 0: 65"]
    both = [((k % 2 << 4, 9 * k), ()) for k in range(12)]
    assert found(both)["MCP4131 / MCP4251"][0] == "consistent"
    assert not found([((0, 9 * k), ()) for k in range(12)])


def tuned(hz, clock=125e6, how=0):
    return turned(*round(hz * 2 ** 32 / clock).to_bytes(4, "little"), how), b""


def test_a_sine():
    """The part has no select line and no answer: its frequencies are round at one clock."""
    got = found([tuned(1000 * k) for k in range(1, 7)], drop=("MISO", "CS"), gap=300e-6)
    assert got["AD9850"][1][:2] == ["1000 Hz at a clock of 125 MHz", "2000 Hz at a clock of 125 MHz"]
    assert found([tuned(7e6 + 100 * k, 180e6, 1) for k in range(5)])["AD9851"][1][1] == \
        "7000100 Hz at a clock of 180 MHz"
    assert not found([tuned(1000.37 * k) for k in range(1, 7)])


def test_a_driver_of_leds():
    def chip(*leds, b=127):
        head = 0x25 << 26 | 0b10110 << 21 | b << 14 | b << 7 | b
        return head.to_bytes(4, "big") + b"".join(v.to_bytes(2, "big") for v in reversed(leds))
    frames = [(chip(*(1000 * j + k for k in range(12))), b"") for j in range(1, 5)]
    level, texts = found(frames, drop=("MISO", "CS"), gap=300e-6)["TLC59711"]
    assert (level, texts[0]) == ("consistent", " ".join(str(1000 + k) for k in range(12)))


def test_characters_over_a_picture():
    said = [(0x00, 0x08), (0x04, 0x04)]
    for k, c in enumerate(b"\x0b\x0c\x0d\x0e\x0f\x10\x11\x12"):
        said += [(0x05, 0x01), (0x06, 0x10 + k), (0x07, c)]
    level, texts = found([(b, ()) for b in said])["MAX7456"]
    assert level == "consistent"
    assert texts[:5] == ["write VM0: 08", "clear the picture", "write DMAH: 01", "row 10, column 3",
                         "character 0x0b at row 10, column 3"]
    run = [(0x05, 0), (0x06, 0), (0x04, 1)] + [(c,) for c in range(1, 12)] + [(0xFF,)]
    _, texts = found([(b, ()) for b in run])["MAX7456"]
    assert texts[2:5] == ["characters one after another", "character 0x01 at row 1, column 1",
                          "character 0x02 at row 1, column 2"]
    assert texts[-1] == "end of the characters"


def test_an_ultra_wideband_radio():
    got = found([((0, 0, 0, 0, 0), (0, 0x30, 0x01, 0xCA, 0xDE)), ((0xF6, 0x00, 0x01, 0x03), ()),
                 ((0x4F, 0x01, 0), (0, 0, 0x20)), ((0x8D, 2, 0, 0, 0), ())])
    level, texts = got["DW1000"]
    assert level == "identified" and len(got) == 1
    assert texts == ["read DEV_ID: 30 01 ca de", "write PMSC at 0x00: 01 03", "read SYS_STATUS at 0x01: 20",
                     "write SYS_CTRL: 02 00 00 00"]


def test_a_can_fd_controller():
    got = found([((0, 0), ()), ((0x3E, 0, 0, 0, 0, 0), (0, 0, 0x60, 0x04, 0, 0)), ((0x2E, 0, 0x60), ()),
                 ((0x20, 4, 0x0F, 0x0F, 0x3E, 0), ()), ((0x20, 0x5C, 0x80, 0, 0x60, 0), ()),
                 ((0x24, 0, 0x23, 1, 0, 0, 8, 0, 0, 0), ()), ((0x30, 0x1C, 0, 0), (0, 0, 1, 0)), ((0x20, 3, 4), ())])
    level, texts = got["MCP2518FD / MCP2517FD"]
    assert level == "consistent" and len(got) == 1
    assert texts == ["reset", "read OSC: 0x00000460", "write OSC: 60", "write C1NBTCFG: 0x003e0f0f",
                     "write C1FIFOCON1: 0x00600080", "write memory 0x400: 23 01 00 00 08 00 00 00",
                     "read C1INT: 01 00", "write C1CON+3: 04"]


def crc(b, crc=0xFFFF):
    for x in b:
        crc ^= x << 8
        for _ in range(8):
            crc = (crc << 1 ^ (0x1021 if crc & 0x8000 else 0)) & 0xFFFF
    return crc


def test_a_converter_with_a_check_in_each_answer():
    def frame(*v):
        b = b"\x05\x0f\x00" + b"".join((x & 0xFFFFFF).to_bytes(3, "big") for x in v)
        return b + crc(b).to_bytes(2, "big") + b"\0"
    answers = [frame(1000 * k, -5, 7, 8 * k) for k in range(1, 5)]
    got = found([(bytes(18), a) for a in answers[:2]] + [((0xA0, 0) + (0,) * 16, answers[2])])
    level, texts = got["ADS131M0x"]
    assert level == "identified" and len(got) == 1
    assert texts == ["inputs 1000, -5, 7, 8", "inputs 2000, -5, 7, 16", "read register 0x00; inputs 3000, -5, 7, 24"]


def test_a_converter_for_the_bodys_signals():
    def result(k):
        return b"\xc0\0\0" + b"".join((k * j & 0xFFFFFF).to_bytes(3, "big") for j in range(-3, 5))
    frames = [((0x11,), ()), ((0x20, 0, 0), (0, 0, 0x3E)), ((0x41, 2, 0x96, 0xC0, 0xEC), ()), ((0x08,), ()),
              ((0x10,), ())] + [(bytes(27), result(k)) for k in range(1, 6)]
    level, texts = found(frames)["ADS1299"]
    assert level == "identified"
    assert texts[1:4] == ["read registers from 0x00: 3e", "write registers from 0x01: 96 c0 ec", "start"]
    assert texts[5] == "inputs -3, -2, -1, 0, 1, 2, 3, 4"
    assert found(frames[3:])["ADS1298 / ADS1299"][0] == "consistent"


def pec(b):
    c = 16
    for x in b:
        for k in range(7, -1, -1):
            c = (c << 1 ^ (0x4599 if (c >> 14 ^ x >> k) & 1 else 0)) & 0x7FFF
    return bytes(b) + (c << 1).to_bytes(2, "big")


def test_a_batterys_monitors():
    cells = [b"".join(v.to_bytes(2, "little") for v in g) for g in ((36512, 36498, 36620), (37000, 37001, 37002))]
    frames = [((0xFF,), ()), (pec([3, 0x60]), ()),
              (pec([0, 4]) + b"\xff" * 16, bytes(4) + pec(cells[0]) + pec(cells[1])),
              (pec([0, 1]) + pec([0xF8, 0, 0, 0, 0, 0]) * 2, ())]
    level, texts = found(frames)["LTC6811 / LTC6804"]
    assert level == "identified"
    assert texts == ["wake up", "measure the cells", "read cells 1 to 3: part 1: 3.6512 V, 3.6498 V, 3.6620 V; "
                     "part 2: 3.7000 V, 3.7001 V, 3.7002 V",
                     "write the configuration: part 1: f8 00 00 00 00 00; part 2: f8 00 00 00 00 00"]
