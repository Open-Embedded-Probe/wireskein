"""The common parts on an I2C bus told by their definitions (decl/devices/i2c), and a small OLED display's commands
(_engine/oled.py). Waveforms made here."""
import numpy as np
import pytest
import rust_upper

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


def found(txs, every=False, wait=0.0):
    scl, sda, t = gen.Wave(1), gen.Wave(1), 0.1e-3
    for x in txs:
        t = gen.i2c(scl, sda, t, [x], 400e3) + wait
    cap = gen.quantize({"SCL": scl, "SDA": sda}, 8e6, t + 0.1e-3, np.random.default_rng(2))
    claims = decode.export(decode.analyze(cap), cap, "all")["claims"]
    rust_upper.same(cap, claims)
    (c,) = claims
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
      ("BMP390", 0x77, 0x00, [0x60]), ("APDS-9960", 0x39, 0x92, [0xAB]), ("HMC5883L", 0x1E, 0x0A, [0x48, 0x34, 0x33]),
      ("LIS3MDL | LSM9DS1 magnetometer", 0x1C, 0x0F, [0x3D]), ("LSM9DS1", 0x6B, 0x0F, [0x68]),
      ("HTS221", 0x5F, 0x0F, [0xBC]), ("LPS25HB", 0x5C, 0x0F, [0xBD]), ("STHS34PF80", 0x5A, 0x0F, [0xD3]),
      ("ICM-20948", 0x69, 0x00, [0xEA]), ("MPU-6886", 0x68, 0x75, [0x19]), ("ICM-42688-P", 0x68, 0x75, [0x47]),
      ("BMI270", 0x68, 0x00, [0x24]), ("BMI160", 0x69, 0x00, [0xD1]), ("BMM150", 0x10, 0x40, [0x32]),
      ("FXOS8700", 0x1F, 0x0D, [0xC7]), ("MMA8451", 0x1D, 0x0D, [0x1A]), ("MPL3115A2", 0x60, 0x0C, [0xC4]),
      ("DPS310", 0x77, 0x0D, [0x10]), ("TSL2591", 0x29, 0xB2, [0x50]), ("TCS34725", 0x29, 0x92, [0x44]),
      ("CCS811", 0x5B, 0x20, [0x81]), ("LTR390", 0x53, 0x06, [0xB2]), ("PAJ7620U2", 0x73, 0x01, [0x76]),
      ("MAX30100", 0x57, 0xFF, [0x11]), ("MAX17048 / MAX17049", 0x36, 0x08, [0x00, 0x12]),
      ("INA260", 0x41, 0xFF, [0x22, 0x70]), ("INA3221", 0x40, 0xFF, [0x32, 0x20]),
      ("QMI8658", 0x6B, 0x00, [0x05]), ("BMA423", 0x19, 0x00, [0x13]), ("BMA400", 0x14, 0x00, [0x90]),
      ("BMP581", 0x47, 0x01, [0x50]), ("LIS2DW12", 0x19, 0x0F, [0x44]),
      ("LIS2MDL / LSM303AGR magnetometer", 0x1E, 0x4F, [0x40]), ("ISM330DHCX", 0x6A, 0x0F, [0x6B]),
      ("LSM6DSV16X", 0x6B, 0x0F, [0x70]), ("LPS22DF / LPS28DFW", 0x5D, 0x0F, [0xB4]),
      ("ICM-20602", 0x68, 0x75, [0x12]), ("ICM-20608", 0x69, 0x75, [0xAF]), ("ICM-42670-P", 0x68, 0x75, [0x67]),
      ("FXAS21002C", 0x21, 0x0C, [0xD7]), ("KXTJ3", 0x0E, 0x0F, [0x35]), ("MMC5603", 0x30, 0x39, [0x10]),
      ("MMC5983MA", 0x30, 0x2F, [0x30]), ("AK8963", 0x0C, 0x00, [0x48]), ("AK09916", 0x0C, 0x01, [0x09]),
      ("TMAG5273", 0x35, 0x0E, [0x49, 0x54]), ("VEML7700", 0x10, 0x07, [0x81, 0xC4]),
      ("VEML6075", 0x10, 0x0C, [0x26, 0x00]), ("VCNL4040", 0x60, 0x0C, [0x86, 0x01]),
      ("LTR-303 / LTR-329", 0x29, 0x86, [0xA0]), ("LTR-553 / LTR-559", 0x23, 0x86, [0x92]),
      ("BH1745", 0x38, 0x92, [0xE0]), ("TSL2561", 0x39, 0x8A, [0x50]), ("AS7341", 0x39, 0x92, [0x24]),
      ("OPT3001", 0x44, 0x7F, [0x30, 0x01]), ("SI1145", 0x60, 0x00, [0x45]), ("HDC2080", 0x40, 0xFE, [0xD0, 0x07]),
      ("TMP116", 0x49, 0x0F, [0x11, 0x16]), ("ENS160", 0x53, 0x00, [0x60, 0x01]),
      ("MCP9600", 0x67, 0x20, [0x40, 0x12]), ("AXP2101", 0x34, 0x03, [0x4A]), ("AXP192", 0x34, 0x03, [0x03]),
      ("INA228", 0x40, 0x3F, [0x22, 0x81]), ("INA238", 0x45, 0x3F, [0x23, 0x81]),
      ("BQ27441", 0x55, 0x00, [0x21, 0x04]), ("FUSB302", 0x22, 0x01, [0x91]), ("PAC1934", 0x10, 0xFD, [0x5B]),
      ("FT6206 / FT6236 / FT6336", 0x38, 0xA3, [0x64]), ("CST816", 0x15, 0xA7, [0xB4]),
      ("CAP1188", 0x29, 0xFD, [0x50]), ("CAP1203", 0x28, 0xFD, [0x6D]), ("AW9523", 0x58, 0x10, [0x23]),
      ("EMC2101", 0x4C, 0xFD, [0x16]), ("ES8311", 0x18, 0xFD, [0x83, 0x11]),
      ("ES7210", 0x40, 0xFD, [0x72]), ("OV2640", 0x30, 0x0A, [0x26]), ("OV7670", 0x21, 0x0A, [0x76]),
      ("GC0308", 0x21, 0x00, [0x9B]), ("GC2145", 0x3C, 0xF0, [0x21]),
      ("BQ25895", 0x6A, 0x14, [0x39]), ("NAU7802", 0x2A, 0x1F, [0x0F]), ("BMI088 accelerometer", 0x18, 0x00, [0x1E]),
      ("BMI088 / BMI055 gyroscope", 0x68, 0x00, [0x0F]), ("QMA7981", 0x12, 0x00, [0xE7]),
      ("QMA6100P", 0x12, 0x00, [0x90]), ("SC7A20", 0x19, 0x0F, [0x11]), ("LIS331 / H3LIS331", 0x18, 0x0F, [0x32]),
      ("L3G4200D", 0x69, 0x0F, [0xD3]), ("LPS22HH", 0x5C, 0x0F, [0xB3]), ("STTS22H", 0x3F, 0x01, [0xA0]),
      ("ENS210", 0x43, 0x00, [0x10, 0x02]), ("ISL29125", 0x44, 0x00, [0x7D]),
      ("FDC2214 / LDC1614", 0x2A, 0x7F, [0x30, 0x55]), ("FDC1004", 0x50, 0xFF, [0x10, 0x04]),
      ("TMP1075", 0x48, 0x0F, [0x75, 0x00]), ("OPT4001 / OPT4048", 0x44, 0x11, [0x08, 0x21]),
      ("VCNL4010 / VCNL4020", 0x13, 0x81, [0x21]), ("VCNL4200", 0x51, 0x0E, [0x58, 0x10]),
      ("MAX17055", 0x36, 0x21, [0x10, 0x40]), ("AT42QT1070", 0x1B, 0x00, [0x2E]),
      ("STMPE610 / STMPE811", 0x41, 0x00, [0x08, 0x11]), ("MAG3110", 0x0E, 0x07, [0xC4]),
      ("IST8310", 0x0E, 0x00, [0x10]), ("QMC5883P", 0x2C, 0x00, [0x80]), ("BMM350", 0x14, 0x00, [0x7F, 0x7F, 0x33]),
      ("BMI323", 0x68, 0x00, [0, 0, 0x43, 0]), ("BMA253 / BMA250E / BMX055 accelerometer", 0x18, 0x00, [0xFA]),
      ("ADT7410 / ADT7420", 0x48, 0x0B, [0xCB]), ("AK09918", 0x0C, 0x01, [0x0C]), ("QMC6309", 0x7C, 0x00, [0x90]),
      ("SPA06-003", 0x77, 0x0D, [0x11]), ("LIS2DUX12 / LIS2DUXS12", 0x19, 0x0F, [0x47]),
      ("LSM303D", 0x1D, 0x0F, [0x49]),
      ("AM1805 / AB1805", 0x69, 0x28, [0x18, 0x05]), ("PI4IOE5V6408", 0x43, 0x01, [0xA2]),
      ("CW2015", 0x62, 0x00, [0x6F]),
      ("AS7343", 0x39, 0x5A, [0x81]), ("ICP-20100", 0x63, 0x0C, [0x63]), ("MMA8452Q / MMA8453Q", 0x1D, 0x0D, [0x2A]),
      ("CS43L22", 0x4A, 0x01, [0xE3])]
WIDE = [("IMX219", 0x10, 0x0000, 0x0219, 0x015A, "COARSE_INTEGRATION_TIME"),
        ("IMX477", 0x1A, 0x0016, 0x0477, 0x0204, "ANALOG_GAIN"),
        ("IMX708", 0x1A, 0x0016, 0x0708, 0x0340, "FRM_LENGTH_LINES"),
        ("OV5647", 0x36, 0x300A, 0x5647, 0x380E, "VTS"), ("OV3660", 0x3C, 0x300A, 0x3660, 0x3008, "SYSTEM_CTROL0"),
        ("VL53L3CX", 0x29, 0x010F, 0xEAAA, 0x0087, "SYSTEM_MODE_START"),
        ("VL53L5CX / VL53L7CX", 0x29, 0x0000, 0xF002, 0x7FFF, "page"),
        ("WM8994", 0x1A, 0x0000, 0x8994, 0x0208, "Clocking (1)")]


@pytest.mark.parametrize("name,addr,reg,value,then,said", WIDE, ids=[x[0] for x in WIDE])
def test_a_part_of_registers_with_two_bytes_of_a_number(name, addr, reg, value, then, said):
    two = [n.to_bytes(2, "big") for n in (reg, value, then)]
    (d,) = found([W(addr, *two[0]), R(addr, *two[1]), W(addr, *two[2], 1, 2)])
    assert (d["device"], d["level"]) == (name, "identified")
    assert d["messages"][1]["text"] == f"write {said}: 01 02"


@pytest.mark.parametrize("name,addr,reg,value", ID, ids=[x[0] for x in ID])
def test_a_part_by_its_identity(name, addr, reg, value):
    (d,) = found([W(addr, reg), R(addr, *value), W(addr, 0x20, 0x57), W(addr, reg), R(addr, *value)])
    assert (d["device"], d["level"]) == (name, "identified")
    # another value there is another part (every byte another: a part may send some before its number)
    assert not found([W(addr, reg), R(addr, *(v ^ 0x80 for v in value)), W(addr, 0x20, 0x57)])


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
    # (its measuring time set in two halves, as a program does that adapts to the light)
    (d,) = found([W(0x23, 0x01), W(0x23, 0x42), W(0x23, 0x65), W(0x23, 0x20), R(0x23, 0x00, 0x29)])
    assert [m["text"] for m in d["messages"]][1:3] == ["measuring time, upper bits", "measuring time, lower bits"]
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
    (d,) = found([W(0x48, 0, 0x39, 0x9F), W(0x48, 1), R(0x48, 0x19, 0x03)])
    assert d["device"] == "INA219"


def test_a_bus_s_switch_and_what_is_behind_it():
    """One bit for each channel, and others spoken to between; at the same addresses there are other parts."""
    seen = [W(0x44, 0x24, 0), R(0x44, *words(0x6123, 0x8abc))]
    got = found([W(0x70, 0x01), *seen, W(0x70, 0x20), *seen, W(0x70, 0)])
    assert {(d["device"], d["level"]) for d in got} == {("SHT30", "identified"), ("TCA9548A / PCA9548A", "consistent")}
    d = next(d for d in got if d["level"] == "consistent")
    assert [m["text"] for m in d["messages"]] == ["ch 0", "ch 5", "no channel"]
    # one channel only: where it is read back
    assert len(found([W(0x71, 0x04), *seen])) == 1
    d = next(d for d in found([W(0x71, 0x04), R(0x71, 0x04), *seen]) if d["level"] == "consistent")
    assert [m["text"] for m in d["messages"]] == ["ch 2", "read back: ch 2"]
    # nothing goes on behind it; it does not say what it was told
    assert not found([W(0x70, 0x01), W(0x70, 0x02), W(0x70, 0)])
    assert len(found([W(0x70, 0x01), R(0x70, 0x03), *seen, W(0x70, 0x02), *seen])) == 1


def test_parts_of_one_address_behind_a_switch_are_told_apart():
    """Each on its channel, read by itself: its own values; what answers whichever is open is before the switch."""
    from wireskein.summary import devices_of, measured, measured_text, part_text

    def at(t):                                          # an SHT30's answer, at so many degrees
        return [W(0x44, 0x24, 0), R(0x44, *words(round((t + 45) / 175 * 65535), 0x8abc))]
    show = [W(0x3C, 0x80, 0xAE), W(0x3C, 0x00, 0x8D, 0x14), W(0x3C, 0x80, 0xAF), W(0x3C, 0x40, *[0x55] * 16)]
    loop = [W(0x70, 0x01), *at(20), W(0x70, 0x20), *at(30), W(0x48, 0), R(0x48, 0x19, 0x00), W(0x70, 0), *show]
    got = found(loop * 2, every=True)
    parts = [part_text(d) for d in devices_of(got)]
    assert [p for p in parts if p.startswith("SHT30")] == ["SHT30 0x44 ch 0", "SHT30 0x44 ch 5"]
    assert all("behind" not in d["evidence"] for d in got if d["evidence"]["address"] in (0x3C, 0x70))
    assert next(d for d in got if d["evidence"]["address"] == 0x48)["evidence"]["behind"] == {"channel": 5,
                                                                                              "switch": 0x70}
    vs = [v for v in measured("i2c", {}, [d for d in got if d["device"] == "SHT30"]) if v["name"] == "temperature"]
    assert [round(v["value"]) for v in vs] == [20, 30]
    assert measured_text(vs).startswith("SHT30 0x44 ch 0: temperature 20")
    # taken up in the middle of the loop: what was open is what comes before the first chosen
    ds = [d for d in found([*at(30), *loop, *loop]) if d["device"] == "SHT30"]
    assert [len(d["messages"]) for d in ds] == [4, 4]
    ds = [d for d in found([*at(30), W(0x70, 1), *at(20), W(0x70, 32), *at(30), W(0x70, 1), *at(20)])
          if d["device"] == "SHT30"]
    assert [(d["evidence"]["behind"]["channel"], len(d["messages"])) for d in ds] == [(0, 4), (5, 4)]
    # one that said what it is once, and answers on every channel, is one: before the switch
    chip = [W(0x76, 0xD0), R(0x76, 0x60)]
    ask = [W(0x76, 0xF3), R(0x76, 0x00)]
    ds = [d for d in found([W(0x70, 1), *chip, *at(20), *ask, W(0x70, 32), *at(30), *ask]) if "BME280" in d["device"]]
    assert len(ds) == 1 and "behind" not in ds[0]["evidence"]


def test_the_digits_of_a_led_driver():
    show = [0x06, 0, 0x5B, 0, 0x02, 0, 0x4F, 0, 0x66]
    (d,) = found([W(0x70, 0x21), W(0x70, 0x81), W(0x70, 0xEF), W(0x70, 0, *show), W(0x70, 0, *[0] * 16),
                  W(0x70, 0, 0x3C, 0x42, 0xA5), W(0x70, 0x85)])
    assert (d["device"], d["level"]) == ("HT16K33", "consistent")
    assert [m["text"] for m in d["messages"]] == ["clock on", "display on", "brightness 16/16", '"12:34"', "clear",
                                                  "show: 3c 42 a5", "display on, blinking once a second"]
    assert not found([W(0x70, 0x21), W(0x70, 0x81), W(0x70, 0xEF)])


def test_a_battery_pack():
    def word(reg, v):
        b = v.to_bytes(2, "little")
        return [W(0x0B, reg), R(0x0B, *b, devices.crc8(bytes([0x16, reg, 0x17]) + b, 0x07, 0))]
    (d,) = found([*word(0x09, 12345), *word(0x0A, 65536 - 850), *word(0x08, 2982), *word(0x0D, 87)])
    assert (d["device"], d["level"]) == ("Smart Battery", "identified")
    said = [m["text"].partition("(")[2] for m in d["messages"]]
    assert said == ["voltage 12.345 V)", "current -0.850 A)", "temperature 25.05 \u00b0C)", "charge 87 %)"]
    # asked only for what a cell's gauge at its address has too
    (d,) = found([*word(0x09, 4100), *word(0x0D, 87)])
    assert d["device"] == "LC709203F | Smart Battery"
    # with no check asked for: by its chemistry
    (d,) = found([W(0x0B, 0x22), R(0x0B, 4, *b"LION"), W(0x0B, 0x09), R(0x0B, 0x39, 0x30)])
    assert (d["device"], d["level"]) == ("Smart Battery", "identified")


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
    assert named == [(0x76, ["BME280", "BMP280", "BME680 / BME688", "BMP388", "BMP390", "DPS310",
                             "IS31FL3731", "SPA06-003", "SRF02 / SRF08"])]
    # none whose identity was read and is another
    named = [d["evidence"]["chips"] for d in found([W(0x76, 0xD0), R(0x76, 0x99)], every=True)]
    assert named == [["BMP388", "BMP390", "DPS310", "IS31FL3731", "SPA06-003", "SRF02 / SRF08"]]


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
    assert (d["device"], d["messages"][0]["time"]) == ("PCF8563 / RTC-8564", "2026-12-27 15:31:05")
    assert not found([W(0x51, 0, *range(16))] * 3)                       # (a memory at its address)
    day_first = [0x05, 0x31, 0x15, 0x27, 0x00, 0x12, 0x26]
    for name, addr, first, sent in (("PCF85063", 0x51, 4, day_first), ("PCF8523", 0x68, 3, day_first),
                                    ("RV-3028", 0x52, 0, now[:5] + [0x12, 0x26]),
                                    ("RX8900 / RX8025T", 0x32, 0, now[:3] + [0x01, 0x27, 0x12, 0x26]),
                                    ("MCP7940", 0x6F, 0, [0x85, *now[1:3], 0x29, 0x27, 0x12, 0x26])):
        (d,) = found([W(addr, first), R(addr, *sent)] * 2)
        assert (d["device"], d["messages"][0]["time"]) == (name, "2026-12-27 15:31:05")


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


def test_a_part_whose_registers_have_numbers_of_two_bytes():
    (d,) = found([W(0x29, 1, 0x0F), R(0x29, 0xEA, 0xCC), W(0x29, 0, 0x96), R(0x29, 0x01, 0x2C)])
    assert (d["device"], d["level"], d["messages"][1]["text"]) == (
        "VL53L1X", "identified", "read RESULT_FINAL_RANGE: 01 2c (distance 300 mm)")
    (d,) = found([W(0x29, 0, 0), R(0x29, 0xB4)])
    assert (d["device"], d["level"]) == ("VL6180X", "identified")


def led(k, off):
    return W(0x40, 6 + 4 * k, 0, 0, off & 255, off >> 8)


def ir(register, raw):
    """A word of an MLX90614 with its check."""
    d = bytes([raw & 255, raw >> 8])
    return [W(0x5A, register), R(0x5A, *d, devices.crc8(bytes([0xB4, register, 0xB5]) + d, 7, 0))]


NO_IDENTITY = [
    ("LM75 / TMP102", "consistent", [W(0x48, 0)] + [R(0x48, 0x18 + k, 0x10 * k) for k in range(6)]
     + [W(0x48, 1, 0x60, 0xA0), W(0x48, 3, 0x50, 0)],
     {1: "read TEMPERATURE: 19 10 (temperature 25.06 \u00b0C)", 6: "write CONFIG: 60 a0",
      7: "write T_HIGH: 50 00 (upper limit 80.00 \u00b0C)"}),
    ("AS5600", "consistent", [x for k in range(5) for x in (W(0x36, 0x0C), R(0x36, k, 0x37 + k))],
     {4: "read RAW_ANGLE: 04 3b (angle 95.2 \u00b0)"}),
    ("INA219", "consistent", [W(0x40, 5, 0x10, 0), W(0x40, 0, 0x39, 0x9F), W(0x40, 2), R(0x40, 0x61, 0x9A),
                              W(0x40, 1), R(0x40, 0xFF, 0x9A)],
     {2: "read BUS_VOLTAGE: 61 9a (bus voltage 12.492 V)", 3: "read SHUNT_VOLTAGE: ff 9a (shunt voltage -1.02 mV)"}),
    ("PCA9685", "consistent", [W(0x40, 0, 0x10), W(0x40, 0xFE, 0x79), W(0x40, 0, 0xA0)]
     + [led(k, 300 + k) for k in range(4)],
     {1: "write PRE_SCALE: 79", 6: "write LED3: 00 00 2f 01 (on 0, off 303)"}),
    ("Wii Nunchuk", "consistent", [W(0x52, 0x40, 0), W(0x52, 0), R(0x52, 0x75, 0x7F, 0x77, 0x4F, 0x82, 0x3B)],
     {1: "read DATA: 75 7f 77 4f 82 3b"}),
    ("Wii Nunchuk", "identified", [W(0x52, 0xF0, 0x55), W(0x52, 0xFB, 0), W(0x52, 0xFA),
                                   R(0x52, 0, 0, 0xA4, 0x20, 0, 0)],
     {2: "read IDENTITY: 00 00 a4 20 00 00"}),
    ("MCP4725", "consistent", [W(0x62, 0x40, 0x10 * k + 8, 0x30) for k in range(5)],
     {0: "write DAC: 08 30 (output 3.20 %)"}),
    ("QMC5883L", "consistent", [W(0x0D, 0x0B, 1), W(0x0D, 9, 0x1D), W(0x0D, 0), R(0x0D, 1, 2, 3, 4, 5, 6)],
     {0: "write SET_RESET_PERIOD: 01", 2: "read X_LSB: 01 02 03 04 05 06"}),
    ("MPR121", "consistent", [W(0x5A, 0x80, 0x63), W(0x5A, 0x5E, 0), W(0x5A, 0x5E, 0x8F), W(0x5A, 0), R(0x5A, 4, 0)],
     {0: "write SOFT_RESET: 63", 3: "read TOUCH_STATUS: 04 00"}),
    ("GT911", "consistent", [W(0x5D, 0x81, 0x4E), R(0x5D, 0x81), W(0x5D, 0x81, 0x4F), R(0x5D, *range(8)),
                             W(0x5D, 0x81, 0x4E, 0)], {0: "read STATUS: 81", 2: "write STATUS: 00"}),
    ("GT911", "identified", [W(0x14, 0x81, 0x40), R(0x14, *b"911\0")] * 2, {0: "read PRODUCT_ID: 39 31 31 00"}),
    ("SI5351", "consistent", [W(0x60, 3, 0xFF), W(0x60, 0xB7, 0xD2), W(0x60, 0xB1, 0xAC), W(0x60, 3, 0)],
     {1: "write CRYSTAL_LOAD: d2", 2: "write PLL_RESET: ac"}),
    ("LC709203F", "identified", [x for r, v in ((9, 3700), (0x0D, 55), (7, 0xAA55)) for x in (
        W(0x0B, r), R(0x0B, v & 255, v >> 8, devices.crc8(bytes([0x16, r, 0x17, v & 255, v >> 8]), 7, 0)))],
     {0: "read CELL_VOLTAGE: 74 0e b7 (voltage 3.700 V)"}),
    ("VL53L4CD", "identified", [W(0x29, 1, 0x0F), R(0x29, 0xEB, 0xAA), W(0x29, 0, 0x96), R(0x29, 1, 0x2C)],
     {1: "read RESULT__DISTANCE: 01 2c (distance 300 mm)"}),
    ("OV5640", "identified", [W(0x3C, 0x30, 0x0A), R(0x3C, 0x56), W(0x3C, 0x30, 0x08, 0x82)],
     {1: "write SYSTEM_CTROL0: 82"}),
    ("SGP40 / SGP41", "identified", [W(0x59, 0x26, 0x0F, *words(0x8000, 0x6666)), R(0x59, *words(30000))] * 2,
     {1: "measure raw signal: VOC, raw 30000"}),
    ("SEN54 / SEN55", "identified", [W(0x69, 0, 0x21), W(0x69, 3, 0xC4),
                                     R(0x69, *words(25, 31, 33, 34, 4550, 4600, 1000, 10))] * 2,
     {2: "read values: PM1.0 2.5 ug/m3, PM2.5 3.1 ug/m3, PM4 3.3 ug/m3, PM10 3.4 ug/m3, humidity 45.50 %RH, "
         "temperature 23.00 \u00b0C, VOC index 100.0, NOx index 1.0"}),
    ("SEN63C / SEN65 / SEN66 / SEN68", "identified",
     [W(0x6B, 0, 0x21), W(0x6B, 3, 0), R(0x6B, *words(25, 31, 33, 34, 4550, 4600, 1000, 10, 612))] * 2,
     {2: "read values (SEN66): PM1.0 2.5 ug/m3, PM2.5 3.1 ug/m3, PM4 3.3 ug/m3, PM10 3.4 ug/m3, humidity 45.50 %RH, "
         "temperature 23.00 \u00b0C, VOC index 100.0, NOx index 1.0, CO2 612 ppm"}),
    ("DRV2605", "identified", [W(0x5A, 0), R(0x5A, 0xE0), W(0x5A, 4, 1)], {1: "write WAVESEQ1: 01"}),
    ("SCD30", "identified", [W(0x61, 2, 2), R(0x61, *words(1)), W(0x61, 3, 0), R(0x61, *words(0x4380, 0, 0x41C8, 0,
                                                                                               0x4230, 0))],
     {3: "read measurement: CO2 256 ppm, temperature 25.00 \u00b0C, humidity 44.00 %RH"}),
    ("SPS30", "identified", [W(0x69, 0, 0x10, *words(0x0300)), W(0x69, 3, 0),
                             R(0x69, *words(0x40A0, 0, 0x40C0, 0, 0x40E0, 0, 0x4100, 0, *[0] * 10, 0x3F00, 0))],
     {2: "read values: PM1.0 5.0 ug/m3, PM2.5 6.0 ug/m3, PM4 7.0 ug/m3, PM10 8.0 ug/m3, typical size 0.50 um"}),
    ("SFA30", "identified", [W(0x5D, 0, 6), W(0x5D, 3, 0x27), R(0x5D, *words(60, 4550, 4600))] * 2,
     {2: "read values: formaldehyde 12.0 ppb, humidity 45.50 %RH, temperature 23.00 \u00b0C"}),
    ("BQ25895", "identified", [W(0x6A, 0x14), R(0x6A, 0x39), W(0x6A, 0x0E), R(0x6A, 0xD5, 0x50, 0x20, 0x95, 0x1E)],
     {1: "read BATTERY_VOLTAGE: d5 50 20 95 1e (battery voltage 4.004 V, system voltage 3.904 V, input voltage 4.7 V, "
         "charge current 1.50 A)"}),
    ("NAU7802", "identified", [W(0x2A, 0x1F), R(0x2A, 0x0F), W(0x2A, 0x12), R(0x2A, 0xFF, 0xFF, 0x9C)],
     {1: "read ADC_OUT: ff ff 9c (raw -100)"}),
    ("seesaw", "identified", [W(0x36, 0, 1), R(0x36, 0x55), W(0x36, 0x11, 0x30), R(0x36, 0, 0, 0, 7)],
     {1: "read KNOB: 00 00 00 07"}),
    ("SGTL5000", "consistent", [W(0x0A, 0, 0x28, 1, 0xF2), W(0x0A, 0, 4, 0, 4), W(0x0A, 0, 2, 0, 0x73)],
     {0: "write REF_CTRL: 01 f2"}),
    ("TCA8418", "consistent", [W(0x34, 0x1D, 0x7F), W(0x34, 0x1E, 0xFF), W(0x34, 0x1F, 0), W(0x34, 1, 3), W(0x34, 3),
                               R(0x34, 1), W(0x34, 4), R(0x34, 0x8B), W(0x34, 2, 1)],
     {3: "write CFG: 03", 5: "read KEY_EVENT_A: 8b", 6: "write INT_STAT: 01"}),
    ("HUSB238", "consistent", [W(8, 2), R(8, 0x8A, 0x8A, 0, 0x8A, 0, 0x88), W(8, 8, 0x20), W(8, 9, 1), W(8, 0),
                               R(8, 0x2A)],
     {0: "read SRC_PDO_5V: 8a 8a 00 8a 00 88", 1: "write SRC_PDO: 20", 2: "write GO_COMMAND: 01",
      3: "read PD_STATUS0: 2a"}),
    ("LP5562", "consistent", [W(0x30, 0, 0x40), W(0x30, 8, 1), W(0x30, 0x70, 0), W(0x30, 0x0E, 0x80)],
     {0: "write ENABLE: 40", 3: "write W_PWM: 80"}),
    ("ES8388", "consistent", [W(0x10, 0x19, 4), W(0x10, 1, 0x50), W(0x10, 2, 0), W(0x10, 0x17, 0x18),
                              W(0x10, 0x18, 2), W(0x10, 0x2B, 0x80), W(0x10, 4, 0x3C)],
     {5: "write DACCONTROL21: 80", 6: "write DACPOWER: 3c"}),
    ("MLX90614", "identified", ir(6, 14800) + ir(7, 15500),
     {1: "read TOBJ1: 8c 3c f8 (temperature 36.85 \u00b0C)"}),
]


@pytest.mark.parametrize("name,level,txs,said", NO_IDENTITY, ids=[" ".join(x[:2]) for x in NO_IDENTITY])
def test_a_part_with_no_identity(name, level, txs, said):
    """By the bits of its registers that are never set, by a setting that is its usual one, or by its checks."""
    (d,) = found(txs)
    assert (d["device"], d["level"]) == (name, level)
    assert {k: d["messages"][k]["text"] for k in said} == said


def test_a_bit_that_is_never_set_there_is_another_part():
    assert not found([W(0x48, 0)] + [R(0x48, 0x18 + k, 0x10 * k + (k == 3)) for k in range(6)])
    assert not found([led(0, 300), led(1, 301), led(2, 302), W(0x40, 0x12, 0, 0, 0, 0x81)])
    assert not found(ir(6, 14800) + [W(0x5A, 7), R(0x5A, 0x8C, 0x3C, 0xF9)])


def test_a_clock_that_had_stopped():
    """It says so by a bit of its own: the DS3231 in its status, others in the seconds; written, the bit says nothing."""
    first, now = [0, 0, 0, 1, 1, 1, 0], [0x05, 0x31, 0x15, 0x01, 0x27, 0x12, 0x26]
    (d,) = found([W(0x68, 0x0F), R(0x68, 0x88), W(0x68, 0), R(0x68, *first), W(0x68, 0, *now), W(0x68, 0x0F),
                  R(0x68, 0x88), W(0x68, 0x0F, 0x08), W(0x68, 0x0F), R(0x68, 0x08), W(0x68, 0), R(0x68, *now)])
    assert [m.get("stopped", False) for m in d["messages"]] == [True] + [False] * 6
    assert d["messages"][0]["text"] == "read Status: 88, the clock had stopped: not the right time"
    (d,) = found([W(0x68, 0), R(0x68, 0x80, *first[1:])])                  # (a DS1307)
    assert d["messages"][0]["text"] == "read the time: 2000-01-01 00:00:00, the clock had stopped: not the right time"
    (d,) = found([W(0x51, 2), R(0x51, 0x85, 0x31, 0x15, 0x27, 0x00, 0x12, 0x26)])
    assert (d["device"], d["messages"][0]["stopped"]) == ("PCF8563 / RTC-8564", True)


def test_a_sensor_not_woken():
    """All its values are 0 until it is told to measure; after that a 0 is a value like another."""
    who, ask, none = [W(0x68, 0x75), R(0x68, 0x68)], W(0x68, 0x3B), R(0x68, *[0] * 14)
    (d,) = found([*who, ask, none, W(0x68, 0x6B, 0), ask, none, ask, R(0x68, *[0, 9] * 7)])
    assert (d["device"], [m.get("asleep", False) for m in d["messages"]]) == ("MPU-6050", [False, True] + [False] * 3)
    assert d["messages"][1]["text"].endswith(", all 0: still asleep")
    (d,) = found([W(0x53, 0), R(0x53, 0xE5), W(0x53, 0x32), R(0x53, *[0] * 6), W(0x53, 0x2D, 8), W(0x53, 0x32),
                  R(0x53, *[0] * 6)])
    assert (d["device"], [m.get("asleep", False) for m in d["messages"]]) == ("ADXL345", [False, True, False, False])


TEXT = b"wireskein!"
MONITOR = bytearray(128)
MONITOR[:10] = bytes.fromhex("00ffffffffffff0010ac")
MONITOR[54:72] = bytes.fromhex("023a801871382d40582c45000f282100001e")
MONITOR[72:90] = b"\0\0\0\xfc\0DELL U2415\n  "
MONITOR[127] = -sum(MONITOR) & 255


def test_a_memory():
    """By what is read back as it was written, or by its silence while it writes; a place of one byte or two."""
    (d,) = found([W(0x57, 0, 0x10, *TEXT), W(0x57, 0, 0x10), R(0x57, *TEXT), R(0x57, 1, 2)])
    assert (d["device"], d["level"], d["evidence"]["pointer_bytes"]) == ("EEPROM (24Cxx)", "consistent", 2)
    assert [m["text"] for m in d["messages"]] == [
        "write at 0x0010: 77 69 72 65 73 6b 65 69 ... (10 bytes)",
        "read at 0x0010: 77 69 72 65 73 6b 65 69 ... (10 bytes)", "read at 0x001a: 01 02"]
    asleep = [{**W(0x50), "nack_at": 0}] * 3
    (d,) = found([W(0x50, 0x10, 0x55), *asleep, W(0x50, 0x10), R(0x50, 0x55)])
    assert [m["text"] for m in d["messages"]] == [
        "write at 0x10: 55", "busy writing, asked 3 times", "read at 0x10: 55"]
    assert not found([W(0x50, 0x10), R(0x50, *TEXT)])                    # (any part is read so)
    assert not found([W(0x50, 0x10, *TEXT), W(0x50, 0x10), R(0x50, *TEXT[::-1])])


def test_a_memory_that_takes_no_writing():
    """Its WP pin is high: it answers, and what is read is what was there before."""
    ask, old = W(0x50, 0, 0x10), R(0x50, *[0xFF] * 10)
    (d,) = found([W(0x50, 0, 0x10, *TEXT), ask, old, W(0x50, 0, 0x10, *TEXT[::-1]), ask, old])
    assert (d["device"], d["evidence"]["pointer_bytes"], d["evidence"]["not_kept"]) == ("EEPROM (24Cxx)", 2, 20)
    assert [m.get("not_kept", False) for m in d["messages"]] == [True, False, True, False]
    assert d["messages"][0]["text"] == (
        "write at 0x0010: 77 69 72 65 73 6b 65 69 ... (10 bytes), not kept: read back as before")
    # what is read changed between: something was written; a few bytes; it was once silent
    assert not found([W(0x50, 0, 0x10, *TEXT), ask, old, ask, R(0x50, *TEXT[::-1])])
    assert not found([W(0x50, 0, 0x10, 1, 2), ask, old])


def test_a_writing_past_the_page_of_a_memory():
    """Its last bytes land at the page's start, as what is read back tells: old bytes after the page's end."""
    said = b"ssid=home;pass=secret;"
    (d,) = found([W(0x50, 0, 0x18, *said), W(0x50, 0, 0x18), R(0x50, *said[:8], *[0xFF] * 14)])
    assert (d["device"], d["evidence"]["pointer_bytes"], d["evidence"]["page"]) == ("EEPROM (24Cxx)", 2, 32)
    m = d["messages"][0]
    assert (m["write"], m["past_page"], m["lands_at"]) == ("0x0018", 14, "0x0000")
    assert m["text"] == ("write at 0x0018: 73 73 69 64 3d 68 6f 6d ... (22 bytes), 14 past the end of its page of 32 "
                         "bytes: they go to 0x0000")
    (d,) = found([W(0x50, 0x0C, *TEXT), W(0x50, 0x08), R(0x50, *b"skein!re")])         # (a small part: 8 bytes a page)
    assert (d["evidence"]["page"], d["messages"][0]["lands_at"]) == (8, "0x08")
    (d,) = found([W(0x50, 0, 0x10, *said[:16]), W(0x50, 0, 0x10), R(0x50, *said[:16])])       # (up to its end)
    assert "page" not in d["evidence"]
    assert not found([W(0x50, 0, 0x18, *said), W(0x50, 0, 0x18), R(0x50, *said[:5], *[0xFF] * 17)])


def test_what_a_monitor_says():
    (d,) = found([W(0x50, 0), R(0x50, *MONITOR)])
    assert (d["device"], d["level"]) == ("EDID", "identified")
    assert d["messages"][0]["text"] == "read at 0x00: monitor DELL U2415 (DEL), 1920 x 1080"


def test_two_sensors_of_one_address():
    """Two SHT40 answer at once: a bit is low where either has it low, so no checksum holds. The part is named still,
    where it is given its time to measure; a register read at once is no measurement."""
    one, other = words(0x6123, 0x6D4A), words(0x6A80, 0x5C28)
    both = bytes(a & b for a, b in zip(one, other))
    (d,) = found([W(0x44, 0xFD), R(0x44, *both)] * 2, wait=8e-3)
    assert (d["device"], d["level"], d["evidence"]["crc_failed"]) == ("SHT4x", "consistent", 4)
    assert d["messages"][1]["text"] == "measure, high precision: 60 00 40 4c 08 60, wrong CRC"
    assert found([W(0x44, 0xFD), R(0x44, *both)] * 2) == []
