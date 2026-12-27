"""The upper layers of a UART: Modbus RTU (`modbus_rtu`): messages split on silence and checked by their CRC-16. A
request and its answer on one line (RS-485's bus), the answer after less than the 3.5 characters the standard asks
for, a byte of junk as the driver turns off, the line undriven (low) between transmissions. The CRC is computed
here (a register of bits, apart from the reader's), the waveforms made here. And NMEA's sentences (`nmea`) as the
final reading, and MIDI's messages (`midi`). What each says is in words."""
import numpy as np
import pytest

from wireskein import decode
from wireskein._engine import gen
from wireskein._engine.analyzers import serial

BAUD = 19200


def crc16(data: bytes) -> bytes:
    reg = 0xFFFF
    for b in data:
        for k in range(8):
            bit = ((b >> k) & 1) ^ (reg & 1)
            reg >>= 1
            if bit:
                reg ^= 0xA001
    return reg.to_bytes(2, "little")


def message(rng, addr, func, n):
    body = bytes([addr, func]) + bytes(rng.integers(0, 256, n).tolist())
    return body + crc16(body)


def put(w, t, data):
    """8E1 characters, idle high, from t: start 0, data LSB first, even parity, stop 1. Returns the end."""
    bt = 1 / BAUD
    for b in data:
        bits = [0] + [(b >> k) & 1 for k in range(8)]
        bits += [sum(bits[1:]) & 1, 1]
        for x in bits:
            w.set(t, x)
            t += bt
    return t


def bus(rng, pairs, answer_after, junk=False, undriven_low=False):
    """Requests and answers on one line, `answer_after` characters of silence between a request and its answer;
    with undriven_low the line is low except while a node drives it (a mark of 3 characters before each message)."""
    char = 11 / BAUD                                         # 8E1: start, 8 data, parity, stop
    w = gen.Wave(0 if undriven_low else 1)
    t = 200e-6
    for req, ans in pairs:
        for k, msg in enumerate((req, ans)):
            if undriven_low:
                w.set(t, 1)                                  # the driver on: a mark
                t += 3 * char
            t = put(w, t, msg)
            if junk and k == 1:
                t = put(w, t + 0.1 * char, b"\xfe")
            if undriven_low:
                w.set(t + 0.2 * char, 0)                     # the driver off: the bus floats low
            t += (answer_after if k == 0 else 20) * char
    return w, t


def _messages(w, t):
    cap = gen.quantize({"BUS": w}, 2e6, t + 1e-3, np.random.default_rng(0))
    ex = decode.export(decode.analyze(cap), cap)
    (c,) = [c for c in ex["claims"] if c["protocol"] == "uart" and c["verdict"] in ("confirmed", "likely")]
    return c, c["result"].get("modbus_rtu")


@pytest.mark.parametrize("answer_after,junk,undriven", [(5.0, False, False), (2.8, False, False), (2.8, True, False),
                                                        (2.8, True, True)])
def test_requests_and_answers_on_one_line(answer_after, junk, undriven):
    rng = np.random.default_rng(int(answer_after * 10) + junk + 2 * undriven)
    pairs = [(message(rng, 1, 3, 4), message(rng, 1, 3, 1 + 2 * int(rng.integers(1, 8)))) for _ in range(12)]
    w, t = bus(rng, pairs, answer_after, junk, undriven)
    c, msgs = _messages(w, t)
    assert c["params"]["idle"] == 1                          # the level the line rests at between characters
    assert [m["bytes"] for m in msgs] == [m.hex() for pair in pairs for m in pair]


def test_nmea_sentences_are_the_final_reading():
    """A GPS's sentences, every checksum holding: the final reading is `nmea` (the checked layer), not text lines."""
    w = gen.Wave(1)
    t, want = 100e-6, []
    for k in range(8):
        body = f"GPGGA,{120000 + k:06d},4807.038,N,01131.000,E,1,08,0.9,545.4,M,46.9,M,,"
        cs = 0
        for ch in body.encode():
            cs ^= ch
        t = gen.uart(w, t, f"${body}*{cs:02X}\r\n".encode(), 9600) + 2e-3
        want.append(body)
    cap = gen.quantize({"TX": w}, 1e6, t, np.random.default_rng(0))
    ex = decode.export(decode.analyze(cap), cap)
    (c,) = [c for c in ex["claims"] if c["protocol"] == "uart"]
    assert [m["sentence"] for m in c["result"]["nmea"]] == want and list(c["result"]) == ["nmea"]
    first, second = c["result"]["nmea"][:2]
    assert first["text"] == "GGA 12:00:00 48.11730 N 11.51667 E, 8 satellites, 545.4 m"
    char = 1e6 / 960                                         # (its first tick to the last of its checksum)
    assert abs(first["s"] - 100) <= 2 and abs(first["e"] - first["s"] - (len(want[0]) + 4) * char) <= 3 < second["s"]


@pytest.mark.parametrize("body,said", [
    ("GNRMC,123519.00,A,3539.500,S,13944.000,W,022.4,084.4,271226,,,A",
     "RMC 2026-12-27 12:35:19 35.65833 S 139.73333 W, 22.4 knots"),
    ("GNRMC,123519.00,V,,,,,,,271226,,,N", "RMC 2026-12-27 12:35:19 no fix"),
    ("GPGGA,123519,,,,,0,00,,,M,,M,,", "GGA 12:35:19 no fix, 0 satellites"),
    ("GPGSV,3,1,11,03,03,111,00", "GSV 1 of 3, 11 satellites in view"), ("GPGSA,A,3,04,05", "GSA 3D fix"),
    ("GPVTG,054.7,T,034.4,M,005.5,N,010.2,K", "VTG 10.2 km/h"), ("PMTK314,0,1", "PMTK314,0,1"), ("GPGGA", "GPGGA")])
def test_a_sentence_in_words(body, said):
    assert serial.nmea(body) == said


def words(*msgs):
    """What Modbus messages (their bytes without the CRC) say."""
    w, t = gen.Wave(1), 200e-6
    for m in msgs:
        t = put(w, t, bytes(m) + crc16(bytes(m))) + 5 * 11 / BAUD
    c, got = _messages(w, t)
    return got


def test_what_modbus_messages_say():
    got = words([1, 3, 0, 0, 0, 3], [1, 3, 6, 0, 17, 0, 4, 255, 255], [1, 6, 0, 5, 0, 100], [1, 6, 0, 5, 0, 100],
                [2, 1, 0, 10, 0, 3], [2, 1, 1, 5], [2, 16, 0, 1, 0, 2, 4, 0, 1, 0, 2], [2, 16, 0, 1, 0, 2],
                [2, 5, 0, 7, 255, 0], [2, 5, 0, 7, 255, 0], [2, 4, 0, 9, 0, 1], [2, 0x84, 2], [1, 7], [1, 3, 2, 0, 9])
    assert [m["text"] for m in got] == [
        "unit 1: read holding registers 0 to 2", "unit 1: holding registers 0 to 2 = 17, 4, 65535",
        "unit 1: write register 5 = 100", "unit 1: register 5 written",
        "unit 2: read coils 10 to 12", "unit 2: coils 10 to 12 = 1, 0, 1",
        "unit 2: write registers 1 to 2 = 1, 2", "unit 2: registers 1 to 2 written",
        "unit 2: write coil 7 on", "unit 2: coil 7 written",
        "unit 2: read input register 9", "unit 2: error 2, illegal data address",
        "unit 1: read exception status", "unit 1: holding registers = 9"]
    assert [m.get("kind") for m in got] == ["request", "answer"] * 6 + [None, "answer"]
    assert (got[11]["error"], got[11]["function"], "error" in got[10]) == (2, 4, False)


@pytest.mark.parametrize("bad", [False, True])
def test_modbus_in_ascii(bad):
    """A colon, the bytes in hex, a check that makes their sum 0, the line's end; one whose check does not hold is
    left out."""
    def ascii(*b):
        return b":" + bytes([*b, -sum(b) & 0xFF]).hex().upper().encode() + b"\r\n"
    w, t = gen.Wave(1), 200e-6
    sent = [ascii(1, 3, 0, 0, 0, 2), ascii(1, 3, 4, 0, 17, 0, 4), ascii(1, 6, 0, 5, 0, 100), ascii(1, 0x86, 2)]
    for x in sent + [b":010300000002FF\r\n"] * bad:
        t = put(w, t, x) + 0.01
    c, got = _messages(w, t)
    assert [m["text"] for m in got] == [
        "unit 1: read holding registers 0 to 1", "unit 1: holding registers 0 to 1 = 17, 4",
        "unit 1: write register 5 = 100", "unit 1: error 2, illegal data address"]
    assert (got[0]["bytes"], all(m["ascii"] for m in got)) == ("010300000002fa", True)


def test_a_line_of_requests_alone_answers_none():
    """The same write again and again on the master's own line: each is a request."""
    got = words([1, 3, 0, 0, 0, 3], *[[1, 6, 0, 5, 0, 100]] * 3)
    assert [m["kind"] for m in got] == ["request"] * 4


def midi(data, baud=31250):
    w, t = gen.Wave(1), 200e-6
    for b in data:
        t = gen.uart(w, t, bytes(b), baud) + 400e-6
    cap = gen.quantize({"IN": w}, 1e6, t + 1e-3, np.random.default_rng(0))
    ex = decode.export(decode.analyze(cap), cap)
    (c,) = [c for c in ex["claims"] if c["protocol"] == "uart"]
    return c


SONG = [[0x90, 60, 100], [0x40, 90], [60, 0], [0x80, 64, 0], [0xB0, 7, 0xF8, 100], [0xC1, 5], [0xE0, 0, 0x50],
        [0xF0, 0x43, 0x12, 0, 0xF7], [0x99, 61, 1], [0xFA], [0xF2, 1, 1], [0xD2, 33], [0xA0, 60, 5]] * 2


def test_what_midi_says():
    c = midi(SONG)
    assert c["verdict"] == "confirmed" and list(c["result"]) == ["midi"]
    got = c["result"]["midi"]
    assert [m["text"] for m in got[:len(got) // 2]] == [
        "ch 1 C4 on, velocity 100", "ch 1 E4 on, velocity 90", "ch 1 C4 off", "ch 1 E4 off", "ch 1 control 7 (volume) = 100",
        "clock", "ch 2 program 5", "ch 1 pitch bend +2048", "system exclusive, 3 bytes: 43 12 00",
        "ch 10 C#4 on, velocity 1", "start", "song position 129", "ch 3 pressure 33", "ch 1 C4 pressure 5"]
    assert got[0]["channel"] == 1 and "channel" not in got[5] and got[1]["bytes"] == "90405a"
    assert all(a["s"] <= b["s"] for a, b in zip(got, got[1:]))


def test_what_is_no_midi():
    assert "midi" not in midi(SONG, 38400)["result"]                                 # at another speed
    rng = np.random.default_rng(4)                                                   # and any bytes at its own
    assert "midi" not in midi([rng.integers(0, 256, 8).tolist() for _ in range(30)])["result"]
    assert "midi" not in midi([b"hello, world\r\n"] * 6)["result"]


def test_nine_data_bits():
    """9N1 (multidrop: the ninth bit flags an address): `hex` keeps the low eight bits, `bit8` each character's
    ninth, in order."""
    rng = np.random.default_rng(12)
    vals = []
    for _ in range(10):
        vals += [0x100 | int(rng.integers(0, 256))] + [int(x) for x in rng.integers(0, 256, 6)]
    w = gen.Wave(1)
    t = 100e-6
    for v in vals:
        bits = [0] + [(v >> i) & 1 for i in range(9)] + [1]
        for b in bits:
            w.set(t, b)
            t += 1 / 19200
        t += 3 / 19200
    cap = gen.quantize({"TX": w}, 1e6, t + 1e-3, rng)
    ex = decode.export(decode.analyze(cap), cap)
    (c,) = [c for c in ex["claims"] if c["protocol"] == "uart"]
    b = c["result"]["bytes"]
    assert b["hex"] == bytes(v & 0xFF for v in vals).hex()
    assert b["bit8"] == "".join(str(v >> 8) for v in vals)


def test_a_frame_of_another_protocol_here_and_there_is_none():
    """A Modbus answer at 19200 baud that holds, by chance, a J1850 frame whose check passes: read twice, two of them.
    They are a sixth of the line's changes."""
    body = bytes.fromhex("010314d435bf8c4aaea25d9f928449cae4ccb41419c307")
    w, t = gen.Wave(1), 300e-6
    for _ in range(4):
        t = gen.uart(w, t, body + crc16(body), 19200) + 4e-3
    c, got = _messages(w, t)
    assert (c["verdict"], len(got)) == ("confirmed", 4)
