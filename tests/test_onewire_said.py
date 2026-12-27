"""What a 1-Wire bus's bytes say in words: a DS18B20's search, conversion and temperature. The CRC's check here is a
register of bits of its own."""
import numpy as np
import pytest

from wireskein import decode
from wireskein._engine import gen


def crc(b):
    reg = [0] * 8                       # x^8 + x^5 + x^4 + 1, a bit at a time
    for x in b:
        for k in range(8):
            top = reg[7] ^ (x >> k & 1)
            reg = [top, *reg[:3], reg[3] ^ top, reg[4] ^ top, *reg[5:7]]
    return sum(v << 7 - k for k, v in enumerate(reg))


def pad(raw, config=0x7F):
    b = (raw & 0xFFFF).to_bytes(2, "little") + bytes([0x4B, 0x46, config, 0xFF, 0x0C, 0x10])
    return b + bytes([crc(b)])


ROM = bytes.fromhex("28ff641e8d1603")
ROM += bytes([crc(ROM)])


def read(*sent, **how):
    w, t = gen.Wave(1), 1e-3
    for b in sent:
        t = gen.onewire(w, t, b, **how) + 5e-3
    cap = gen.quantize({"DQ": w}, 1e6, t, np.random.default_rng(0))
    (c,) = [c for c in decode.export(decode.analyze(cap), cap)["claims"] if c["protocol"] == "onewire"]
    return c["result"]["resets"]


@pytest.mark.parametrize("raw, config, shown", [
    (0x0191, 0x7F, "25.0625"), (0x0550, 0x7F, "85"), (-0x5E, 0x7F, "-5.875"), (0x0197, 0x1F, "25")])
def test_a_temperature(raw, config, shown):
    """A lower resolution leaves the lowest bits unset."""
    a, b = read(b"\xcc\x44", b"\xcc\xbe" + pad(raw, config))
    assert a["text"] == "skip ROM, convert temperature" and "values" not in a
    assert b["text"] == f"skip ROM, read scratchpad: {shown} \u00b0C" and b["checksum_ok"] is True
    assert b["values"] == [{"name": "temperature", "value": float(shown), "unit": "\u00b0C"}]
    assert a["s"] < a["e"] < b["s"] < b["e"]


def test_a_device_by_its_number():
    wrong = bytes([0xCC, 0xBE]) + pad(0x0191)[:-1] + b"\x00"
    search = sum((v | (1 - v) << 1 | v << 2) << 3 * k
                 for k, v in enumerate(int.from_bytes(ROM, "little") >> k & 1 for k in range(64)))
    a, b, c, d = read(b"\x33" + ROM, b"\x55" + ROM + b"\x44", b"\xf0" + search.to_bytes(24, "little"), wrong)
    name = "DS18B20 " + ROM.hex()
    assert [x["text"] for x in (a, b, c)] == [f"read ROM: {name}", f"match ROM {name}, convert temperature",
                                              f"search ROM: {name}"]
    assert a["rom"] == c["rom"] == ROM.hex() and a["checksum_ok"] is True
    assert d["checksum_ok"] is False and "values" not in d


def test_two_thermometers_on_one_line():
    """The master's ones and zeros, its short start of each bit read, and each device's own length of a zero: four
    lengths of low, where a code has two or three. The CRCs hold: it is sure."""
    roms = [ROM, bytes.fromhex("28ee8754251602")]
    roms[1] += bytes([crc(roms[1])])
    w, t = gen.Wave(1), 1e-3
    for k in range(4):
        w.set(t, 0)
        w.set(t + 490e-6, 1)
        w.set(t + 520e-6, 0)
        w.set(t + 640e-6, 1)
        t += 1e-3
        sent, back = b"\x55" + roms[k % 2] + b"\xbe", pad(0x0191 + k)
        for data, one, zero in ((sent, 9e-6, 62e-6), (back, 2e-6, (27e-6, 38e-6)[k % 2])):
            for x in data:
                for n in range(8):
                    w.set(t, 0)
                    w.set(t + (one if x >> n & 1 else zero), 1)
                    t += 72e-6
        t += 5e-3
    cap = gen.quantize({"DQ": w}, 1e6, t, np.random.default_rng(0))
    (c,) = decode.export(decode.analyze(cap), cap)["claims"]
    assert (c["protocol"], c["verdict"]) == ("onewire", "confirmed")
    assert [r["rom"] for r in c["result"]["resets"]] == [roms[k % 2].hex() for k in range(4)]
