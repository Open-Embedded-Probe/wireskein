"""The frames of the modules makers join by a UART (`modules`): each made here by its maker's document, its check
worked out here again."""
import functools
import struct

import numpy as np
import pytest

from wireskein import _engines, decode
from wireskein._engine import gen

pytestmark = pytest.mark.skipif(not _engines._rust.built(), reason="read by the Rust core")


def low(b):
    return bytes([sum(b) & 0xFF])


def be(x):
    return struct.pack(">H", x & 0xFFFF)


def le(x):
    return struct.pack("<H", x & 0xFFFF)


def rdm6300(tag):
    x = 0
    for k in range(0, 10, 2):
        x ^= int(tag[k:k + 2], 16)
    return b"\x02" + tag.encode() + b"%02X" % x + b"\x03"


def pms(a, b, c):
    f = b"\x42\x4d" + be(28) + b"".join(map(be, [a, b, c, a, b, c, 900, 300, 60, 5, 2, 1, 0x9700]))
    return f + be(sum(f))


def winsen(*b):
    return b"\xff" + bytes(b) + bytes([-sum(b) & 0xFF])


def dfplayer(command, value=0):
    b = bytes([0xFF, 6, command, 0]) + be(value)
    return b"\x7e" + b + be(-sum(b)) + b"\xef"


def wt901(kind, *values):
    b = bytes([0x55, kind]) + struct.pack("<4h", *values)
    return b + low(b)


def ubx(cls, ident, payload):
    b, x, y = bytes([cls, ident]) + le(len(payload)) + payload, 0, 0
    for v in b:
        x = x + v & 0xFF
        y = y + x & 0xFF
    return b"\xb5\x62" + b + bytes([x, y])


def servo(ident, what, *p):
    b = bytes([ident, len(p) + 2, what, *p])
    return b"\xff\xff" + b + bytes([~sum(b) & 0xFF])


def finger(pid, *d):
    b = bytes([pid]) + be(len(d) + 2) + bytes(d)
    return b"\xef\x01\xff\xff\xff\xff" + b + be(sum(b))


def pn532(*d):
    return b"\0\0\xff" + bytes([len(d), -len(d) & 0xFF, *d, -sum(d) & 0xFF, 0])


def xbee(*d):
    return b"\x7e" + be(len(d)) + bytes(d) + bytes([0xFF - (sum(d) & 0xFF)])


def tuya(command, data=b""):
    b = b"\x55\xaa\x03" + bytes([command]) + be(len(data)) + data
    return b + low(b)


def esp(way, command, data=b"", value=0):
    b = bytes([way, command]) + struct.pack("<HI", len(data), value) + data
    return b"\xc0" + b.replace(b"\xdb", b"\xdb\xdd").replace(b"\xc0", b"\xdb\xdc") + b"\xc0"


def mavlink(ident, extra, payload, two=False):
    b = bytes([len(payload), 0, 0, 7, 1, 1]) + ident.to_bytes(3, "little") if two \
        else bytes([len(payload), 7, 1, 1, ident])
    b, c = b + payload, 0xFFFF
    for x in b + bytes([extra]):            # (X.25's, a bit at a time)
        c ^= x
        for _ in range(8):
            c = c >> 1 ^ 0x8408 if c & 1 else c >> 1
    return (b"\xfd" if two else b"\xfe") + b + le(c)


def cse(volts, amps, watts):
    b = b"".join(struct.pack(">I", x)[1:] for x in (190000, round(190000 / volts), 16000, round(16000 / amps),
                                                     5000000, round(5000000 / watts))) + b"\x71\0\0"
    return b"\x55\x5a" + b + low(b)


def total(b):
    return bytes(b) + low(b)


def visca(*b):
    return bytes([*b, 0xFF])


def m_short(c, a):
    return b"\x10" + total([c, a]) + b"\x16"


def m_bus(*d):
    return bytes([0x68, len(d), len(d), 0x68, *d, sum(d) & 0xFF, 0x16])


def dlt645(meter, control, data):
    b = bytes([0x68, *bytes.fromhex(meter)[::-1], 0x68, control, len(data), *((x + 0x33) & 0xFF for x in data)])
    return b"\xfe\xfe" + total(b) + b"\x16"


def jbd(register, *d):
    b = bytes([0, len(d), *d])
    return bytes([0xDD, register]) + b + be(-sum(b) & 0xFFFF) + b"\x77"


def s_port(ident, what, value):
    b, c = b"\x10" + struct.pack("<HI", what, value), 0
    for x in b:
        c += x
        c = c + (c >> 8) & 0xFF
    sent = b"".join(bytes([0x7D, x ^ 0x20]) if x in (0x7D, 0x7E) else bytes([x]) for x in b + bytes([0xFF - c]))
    return b"\x7e" + bytes([ident]) + sent


def ccitt(b):
    c = 0
    for x in b:
        c ^= x << 8
        for _ in range(8):
            c = (c << 1 ^ (0x1021 if c & 0x8000 else 0)) & 0xFFFF
    return be(c)


def hdlc(b):
    c = 0xFFFF
    for x in b:
        c ^= x
        for _ in range(8):
            c = c >> 1 ^ 0x8408 if c & 1 else c >> 1
    return le(~c & 0xFFFF)


def sml(*entries):
    b = b"\x1b\x1b\x1b\x1b\1\1\1\1" + b"".join(entries)
    b += bytes(-len(b) % 4) + b"\x1b\x1b\x1b\x1b\x1a\0"
    return b + hdlc(b)


def esp3(kind, data, more=b""):
    def crc(b):
        c = 0
        for x in b:
            c ^= x
            for _ in range(8):
                c = (c << 1 ^ (7 if c & 0x80 else 0)) & 0xFF
        return bytes([c])
    head = be(len(data)) + bytes([len(more), kind])
    return b"\x55" + head + crc(head) + data + more + crc(data + more)


def znp(*b):
    b = bytes([len(b) - 2, *b])
    return b"\xfe" + b + bytes([np.bitwise_xor.reduce(list(b))])


def zwave(*b):
    b = bytes([len(b) + 1, *b])
    return b"\1" + b + bytes([0xFF ^ np.bitwise_xor.reduce(list(b))])


def ppp(*b):
    b = bytes([0xFF, 3, *b])
    b += hdlc(b)
    return b"\x7e" + b"".join(bytes([0x7D, x ^ 0x20]) if x < 32 or x in (0x7D, 0x7E) else bytes([x]) for x in b) + b"\x7e"


def xored(*b):
    return bytes([*b, np.bitwise_xor.reduce(list(b))])


PVT = struct.pack("<IHBBBBBBIiBBBBiiiiII", 0, 2026, 12, 28, 9, 30, 5, 7, 0, 0, 3, 1, 0, 11, 1397671200, 356812300,
                  80000, 40100, 0, 0) + bytes(36)
def knx(*b):
    return bytes([*b, 0xFF ^ functools.reduce(int.__xor__, b)])


CASES = {
    "RDM6300": (9600, [rdm6300("01092ADE55")] * 2, ["tag 01092ADE55 (0153804373)"] * 2),
    "PMS5003": (9600, [b"\x42\x4d\xe2\x00\x00\x01\x71", pms(5, 12, 14)], ["read", "PM1.0 5, PM2.5 12, PM10 14 ug/m3"]),
    "SDS011": (9600, [b"\xaa\xc0" + (b := le(34) + le(89) + b"\xa1\x60") + low(b) + b"\xab"] * 2,
               ["PM2.5 3.4, PM10 8.9 ug/m3"] * 2),
    "MH-Z19": (9600, [winsen(1, 0x86, 0, 0, 0, 0, 0), winsen(0x86, 2, 0x64, 64, 0, 0, 0)],
               ["read the CO2", "CO2 612 ppm, 24 C"]),
    "DFPlayer": (9600, [dfplayer(6, 20), dfplayer(0x0F, 0x0203), dfplayer(0x3D, 3), dfplayer(0x40, 6)],
                 ["volume 20", "play folder 2, track 3", "track 3 finished", "error: track not found"]),
    "TFmini": (115200, [(b := b"\x59\x59" + le(123) + le(456) + le(round((45.5 + 256) * 8))) + low(b)] * 3,
               ["123 cm, strength 456, 45.5 C"] * 3),
    "WT901": (9600, [wt901(0x51, 0, -1024, 2048, 0), wt901(0x53, 8192, -4096, 0, 0)],
              ["acceleration 0.00 -0.50 1.00 g", "angle 45.0 -22.5 0.0 deg"]),
    "u-blox": (9600, [b"\xb5\x62\x06\x08\x06\x00\xe8\x03\x01\x00\x01\x00\x01\x39", ubx(5, 1, b"\x06\x08"),
                      ubx(1, 7, PVT)],
               ["CFG-RATE: e8 03 01 00 01 00", "ACK-ACK of CFG-RATE", "NAV-PVT 2026-12-28 09:30:05, 3D, 11 satellites, "
                "35.68123 N 139.76712 E, 40.1 m"]),
    "Dynamixel": (57600, [servo(1, 1), servo(1, 2, 36, 2), servo(1, 0, 0, 2), servo(0xFE, 3, 30, 0, 2)],
                  ["servo 1: ping", "servo 1: read 2 bytes at 36", "servo 1: answer: 00 02",
                   "all servos: write at 30: 00 02"]),
    "R30x": (57600, [b"\xef\x01\xff\xff\xff\xff\x01\x00\x03\x01\x00\x05", finger(7, 2), finger(7, 0)],
             ["take an image", "no finger", "ok"]),
    "PN532": (115200, [b"\0\0\xff\x02\xfe\xd4\x02\x2a\0", b"\0\0\xff\0\xff\0", pn532(0xD5, 3, 0x32, 1, 6, 7),
                       pn532(0xD5, 0x4B, 1, 1, 0, 4, 8, 4, 0xDE, 0xAD, 0xBE, 0xEF)],
              ["firmware version", "ACK", "PN532, firmware 1.6", "card de ad be ef"]),
    "XBee": (9600, [b"\x7e\x00\x04\x08\x52\x4e\x4a\x0d", xbee(0x88, 0x52, *b"NJ", 0, 0xFF),
                    xbee(0x90, *range(8), 0xFF, 0xFE, 1, *b"Hi"),
                    xbee(0x20, 1, 192, 168, 0, 7, 0x13, 0x88, 0, 0, 0, 0, *b"Hi"), xbee(0x89, 1, 0)],
             ["AT NJ", "AT NJ: ok: ff", "from 0001020304050607: 48 69",
              "send to 192.168.0.7:5000: 48 69", "sent"]),
    "LD2410": (256000, [b"\xf4\xf3\xf2\xf1\x0d\x00\x02\xaa\x02\x51\x00\x00\x52\x00\x3b\x00\x00\x55\x00\xf8\xf7\xf6\xf5",
                        b"\xfd\xfc\xfb\xfa\x04\x00\xff\x00\x01\x00\x04\x03\x02\x01"],
               ["still at 82 cm", "start of settings: 01 00"]),
    "MAVLink": (57600, [mavlink(0, 50, struct.pack("<IBBBBB", 0, 2, 3, 81, 4, 3)),
                        mavlink(30, 39, struct.pack("<I6f", 9, 0.1, -0.05, 1.5, 0, 0, 0), True),
                        mavlink(253, 83, b"\x06Ready", True)],
                ["HEARTBEAT of 1", "ATTITUDE of 1: roll 5.7, pitch -2.9, yaw 85.9 deg", "STATUSTEXT of 1: Ready"]),
    "MSP": (115200, [b"$M<\x00\x6c\x6c", b"$M>" + (b := b"\x06\x6c" + struct.pack("<3h", 57, -29, 270))
                     + bytes([np.bitwise_xor.reduce(list(b))])],
            ["ATTITUDE ?", "ATTITUDE: roll 5.7, pitch -2.9, heading 270 deg"]),
    "Tuya": (9600, [b"\x55\xaa\x00\x00\x00\x00\xff", tuya(7, b"\x01\x01\x00\x01\x01\x02\x02\x00\x04\x00\x00\x00\x19")],
             ["heartbeat", "report: 1 = on, 2 = 25"]),
    "ESP bootloader": (115200, [esp(0, 8, b"\x07\x07\x12\x20" + b"\x55" * 32), esp(1, 8, b"\0\0\0\0", 0x55122007),
                                esp(0, 10, struct.pack("<I", 0x4000_10C0)), esp(1, 10, b"\0\0", 0x00F01D83),
                                esp(0, 0x10, struct.pack("<4I", 65536, 4, 16384, 0x10000))],
                       ["SYNC", "SYNC: ok", "READ_REG 0x400010c0", "READ_REG: 0x00f01d83",
                        "FLASH_DEFL_BEGIN: 65536 bytes at 0x10000"]),
    "STK500v2": (115200, [b"\x1b\x01\x00\x01\x0e\x01\x14",
                          (b := b"\x1b\x01\x00\x0b\x0e\x01\x00\x08STK500_2") + bytes([np.bitwise_xor.reduce(list(b))])],
                 ["sign on", "sign on: ok, STK500_2"]),
    "STK500": (115200, [b"0 ", b"0 ", b"A\x81 ", b"P ", b"u ", b"U\x40\x00 ", b"d\x00\x80F" + bytes(range(128)) + b" "],
               ["sync", "sync", "read parameter 0x81", "start programming", "read the signature", "go to 0x0080",
                "write 128 bytes of flash"]),
    "TMC2209": (115200, [b"\x05\x00\x00\x48"] * 3, ["driver 0: read GCONF"] * 3),
    "LX-16A": (115200, [b"\x55\x55\x01\x07\x01\xf4\x01\xe8\x03\x16", b"\x55\x55\x01\x03\x1c\xdf"],
               ["servo 1: move to 500 in 1000 ms", "servo 1: where are you"]),
    "A02YYUW": (9600, [(b := b"\xff" + be(1234 + k)) + low(b) for k in range(5)], [f"{1234 + k} mm" for k in range(5)]),
    "Nextion": (9600, [b"page 1\xff\xff\xff", b't0.txt="24.5"\xff\xff\xff', b"\x65\x01\x04\x01\xff\xff\xff",
                       b"\x71\x64\0\0\0\xff\xff\xff", b"\x1a\xff\xff\xff"],
                ["page 1", 't0.txt="24.5"', "page 1, component 4 pressed", "number 100", "error: no such variable"]),
    "K-line": (10400, [total([0xC1, 0x33, 0xF1, 0x81]), total([0x83, 0xF1, 0x11, 0xC1, 0xEF, 0x8F]),
                       total([0xC2, 0x33, 0xF1, 1, 0x0C]), total([0x84, 0xF1, 0x11, 0x41, 0x0C, 0x1A, 0xF8])],
               ["to 33: start", "from 11: started", "to 33: engine speed?", "from 11: engine speed 1726 rpm"]),
    "UPDI": (100000, [b"\x55\x80\x30", b"\x55\xc3\x08", b"\x55\xe0" + b"NVMProg "[::-1],
                      b"\x55\xe5" + b"tinyAVR P:0D:0-3", b"\x55\x04\x00\x11\x1e", b"\x55\x44\x00\x10\x40\x02\x40",
                      b"\x55\x69\x00\x80\x40", b"\x55\xa0\x03\x55\x24" + bytes(range(4))],
             ["STATUSA = 0x30", "set CTRLB to 0x08", 'key "NVMProg "', 'the chip: "tinyAVR P:0D:0-3"',
              "read 0x1100: 1e", "write 0x1000: 02", "at 0x8000", "read on: 00 01 02 03"]),
    "S.Port": (57600, [b"\x7e\xa1", s_port(0xA1, 0x0210, 1234), b"\x7e\x22", s_port(0x22, 0x0100, 12600), b"\x7e\x83"],
               ["sensor 1?", "sensor 1: voltage 12.34 V", "sensor 2?", "sensor 2: altitude 126 m", "sensor 3?"]),
    "Pelco-D": (9600, [b"\xff" + total([1, 0, 2, 0x20, 0]), b"\xff" + total([1, 0, 0, 0, 0]),
                       b"\xff" + total([1, 0, 7, 0, 3])],
                ["camera 1: right 32", "camera 1: stop", "camera 1: go to place 3"]),
    "VISCA": (9600, [visca(0x81, 1, 4, 0, 2), visca(0x90, 0x41), visca(0x90, 0x51), visca(0x81, 1, 6, 1, 8, 8, 1, 3),
                     visca(0x90, 0x60, 2)],
              ["camera 1: power on", "from camera 1: taken", "from camera 1: done", "camera 1: left 8",
               "from camera 1: error: no such command"]),
    "M-Bus": (2400, [m_short(0x40, 1), m_short(0x7B, 1),
                     m_bus(8, 1, 0x72, 0x78, 0x56, 0x34, 0x12, 0x24, 0x40, 1, 7, 0x55, 0, 0, 0,
                           0x03, 0x13, 0x15, 0x31, 0)],
              ["meter 1: reset", "meter 1: data?", "meter 1: data of PAD 12345678, water: 03 13 15 31 00"]),
    "DL/T 645": (2400, [dlt645("001234567890", 0x11, [0, 1, 1, 2]),
                        dlt645("001234567890", 0x91, [0, 1, 1, 2, 0x31, 0x22])],
                 ["meter 001234567890: read 02010100?", "meter 001234567890: read 02010100: ok 31 22"]),
    "JBD BMS": (9600, [b"\xdd\xa5\x03\0\xff\xfd\x77",
                       jbd(3, *be(1332), *be(-250 & 0xFFFF), *bytes(15), 87, 3, 4, 1, *be(2981)),
                       jbd(4, *be(3331), *be(3329))],
                ["state?", "13.32 V, -2.50 A, 87 %, 4 cells, 25.0 C", "cells 3.331 3.329 V"]),
    "Daly BMS": (9600, [total([0xA5, 0x40, 0x90, 8, *bytes(8)]),
                        total([0xA5, 1, 0x90, 8, *be(532), 0, 0, *be(30105), *be(764)])],
                 ["state?", "53.2 V, 10.5 A, 76.4 %"]),
    "LD2450": (256000, [b"\xaa\xff\x03\x00" + le(782) + le(0x8000 | 1713) + le(16) + le(320)
                         + bytes(16) + b"\x55\xcc"] * 3,
               ["at -782 1713 mm, -16 cm/s"] * 3),
    "RTCM 3": (115200, [bytes.fromhex("d300133ed7d30202980edeef34b4bd62ac0941986f33360b98")] * 2,
               ["1005: where the station stands"] * 2),
    "SML": (9600, [sml(bytes.fromhex("77070100010800ff0101621e52ff6500bc614e01"),
                       bytes.fromhex("77070100100700ff0101621b520053fea701"))] * 2,
            ["energy in 1234.5678 kWh, power -345 W"] * 2),
    "EnOcean": (57600, [esp3(1, bytes.fromhex("f63001a2b3c420"), bytes.fromhex("01ffffffff3700")), esp3(2, b"\0")],
                ["switch 01a2b3c4: 30", "ok"]),
    "Zigbee (TI)": (115200, [znp(0x21, 1), znp(0x61, 1, 0x79, 5), znp(0x44, 0x80, 0, 1, 7)],
                    ["SYS PING", "SYS PING answered: 79 05", "AF DATA_CONFIRM: 00 01 07"]),
    "Z-Wave": (115200, [zwave(0, 0x15), zwave(0, 0x13, 5, 3, 0x20, 1, 0xFF, 0x25, 9), b"\6", zwave(0, 0x20)],
               ["version", "send to node 5: 20 01 ff", "ACK", "ID"]),
    "Bluetooth HCI": (115200, [b"\1\3\x0c\0", b"\4\x0e\4\1\3\x0c\0", b"\1\x0a\x20\1\1"],
                      ["reset", "reset: ok", "LE: advertise: 01"]),
    "STM32 bootloader": (115200, [b"\x7f", b"\x02\xfd", b"\x31\xce", xored(8, 0, 0, 0), xored(7, *range(1, 9)),
                                  b"\x21\xde", xored(8, 0, 0, 0)],
                         ["hello", "which chip", "write memory", "at 0x08000000", "8 bytes: 01 02 03 04 05 06 07 08",
                          "go", "at 0x08000000"]),
    "SUMD": (115200, [(b := bytes([0xA8, 1, 4]) + b"".join(be(8 * x) for x in (1500, 1100, 1900, 1512))) + ccitt(b)] * 3,
             ["1500 1100 1900 1512 us"] * 3),
    "Spektrum satellite": (115200, [bytes([k, 0xB2]) + b"".join(be(n << 11 | 1024 + 300 * n) for n in range(4))
                                    + bytes([0xFF] * 6) for k in range(3)],
                           ["channels 1: 1500, 2: 1675, 3: 1850, 4: 2025 us" + x for x in ("", ", 1 missed", ", 2 missed")]),
    "SRXL2": (115200, [(b := b"\xa6\xcd\x12\0\0\x64\0\0\5\0\0\0" + le(32768) + le(32768 + 21856) + b"\0\0")[:16]
                       + ccitt(b[:16])] * 3, ["channels 1: 1500, 3: 1900 us"] * 3),
    "SWO (ITM)": (2_000_000, [bytes(5) + b"\x80", b"".join(b"\1" + bytes([c]) for c in b"tick 41\n"),
                              b"".join(b"\1" + bytes([c]) + b"\xc0\x85\x02" for c in b"ok\n")[:-3],
                              b"\x0e\x0f\x10", b"\x0e\x0f\x20", b"\x0e\x00\x30", b"\x17\x34\x12\x00\x08",
                              b"\x0b\x78\x56\x34\x12", b"\x70", b"\1!"],
                  ["start", '"tick 41\\n"', '"ok\\n"', "SysTick begins", "SysTick ends", "back to the program",
                   "runs at 0x08001234", "port 1: 0x12345678", "some was lost: too much for the line's rate", '"!"']),
    "KNX": (9600, [knx(0xBC, 0x11, 5, 8, 1, 0xE1, 0, 0x81) + b"\xcc", knx(0xBC, 0x11, 7, 8, 1, 0xE1, 0, 0),
                   knx(0xB0, 0x11, 9, 9, 2, 0xE3, 0, 0x80, 0x0C, 0x1A) + b"\xcc", knx(0xB0, 0x11, 1, 0x11, 9, 0x60, 0x80)],
            ["1.1.5 writes 1/0/1: 1, taken", "1.1.7 asks 1/0/1", "1.1.9 writes 1/1/2: 0c 1a (21 as a number), taken",
             "1.1.1 to 1.1.9: connects"]),
    "Smart card": (9600, [bytes.fromhex("3b6800000073c84012009000"), bytes.fromhex("00a4040007a4a00000000410106120"),
                          bytes.fromhex("00c0000003c0" "6f1a84" "9000"), bytes.fromhex("0020008008" "20" "241234ffffffffff"
                                                                                       "63c2"),
                          bytes.fromhex("00b2010c006c1c")],
                   ["the card wakes: T=0, of its maker 00 73 c8 40 12 00 90 00", "select: a0 00 00 00 04 10 10: ok, "
                    "32 bytes more to fetch", "the rest of the answer: 6f 1a 84: ok",
                    "check the PIN: 24 12 34 ff ff ff ff ff: wrong, 2 tries left", "read a record 01 0c: ask for 28 bytes"]),
    "SDI-12": (1200, [b"?!0\r\n", b"0I!013ACMESOIL  SM100 1.0\r\n", b"0M!00013\r\n", b"0D0!0+22.1-3.5+1013\r\n", b"1M!"],
               ["any sensor: there?: number 0 is here", "sensor 0: who are you: 13ACMESOIL  SM100 1.0",
                "sensor 0: measure: 3 values in 1 s", "sensor 0: values 0: 22.1 -3.5 1013", "sensor 1: measure"]),
    "PPP": (115200, [ppp(0xC0, 0x21, 1, 1, 0, 4), ppp(0xC0, 0x21, 2, 1, 0, 4),
                     ppp(0, 0x21, 0x45, *bytes(8), 17, 0, 0, 10, 0, 0, 1, 10, 0, 0, 2, 1, 2, 3, 4)],
            ["LCP asks #1", "LCP agrees #1", "UDP 10.0.0.1 to 10.0.0.2, 24 bytes"]),
    "CSE7766": (4800, [cse(230, 0.5, 100)] * 2, None),
}


EIGHT_E = ("Smart card", "CSE7766", "UPDI", "M-Bus", "DL/T 645", "STM32 bootloader")


def _read(frames, baud, **how):
    w, t = gen.Wave(1), 300e-6
    for f in frames:
        gen.uart(w, t, f, baud, **how)
        t += (len(f) * 11 + 40) / baud
    cap = gen.quantize({"RX": w}, max(20 * baud, 1e6), t, np.random.default_rng(1))
    (c,) = [c for c in decode.export(decode.analyze(cap), cap)["claims"] if c["protocol"] == "uart"]
    return c


@pytest.mark.parametrize("module", CASES)
@pytest.mark.parametrize("engine", ["rust", "python"])
def test_what_a_module_says(engine, module, monkeypatch):
    monkeypatch.delenv("WIRESKEIN_RUST", raising=False)
    monkeypatch.setenv(_engines.ENGINE_ENV, engine)
    baud, frames, said = CASES[module]
    c = _read(frames, baud, **({"parity": "even"} if module in EIGHT_E else {}))
    assert list(c["result"]) == ["modules"] and c["verdict"] in ("confirmed", "likely")
    got = c["result"]["modules"]
    assert {m["module"] for m in got} == {module} and len(got) == len(frames)
    if said is not None:
        assert [m["text"] for m in got] == [f"{module}: {x}" for x in said]
    (d,) = c["devices"]
    assert (d["device"], d["level"]) == (module, "identified")
    assert all(a["e"] < b["s"] for a, b in zip(got, got[1:]))


def test_a_socket_s_power_and_its_numbers():
    v = _read([cse(230, 0.5, 100)] * 2, 4800, parity="even")["result"]["modules"][0]["values"]
    assert [(x["name"], x["unit"]) for x in v] == [("voltage", "V"), ("current", "A"), ("power", "W")]
    assert all(abs(x["value"] - want) < want / 400 for x, want in zip(v, (230, 0.5, 100)))


def test_what_is_no_module():
    """Text, random bytes, and frames whose check fails."""
    rng = np.random.default_rng(5)
    # (a line said again and again says a chance again and again: this one's bytes hold an XOR that fits)
    assert list(_read([b"Hello, wireskein!\r\n"] * 200, 115200)["result"]) == ["lines"]
    assert "modules" not in _read([b"temperature 23.5 C, humidity 41 %\r\n"] * 5, 115200)["result"]
    for _ in range(5):
        assert "modules" not in _read([rng.bytes(24) for _ in range(20)], 115200)["result"]
    for module, (baud, frames, _) in CASES.items():
        if module not in ("STK500", "LD2410", "DFPlayer", "ESP bootloader", "CSE7766", "Nextion", "UPDI", "VISCA",
                          "LD2450", "Bluetooth HCI", "STM32 bootloader", "Z-Wave", "SWO (ITM)", "Smart card", "SDI-12", "Spektrum satellite"):          # (no check, or left out)
            bad = [f[:-2] + bytes([f[-2] ^ 0x10, f[-1] ^ 0x21]) for f in frames]
            assert "modules" not in _read(bad, baud)["result"], module
