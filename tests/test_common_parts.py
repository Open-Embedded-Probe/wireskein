"""The common parts on an I2C bus told by their definitions (decl/devices/i2c), and a small OLED display's commands
(_engine/oled.py). Waveforms made here."""
import numpy as np
import pytest

from wireskein import decode
from wireskein._engine import devices, gen, oled


def W(addr, *b):
    return {"addr": addr, "rw": "write", "bytes": bytes(b)}


def R(addr, *b):
    return {"addr": addr, "rw": "read", "bytes": bytes(b)}


def words(*vals):
    out = b""
    for v in vals:
        w = v.to_bytes(2, "big")
        out += w + bytes([devices.crc8(w, 0x31, 0xFF)])
    return out


def found(txs, every=False):
    scl, sda, t = gen.Wave(1), gen.Wave(1), 0.1e-3
    for x in txs:
        t = gen.i2c(scl, sda, t, [x], 400e3)
    cap = gen.quantize({"SCL": scl, "SDA": sda}, 8e6, t + 0.1e-3, np.random.default_rng(2))
    (c,) = decode.export(decode.analyze(cap), cap, "all")["claims"]
    assert (c["protocol"], c["verdict"]) == ("i2c", "confirmed")
    return [d for d in c["layers"].get("devices", []) if every or d["level"] != "address_only"]


ID = [("MPU-6050", 0x68, 0x75, [0x68]), ("BME280", 0x76, 0xD0, [0x60]), ("BMP280", 0x77, 0xD0, [0x58]),
      ("ADXL345", 0x53, 0x00, [0xE5]), ("VL53L0X", 0x29, 0xC0, [0xEE]), ("MAX30102", 0x57, 0xFF, [0x15]),
      ("LIS3DH / LIS3DE", 0x18, 0x0F, [0x33]), ("INA226", 0x40, 0xFF, [0x22, 0x60]),
      ("HDC1080", 0x40, 0xFF, [0x10, 0x50]), ("TMP117", 0x48, 0x0F, [0x01, 0x17]),
      ("MCP9808", 0x18, 0x07, [0x04, 0x00]), ("MPU-6500", 0x68, 0x75, [0x70]), ("MPU-9250", 0x68, 0x75, [0x71]),
      ("LSM6DS3", 0x6A, 0x0F, [0x69]), ("LSM6DSL / LSM6DS3TR-C", 0x6B, 0x0F, [0x6A]),
      ("LSM6DSO / LSM6DSOX", 0x6B, 0x0F, [0x6C]), ("LPS22HB", 0x5D, 0x0F, [0xB1]), ("BNO055", 0x28, 0x00, [0xA0]),
      ("BME680 / BME688", 0x77, 0xD0, [0x61]), ("BMP180 / BMP085", 0x77, 0xD0, [0x55]), ("BMP388", 0x76, 0x00, [0x50]),
      ("BMP390", 0x77, 0x00, [0x60]), ("APDS-9960", 0x39, 0x92, [0xAB]), ("HMC5883L", 0x1E, 0x0A, [0x48, 0x34, 0x33])]


@pytest.mark.parametrize("name,addr,reg,value", ID, ids=[x[0] for x in ID])
def test_a_part_by_its_identity(name, addr, reg, value):
    (d,) = found([W(addr, reg), R(addr, *value), W(addr, 0x20, 0x57), W(addr, reg), R(addr, *value)])
    assert (d["device"], d["level"]) == (name, "identified")
    # another value there is another part
    assert not found([W(addr, reg), R(addr, value[0] ^ 0x80, *value[1:]), W(addr, 0x20, 0x57)])


CRC = [("SHT4x", 0x44, [W(0x44, 0xFD), R(0x44, *words(0x6123, 0x8abc))], "measure, high precision"),
       ("SCD4x", 0x62, [W(0x62, 0x21, 0xB1), W(0x62, 0xEC, 0x05), R(0x62, *words(612, 0x6123, 0x8abc))],
        "read measurement"),
       ("SHTC3 / SHTC1", 0x70, [W(0x70, 0x35, 0x17), W(0x70, 0x78, 0x66), R(0x70, *words(0x6123, 0x8abc)),
                                W(0x70, 0xB0, 0x98)], "measure, temperature first"),
       ("SGP30", 0x58, [W(0x58, 0x20, 0x03), W(0x58, 0x20, 0x08), R(0x58, *words(400, 12))], "measure air quality"),
       ("SHT30 | SHT31", 0x44, [W(0x44, 0x24, 0x00), R(0x44, *words(0x6123, 0x8abc))], None)]


@pytest.mark.parametrize("name,addr,txs,said", CRC, ids=[x[0] for x in CRC])
def test_a_sensirion_part_by_its_checks(name, addr, txs, said):
    (d,) = found(txs + txs)
    assert d["device"] in name and d["level"] == "identified" and d["evidence"]["unknown_commands"] == 0
    assert said is None or said in [m.get("response_to") for m in d["messages"]]


def test_answers_whose_checks_all_fail_are_another_chip_s():
    """An SHT30's command and its address, its answers no words with their checks (the bus itself read well)."""
    asked = [W(0x44, 0x2C, 0x06), R(0x44, 0x61, 0x5A, 0x33)]
    assert not found(asked * 4)
    (d,) = found([*asked * 4, W(0x44, 0x2C, 0x06), R(0x44, *words(0x6123))])
    assert d["level"] == "consistent"


def test_what_an_answer_is_worth():
    """In its unit, as the data sheet converts it; a register's inside a longer read; none of an answer whose check
    fails."""
    t, h = words(0x6123, 0x8abc)[:3], words(0x6123, 0x8abc)[3:]
    (d,) = found([W(0x62, 0xEC, 0x05), R(0x62, *words(612), *t, *h), W(0x62, 0x36, 0x82), R(0x62, *words(1, 2, 3)),
                  W(0x62, 0x24, 0x27, *words(500))])
    assert [m["text"] for m in d["messages"]] == [
        "read measurement", "read measurement: CO2 612 ppm, temperature 21.40 \u00b0C, humidity 54.19 %RH",
        "get serial number", "get serial number: " + words(1, 2, 3).hex(" "),
        "set sensor altitude: " + words(500).hex(" ")]
    assert d["messages"][1]["values"][0] == {"name": "CO2", "value": 612.0, "unit": "ppm"}
    (d,) = found([W(0x44, 0x24, 0x00), R(0x44, *t, *h)] * 2)
    assert d["messages"][1]["text"].endswith(": temperature 21.40 \u00b0C, humidity 54.19 %RH")
    txs = [{"rw": rw, "addr": 0x44, "bytes": b, "start": 0, "end": 9}
           for rw, b in (("write", b"\xFD"), ("read", t + h[:2] + b"\0"))]
    (pack,) = [p for p in devices.load_packs().i2c([0x44]) if p["device"]["name"] == "SHT4x"]
    m = devices._i2c_command_table(pack, txs).messages[1]
    assert m["text"].endswith(", wrong CRC") and "values" not in m
    burst = [0] * 6 + [0xF5, 0x20] + [0] * 6
    (d,) = found([W(0x68, 0x75), R(0x68, 0x68), W(0x68, 0x6B, 0), W(0x68, 0x3B), R(0x68, *burst)])
    assert [m["text"] for m in d["messages"]] == [
        "read WHO_AM_I: 68", "write PWR_MGMT_1: 00",
        f"read ACCEL_XOUT: {bytes(burst).hex(' ')} (temperature 28.34 \u00b0C)"]
    (d,) = found([W(0x40, 0xFF), R(0x40, 0x22, 0x60), W(0x40, 1), R(0x40, 0xFF, 0x38), W(0x40, 2), R(0x40, 0x0A, 0x50)])
    assert [m["text"] for m in d["messages"]][1:] == ["read Shunt Voltage: ff 38 (shunt voltage -0.5000 mV)",
                                                      "read Bus Voltage: 0a 50 (bus voltage 3.300 V)"]


def test_a_maker_s_number_is_no_part_s():
    """0x5449 is Texas Instruments', which an INA226 and an HDC1080 both give."""
    assert not found([W(0x40, 0xFE), R(0x40, 0x54, 0x49), W(0x40, 0), R(0x40, 0x61, 0x23)])


def test_a_sensor_s_values_each_in_its_own_way():
    (d,) = found([W(0x18, 7), R(0x18, 4, 0), W(0x18, 5), R(0x18, 0xC1, 0x94), W(0x18, 5), R(0x18, 0x1F, 0xF8)])
    assert [m["values"][0]["value"] for m in d["messages"][1:]] == [25.25, -0.5]         # (its flags on top)
    (d,) = found([W(0x5C, 0x0F), R(0x5C, 0xB1), W(0x5C, 0x28), R(0x5C, 0x00, 0x50, 0x3F, 0xC4, 0x09)])
    assert d["messages"][1]["text"].endswith("(pressure 1013.00 hPa, temperature 25.00 \u00b0C)")
    (d,) = found([W(0x48, 0x0F), R(0x48, 1, 0x17), W(0x48, 0), R(0x48, 0x0C, 0x80), W(0x48, 0), R(0x48, 0xFF, 0x80)])
    assert [m["values"][0]["value"] for m in d["messages"][1:]] == [25.0, -1.0]


def test_an_si7021_with_its_checks_or_without():
    def word(v):
        w = v.to_bytes(2, "big")
        return w + bytes([devices.crc8(w, 0x31, 0)])
    (d,) = found([W(0x40, 0xF3), R(0x40, *word(0x683A)), W(0x40, 0xF5), R(0x40, *word(0x7C80))])
    assert (d["device"], d["level"]) == ("Si7021 / HTU21D / SHT21", "identified")
    assert [m["text"] for m in d["messages"] if "response_to" in m] == [
        "measure temperature: temperature 24.69 \u00b0C", "measure humidity: humidity 54.79 %RH"]
    (d,) = found([W(0x40, 0xF5), R(0x40, 0x7C, 0x80), W(0x40, 0xE0), R(0x40, 0x68, 0x3A)] * 2)
    assert (d["level"], d["messages"][3]["values"][0]["value"]) == ("consistent", 24.69)


def test_a_light_sensor_told_once_and_read_on_and_on():
    (d,) = found([W(0x23, 0x01), W(0x23, 0x10)] + [R(0x23, 0x01, 0x2C)] * 3)
    assert (d["device"], d["level"]) == ("BH1750", "consistent")
    assert [m["text"] for m in d["messages"]] == ["power on", "measure continuously, 1 lx steps"] + [
        "measure continuously, 1 lx steps: light 250.0 lx"] * 3
    # a port expander there: its registers are none of these; one read is too little
    assert not found([W(0x23, 0x00, 0xFF), W(0x23, 0x12), R(0x23, 0x01, 0x2C), W(0x23, 0x12), R(0x23, 0x01, 0x2C)])
    assert not found([W(0x23, 0x10), R(0x23, 0x01, 0x2C)])


def test_an_aht20_with_its_check_or_without():
    """Many programs stop before the check; and one is asked whether it is ready by a read of one byte."""
    raw = (0x80000 << 20 | 0x60000).to_bytes(5, "big")                  # 50 %RH, 25 degrees
    whole = b"\x18" + raw
    whole += bytes([devices.crc8(whole, 0x31, 0xFF)])
    ask = [W(0x38, 0xBE, 0x08, 0x00), W(0x38, 0xAC, 0x33, 0x00)]
    said = "measure: humidity 50.00 %RH, temperature 25.00 \u00b0C"
    (d,) = found([*ask, R(0x38, 0x98), R(0x38, *whole)])
    assert (d["device"], d["level"], d["evidence"]["crc_passed"]) == ("AHT20", "consistent", 1)
    assert [m["text"] for m in d["messages"]] == ["set up: 08 00", "measure: 33 00", "measure: 98", said]
    (d,) = found([*ask, R(0x38, *whole[:6]), ask[1], R(0x38, *whole[:6])])
    assert (d["level"], d["messages"][-1]["text"], d["messages"][-1]["crc_ok"]) == ("consistent", said, None)
    assert not found([*ask, R(0x38, *whole[:6], whole[6] ^ 1)])


def test_a_converter_s_volts_by_the_range_set():
    (d,) = found([W(0x48, 1, 0xC3, 0x83), W(0x48, 1), R(0x48, 0x43, 0x83), R(0x48, 0xC3, 0x83), W(0x48, 0),
                  R(0x48, 0x67, 0x20), W(0x48, 1, 0x84, 0x83), W(0x48, 0), R(0x48, 0xFF, 0x00)])
    assert (d["device"], d["level"]) == ("ADS1115 / ADS1015", "consistent")
    assert [m["text"] for m in d["messages"]] == [
        "measure AIN0, \u00b14.096 V", "measuring", "ready", "AIN0 3.30000 V",
        "measure AIN0 - AIN1, \u00b12.048 V, again and again", "AIN0 - AIN1 -0.01600 V"]
    # others at its address: a TMP102 (its lowest bits), an LM75 (a byte of settings), an INA219 (register 0 is written)
    assert not found([W(0x48, 1, 0x60, 0xA0), W(0x48, 0), R(0x48, 0x19, 0x00)])
    assert not found([W(0x48, 1, 0x03), W(0x48, 0), R(0x48, 0x19, 0x00)])
    assert not found([W(0x48, 0, 0x39, 0x9F), W(0x48, 1), R(0x48, 0x19, 0x03)])


def test_two_of_a_part_are_two():
    """Each address by itself: what one is asked is not answered by the other; and what an address alone may be."""
    a, b = words(0x6123, 0x8abc), words(0x7000, 0x4000)
    txs = [W(0x44, 0x24, 0), W(0x45, 0x24, 0), R(0x44, *a), R(0x45, *b)]
    got = found(txs)
    assert [(d["device"], d["evidence"]["address"], len(d["messages"])) for d in got] == [("SHT30", 0x44, 2),
                                                                                         ("SHT30", 0x45, 2)]
    named = [(d["evidence"]["address"], d["evidence"]["chips"])
             for d in found([*txs, W(0x76, 0xF7), R(0x76, 1)], every=True) if d["level"] == "address_only"]
    # (what has the register read first)
    assert named == [(0x76, ["BME280", "BMP280", "BME680 / BME688", "BMP388", "BMP390"])]
    # none whose identity was read and is another
    named = [d["evidence"]["chips"] for d in found([W(0x76, 0xD0), R(0x76, 0x99)], every=True)]
    assert named == [["BMP388", "BMP390"]]


def test_a_clock_by_the_time_it_tells():
    """No register names it: seven numbers that are a time, each time they are read, do."""
    now = [0x05, 0x31, 0x15, 0x01, 0x27, 0x92, 0x26]                    # (its century bit set)
    (d,) = found([W(0x68, 0, *now), W(0x68, 0), R(0x68, 0x06, 0x31, 0x63, *now[3:]), W(0x68, 0x11),
                  R(0x68, 0x19, 0x40)])
    assert (d["device"], d["level"]) == ("DS3231 / DS1307", "consistent")
    assert [m["text"] for m in d["messages"]] == ["set the time: 2026-12-27 15:31:05",
                                                  "read the time: 2026-12-27 15:31:06",
                                                  "read Temperature: 19 40 (temperature 25.25 \u00b0C)"]
    assert not found([W(0x68, 0), R(0x68, *now), W(0x68, 0), R(0x68, *now[:5], 0x13, 0x26)])      # (no 13th month)
    (d,) = found([W(0x51, 2), R(0x51, 0x05, 0x31, 0x15, 0x27, 0x00, 0x12, 0x26)])
    assert (d["device"], d["messages"][0]["time"]) == ("PCF8563", "2026-12-27 15:31:05")
    assert not found([W(0x51, 0, *range(16))] * 3)                       # (a memory at its address)


SETUP = [0xAE, 0xD5, 0x80, 0xA8, 0x3F, 0xD3, 0x00, 0x40, 0x8D, 0x14, 0x20, 0x00, 0xA1, 0xC8, 0xDA, 0x12, 0x81, 0xCF,
         0xD9, 0xF1, 0xDB, 0x40, 0xA4, 0xA6, 0x2E, 0xAF]
WINDOW = [0x21, 0, 127, 0x22, 0, 7]


@pytest.mark.parametrize("each", [True, False], ids=["a byte a transaction", "all in one"])
def test_an_oled_set_up_and_drawn(each):
    setup = [W(0x3C, 0, c) for c in SETUP + WINDOW] if each else [W(0x3C, 0, *SETUP), W(0x3C, 0, *WINDOW)]
    (d,) = found(setup + [W(0x3C, 0x40, *range(16))] * 4)
    assert (d["device"], d["level"], d["evidence"]["address"]) == ("SSD1306", "identified", 0x3C)
    assert [m["text"] for m in d["messages"]] == [
        "display off", "clock 0x80", "64 rows", "moved up 0 rows", "starts at row 0", "charge pump on",
        "drawn row by row", "right to left", "bottom to top", "row wiring 0x12", "contrast 207", "precharge 0xf1",
        "row level 0x40", "shows what is drawn", "not inverted", "scrolling off", "display on", "columns 0 to 127",
        "pages 0 to 7", "pixels, 64 bytes"]
    # each where its own bytes are, none over another
    ms = d["messages"]
    assert all(a["s"] < a["e"] < b["s"] for a, b in zip(ms, ms[1:]))
    if not each:
        byte = 9 / 400e3 * 8e6
        assert abs(ms[1]["e"] - ms[1]["s"] - 2 * byte) < 0.1 * byte and abs(ms[4]["e"] - ms[4]["s"] - byte) < 0.1 * byte


def test_an_oled_drawn_a_page_at_a_time():
    page = [[W(0x3C, 0x80, 0xB0 + p, 0x80, 0x02, 0x80, 0x10), W(0x3C, 0x40, *[p] * 16)] for p in range(4)]
    (d,) = found(sum(page, []))
    assert (d["device"], d["level"]) == ("SSD1306 / SH1106", "consistent")
    assert [m["text"] for m in d["messages"]][:4] == ["page 0", "column low 2", "column high 0", "pixels, 16 bytes"]


def test_no_oled_where_another_part_is():
    def of(*bs):
        return oled.read([{"rw": "write", "addr_ack": True, "bytes": bytes(b), "s": 0, "e": 9} for b in bs])
    assert of(SETUP) is None                                    # (no control byte)
    assert of(*[[0, *range(16)]] * 9) is None                   # a memory written from its first place
    assert of(*[[0x40, *range(16)]] * 9) is None                # and from its 64th: pixels alone say nothing
    assert of([0, 0x8D, 0x55], [0, 0xA8, 0x05], [0, 0xAE], [0, 0xAF], [0, 0xA6], [0, 0xD3, 0xFF]) is None
