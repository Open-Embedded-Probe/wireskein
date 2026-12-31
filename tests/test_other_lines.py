"""What the lines in no bus do, alike in both engines, and the words the command lines say."""
import math
import re
from pathlib import Path

import numpy as np
import pytest

from wireskein import _engines, decode, summary
from wireskein._engine import other_lines
from wireskein._engine.model import AnalogTrace, Capture, Channel


@pytest.fixture(autouse=True)
def _each_key_has_its_place(monkeypatch):
    """Whatever a test here makes of a line has keys of `ORDER` alone, in its order."""
    of = other_lines.of

    def checked(*args):
        does = of(*args)
        assert all(list(d) == [k for k in other_lines.ORDER if k in d] for d in does), does
        return does
    monkeypatch.setattr(other_lines, "of", checked)


def test_the_keys_order_is_the_rust_core_s():
    rs = (Path(__file__).parent.parent / "crates/wireskein-analysis/src/order.rs").read_text("utf-8")
    (table,) = re.findall(r"OTHER_LINES: &\[&str\] = &\[(.*?)\];", rs, re.S)
    assert re.findall(r'"(\w+)"', table) == other_lines.ORDER


def _cap(channels, analog=(), rate=1e6):
    n = max([100_000, *(e[-1] + 1000 for _, _, e in channels if len(e))])
    return Capture(rate, n, [Channel(n, i, np.array(e, np.int64)) for n, i, e in channels], {}, list(analog))


def _volts(name, values, unit="V"):
    return AnalogTrace(name, np.array(values, np.float32), 1000, encoding="analog-f32", unit=unit)


def test_each_line_by_what_it_does():
    pwm = [100 * (k // 2) + (25 if k % 2 else 0) + 100 for k in range(40)]
    fast = list(np.cumsum([1, 2, 1, 1] * 100))
    cap = _cap([("SDA", 0, []), ("SCL", 1, []), ("PWM", 0, pwm), ("CLK", 0, fast), ("RST", 0, [500])],
               [_volts("VDD", [3.28, 3.3, 3.29]), _volts("IN", [0.2, 1.4, 0.6]),
                _volts("X10", [0.0, 0.08, 0.0])])
    assert summary.other_lines_text(other_lines.of(cap), False) == [
        "no bus found",
        "  SDA: stays low",
        "  SCL: stays high",
        "  PWM: a steady square wave of 10 kHz, high 25 %",
        "  CLK: 400 changes, most within 3 samples of the last: capture faster",
        "  RST: 1 change",
        "  VDD: stays at 3.29 V",
        "  IN: 0.2 to 1.4 V, not a digital signal",
        "  X10: 0 to 0.08 V, too small to be taken for a digital signal (a x10 probe the scope was not told of?): "
        "--threshold X10=0.04 reads it as one",
    ]


def test_nothing_moves_and_a_long_list():
    does = other_lines.of(_cap([(f"D{k}", 0, [100 * (j + 1) ** 2 for j in range(k)]) for k in range(20)]
                              + [("L", 0, [])]))
    said = summary.other_lines_text(does, False)
    # (those that do the same told together)
    assert said[:4] == ["no bus found", "  D0, L: stays low", "  D1: 1 change",
                        "  D2: 2 changes, high for 300 us"]
    assert said[-1] == "  ... 4 more lines" and len(said) == 18
    assert summary.other_lines_text([does[0], does[-1]], False) == ["no bus found: no line moves", "  D0, L: stays low"]


def test_a_character_now_and_then():
    """One character each 50 ms is too little for a UART to be claimed: it is said what it would be."""
    def line(data, baud, off=0.0):
        e, bit = [], 1e6 / baud * (1 + off)
        for n, x in enumerate(data):
            word, level = (x | 0x100) << 1, 1
            for k in range(10):
                if (word >> k & 1) != level:
                    e.append(round(1000 + 20_000 * n + k * bit))
                    level ^= 1
        return e
    does = other_lines.of(_cap([("A", 1, line(b"A" * 4, 9600)), ("B", 1, line(b".", 115200, 0.01)),
                                ("C", 1, line(b"OK\n", 1200)), ("D", 1, line(b"\xff" * 3, 9600)),
                                ("E", 1, [100, 230, 700, 790, 1500, 1610])]))
    assert [d.get("as_uart") for d in does] == [
        {"baud": 9600, "hex": "41", "count": 4}, {"baud": 115200, "hex": "2e", "count": 1},
        {"baud": 1200, "hex": "4f4b0a", "count": 3}, None, None]
    assert summary.other_lines_text(does, False)[1:] == [
        "  A: 24 changes; read as a UART at 9600 baud: 'A' x4", "  B: 6 changes; read as a UART at 115200 baud: '.'",
        "  C: 20 changes; read as a UART at 1200 baud: 'O' 'K' 0x0a", "  D: 6 changes, high for 19.9 ms, low for 104 us",
        "  E: 6 changes, high for 470 us to 710 us, low for 90 us to 130 us"]


def test_the_letter_u_again_and_again_is_no_remote():
    """'U' is a wave of five periods, half the baud: a UART's test byte, not an infrared carrier. Two bytes sent one
    after the other tell by both; one with few changes tells nothing."""
    def line(data, baud=115200, apart=1000):
        e, bit = [], 4e6 / baud
        for n in range(12):
            for m, x in enumerate(data):
                word, level = (x | 0x100) << 1, 1
                for k in range(10):
                    if (word >> k & 1) != level:
                        e.append(round(1000 + 4 * apart * n + (10 * m + k) * bit))
                        level ^= 1
        return e
    does = other_lines.of(_cap([("A", 1, line(b"U")), ("B", 1, line(b"\xf6\x78")), ("C", 1, line(b"\xc8"))],
                               rate=4e6))
    assert [(d["does"], d.get("as_uart")) for d in does] == [
        ("moves", {"baud": 115200, "hex": "55", "count": 12}),
        ("moves", {"baud": 115200, "hex": "f678" * 8, "count": 24}), ("moves", None)]


def test_a_words_clocks_are_counted():
    """Eight clocks after a rest are eight pulses, no clock that runs (a wave the recording starts within is)."""
    does = other_lines.of(_cap([("CLK", 0, [1000 + 10 * k for k in range(16)]),
                                ("PWM", 0, [5 + 10 * k for k in range(40)]), ("CS", 1, [990, 1170])]))
    assert [(d["does"], d.get("pulses")) for d in does] == [("clock", 8), ("clock", None), ("moves", None)]
    assert summary.other_lines_text(does[:2], False)[1:] == [
        "  CLK: 8 pulses in a row at 50 kHz, high 50 %", "  PWM: a steady square wave of 50 kHz, high 50 %"]


def test_pulses_and_an_encoder():
    """Thin pulses are told by how long they are; two lines a quarter of a period apart by their steps."""
    trig = [x for k in range(6) for x in (1000 + 10_000 * k, 1010 + 10_000 * k)]
    echo = [x for k in range(6) for x in (1460 + 10_000 * k, 1960 + 10_000 * k + 100 * k)]
    # (40 steps one way, then 20 back; a half bridge's two halves, changing together)
    a, b, x = [], [], 0
    for k, way in enumerate([1] * 40 + [-1] * 20):
        (a if (x if way > 0 else x + 1) % 2 == 0 else b).append(1000 * (k + 1))
        x += way
    high = [x for k in range(20) for x in (1000 * k + 100, 1000 * k + 600)]
    low = [x for k in range(20) for x in (1000 * k + 105, 1000 * k + 595)]
    does = other_lines.of(_cap([("TRIG", 0, trig), ("ECHO", 0, echo), ("CS", 1, trig), ("A", 0, a), ("B", 0, b),
                                ("H", 0, high), ("L", 1, low)]))
    assert summary.other_lines_text(does, False)[1:] == [
        "  TRIG: the trigger of an ultrasonic distance sensor, 6 times (its echo: ECHO)",
        "  ECHO: the echo of an ultrasonic distance sensor: 8.6 to 17.2 cm, the last 17.2 cm",
        "  CS: low pulses of 10 us, at 100 Hz",
        "  A, B: two lines a quarter of a period apart, as a rotary encoder's or a stepper motor's: "
        "60 steps, 40 one way, 20 the other",
        "  H, L: the two halves of a bridge, 1 kHz, both off for 5 us between if on is low (if it is high, both on "
        "for that long)"]
    assert (does[3]["with"], does[4]["with"]) == ("B", "A")


def test_a_signal_and_its_slower_sampling_are_no_encoder():
    """One signal and what a slower rate makes of it: each change at the next of its samples."""
    fast = [105 + 25 * k for k in range(32)]
    for b, encoder in (([(x + 19) // 20 * 20 for x in fast], False), ([x + 12 for x in fast], True)):
        does = other_lines.of(_cap([("A", 0, fast), ("B", 0, b)], rate=200e6))
        assert [d["does"] == "encoder" for d in does] == [encoder] * 2, does
    # (a slow one whose samples the signal's changes are all as far from; the other caught one of its spikes)
    even = [1000 * k for k in range(1, 13)]
    spike = sorted([x - 180 for x in even] + [3400, 3420])
    does = other_lines.of(_cap([("A", 0, even), ("B", 0, spike)], rate=200e6))
    assert all(d["does"] != "encoder" for d in does), does


def test_a_contact_that_bounces_and_a_sensor_out_of_reach():
    """A press or a release is several changes that end at the other level; data come back to theirs."""
    bounces = [(100_000, [0, 40, 90, 300, 320]), (400_000, [0]), (900_000, [0, 1200, 1900]), (1_000_000, [0, 15, 60])]
    key = [at + b for at, bs in bounces for b in bs]
    (d,) = other_lines.of(_cap([("KEY", 1, key)]))
    assert d == {"line": "KEY", "does": "contact", "changes": 12, "presses": 2, "bounce_s": 0.0019,
                 "held_s": [0.1, 0.3]}
    assert summary.other_lines_text([d], False)[1:] == [
        "  KEY: a button's or a switch's contact, 2 times for 100 ms to 300 ms, bouncing up to 1.9 ms"]
    (d,) = other_lines.of(_cap([("DATA", 1, sorted([*key[:-3], 100_400, 400_050, 902_000]))]))
    assert d["does"] == "moves"
    trig = [x for k in range(5) for x in (1000 + 60_000 * k, 1010 + 60_000 * k)]
    echo = [x for k in range(5) for x in (1470 + 60_000 * k, 39_470 + 60_000 * k)]
    does = other_lines.of(_cap([("T", 0, trig), ("E", 0, echo)]))
    assert summary.other_lines_text(does, False)[2] == (
        "  E: the echo of an ultrasonic distance sensor: no distance, 5 times nothing came back")


def test_a_wave_whose_frequency_changes():
    """A tune by its notes, a fan as it speeds up by its lowest and highest; a steady wave is a clock."""
    def square(steps, at=5000):
        e = []
        for hz, n in steps:
            for _ in range(n):
                e += [round(at), round(at + 5e5 / hz)]
                at += 1e6 / hz
        return e
    tune = square([(262, 52), (294, 59), (330, 66), (262, 52)])
    fan = square([(30 + k, 1) for k in range(60)])
    d, f = other_lines.of(_cap([("BUZ", 0, tune), ("TACH", 0, fan)]))
    assert (d["does"], d["notes"]) == ("tones", ["C4", "D4", "E4", "C4"])
    assert summary.other_lines_text([d, f], False)[1:] == [
        "  BUZ: a square wave whose frequency changes, 262 Hz to 330 Hz, the notes C4 D4 E4 C4",
        "  TACH: a square wave whose frequency changes, 30.49 Hz to 87.99 Hz"]
    (d,) = other_lines.of(_cap([("W", 0, square([(262, 200)]))]))
    assert d["does"] == "clock"


def test_a_key_matrix():
    """Its rows are told one after another; a column says which key was held, and for how long."""
    def at(k, row):
        return 1000 + 5_440 * k + 110 * row
    rows = [(f"R{r}", 1, [x for k in range(200) for x in (at(k, r), at(k, r) + 100)]) for r in range(4)]
    held = [x for k in range(60, 120) for x in (at(k, 2) + 1, at(k, 2) + 101)]
    does = other_lines.of(_cap([*rows, ("C0", 1, []), ("C1", 1, held)]))
    assert summary.other_lines_text(does, False)[1:] == [
        "  R0, R1, R2, R3: the rows of a key matrix, read 183.8 times a second", "  C0: stays high",
        "  C1: a column of a key matrix: the key at R2 1 time for 326 ms"]
    assert does[5]["keys"] == [{"row": "R2", "presses": 1, "held_s": [0.3264, 0.3264]}]
    assert all(d["does"] == "pulses" for d in other_lines.of(_cap(rows)))      # (no key)


def test_a_display_whose_digits_are_lit_in_turn():
    """What it shows is read from its segments, by their names or their order; one always on is one of them."""
    seg = {"0": 0x3F, "1": 0x06, "2": 0x5B, "3": 0x4F, "4": 0x66, "5": 0x6D}
    level, e = [0] * 12, [[] for _ in range(12)]

    def put(t, line, x):
        if level[line] != x:
            e[line].append(t)
            level[line] = x
    for k in range(4):
        put(100, k, 1)                                    # (a digit is lit low)
    for s in range(60):
        for k, x in enumerate("1234" if s < 30 else "1235"):
            t = 1000 + 2050 * (4 * s + k)
            for i in range(8):
                put(t, 4 + i, seg[x] >> i & 1 if i < 7 else int(k == 1))
            put(t + 2, k, 0)
            put(t + 2000, k, 1)
    names = [f"DIG{k + 1}" for k in range(4)] + ["A", "B", "C", "D", "E", "F", "G", "DP"]
    does = other_lines.of(_cap([(n, 0, x) for n, x in zip(names, e)]))
    assert summary.other_lines_text(does, False)[1:] == [
        "  DIG1, DIG2, DIG3, DIG4: the digits of a display, lit in turn 122 times a second; it shows '12.34', '12.35'",
        "  A, B, C, D, E, F, G, DP: the segments of a display"]
    does = other_lines.of(_cap([(f"D{k}", 0, x) for k, x in enumerate(e)]))
    assert does[0]["shows"] == ["12.34", "12.35"]


def test_a_digit_alone_is_read_from_its_segments_names():
    """Lit high or low, its segments a few us after each other; no figures, or no names: lines that change."""
    seg = {"0": 0x3F, "1": 0x06, "2": 0x5B, "6": 0x7D, "A": 0x77, "b": 0x7C, "?": 0x15, " ": 0}

    def cap(text, off, names="ABCDEFG"):
        lines, now = [[] for _ in names], 0
        for k, x in enumerate(text):
            for i in range(7):
                if (seg[x] ^ now) >> i & 1:
                    lines[i].append(100_000 * (k + 1) + 3 * i)
            now = seg[x]
        return _cap([(f"seg_{n}" if off else n, int(off), e) for n, e in zip(names, lines)])
    for off in (False, True):
        does = other_lines.of(cap("012 6Ab", off))
        assert [d["shows"] for d in does] == [["0", "1", "2", "6", "A", "b"]] * 7
    said = "  A, B, C, D, E, F, G: the segments of a digit; it shows '0', '1', '2', '6'"
    assert summary.other_lines_text(other_lines.of(cap("0126", False)), False)[1:] == [said]
    for c in (cap("0?1?2?", False), cap("0126", False, "TUVWXYZ"), cap("0101", False)):
        assert not any(d["does"] == "digits" for d in other_lines.of(c))


def test_motors_by_their_lines():
    """A bridge's halves and its dead time, a brushless motor's Hall sensors, a stepper driver's STEP and DIR."""
    high = [x for k in range(60) for x in (50 * k + 101, 50 * k + 110 + k // 3)]
    low = [x for k in range(60) for x in (50 * k + 100, 50 * k + 112 + k // 3)]
    a, b = other_lines.of(_cap([("HO", 0, high), ("LO", 1, low)]))
    assert (a["does"], a["with"], a["on"], a["both_on"]) == ("bridge", "LO", 1, 0)
    assert a["dead_s"] == [1e-06, 2e-06]
    low[1] = high[1] - 3                                  # (once the one comes on before the other is off)
    assert other_lines.of(_cap([("HO", 0, high), ("LO", 1, low)]))[0]["both_on"] == 1
    # (a three-phase motor's: three bridges at one frequency)
    def half(k, low):                                     # (phase k's, its duty its own)
        at = [(50 * j, (j + 20 * k) % 25) for j in range(60)]
        return [x + 7 * k for a, wide in at for x in (a + 101 - 2 * low, a + 110 + 2 * low + wide)]
    six = [(f"{'HL'[low]}{k}", low, half(k, low)) for k in range(3) for low in range(2)]
    does = other_lines.of(_cap(six))
    assert [(d["line"], d["with"], d["phase"]) for d in does] == [
        ("H0", "L0", 1), ("L0", "H0", 1), ("H1", "L1", 2), ("L1", "H1", 2), ("H2", "L2", 3), ("L2", "H2", 3)]
    assert summary.other_lines_text(does, False)[1].startswith(
        "  H0, L0: the two halves of a bridge (phase 1 of three), ")
    turn = [0b101, 0b100, 0b110, 0b010, 0b011, 0b001]
    e = [[1000 * k for k in range(1, 61) if (turn[k % 6] ^ turn[k % 6 - 1]) >> i & 1] for i in range(3)]
    does = other_lines.of(_cap([(f"H{i}", turn[0] >> i & 1, e[i]) for i in range(3)]))
    assert summary.other_lines_text(does, False)[1:] == [
        "  H0, H1, H2: the Hall sensors of a brushless motor (H0, H2, H1 in turn): 60 steps, all one way, "
        "166.7 electrical turns a second"]
    step = [x for k in range(30) for x in (1000 * k + 500, 1000 * k + 505)]
    does = other_lines.of(_cap([("X_STEP", 0, step), ("X_DIR", 0, [10_000])]))
    assert summary.other_lines_text(does, False)[1:] == [
        "  X_STEP: a stepper motor's steps: 20 with X_DIR high, 10 with it low, 1 kHz at the fastest",
        "  X_DIR: which way a stepper motor's driver is told to step (its steps: X_STEP)"]


def test_a_pdm_microphone():
    """One on a clock's edges of one way, or two on both; no reading of its bits as a bus is left."""
    def lines(two):
        clock, data, e, now = [], [], [[0.0, 0.0, 1.0], [0.0, 0.0, 1.0]], 0
        for k in range(16_000):
            way = k % 2 if two else 0
            if two or k % 2 == 0:
                s = e[way]
                s[0] += 0.01 + 0.4 * math.sin(k / (326 + 100 * way)) - s[2]
                s[1] += s[0] - s[2]
                s[2] = 1.0 if s[1] > 0 else -1.0
                if (s[1] > 0) != now:
                    data.append(1002 + 10 * k)
                    now = int(s[1] > 0)
            clock.append(1000 + 10 * k)
        return _cap([("CLK", 0, clock), ("DAT", 0, data)], rate=20e6)
    a = decode.analyze(lines(False))
    assert not a.claims
    does = other_lines.of(lines(False))
    assert summary.other_lines_text(does, False)[1:] == [
        "  CLK: the clock of a microphone (PDM), 1 MHz (its bits: DAT)",
        f"  DAT: the bits of a microphone (PDM), 1 MHz; the sound at {does[1]['level_db'][0]:.3g} dB"]
    assert abs(does[1]["level_db"][0] + 8) < 1
    does = other_lines.of(lines(True))
    assert (does[1]["does"], does[1]["channels"], len(does[1]["level_db"])) == ("pdm", 2, 2)
    assert "their bits: DAT" in summary.other_lines_text(does, False)[1]


def test_a_rotary_encoder_that_bounces():
    """Its steps are told as its contacts settle, and how long they bounce."""
    e, order = [[], []], [0, 1] * 20 + [1, 0] * 10             # (40 steps one way, then 20 back)
    for k, line in enumerate(order):
        e[line] += [5000 * (k + 1) + 50_000 * (k // 4) + b for b in ((0, 60, 150, 200, 260) if k % 3 else (0,))]
    does = other_lines.of(_cap([("CLK", 1, e[0]), ("DT", 1, e[1])]))
    assert summary.other_lines_text(does, False)[1:] == [
        "  CLK, DT: a rotary encoder: 60 steps, 40 one way, 20 the other, its contacts bouncing up to 260 us"]
    assert (does[0]["steps"], does[1]["steps"]) == ([40, 20], [20, 40])


def test_a_sensor_that_does_not_answer():
    """A DHT's start and a 1-Wire reset, again and again, with nothing after them."""
    def lows(s, n=4):
        return [x for k in range(n) for x in (1_000_000 * k + 5000, 1_000_000 * k + 5000 + s)]
    does = other_lines.of(_cap([("DHT", 1, lows(20_000)), ("DQ", 1, lows(480, 8)), ("X", 1, lows(100_000))]))
    assert summary.other_lines_text(does, False)[1:3] == [
        "  DHT: a DHT sensor is asked 4 times (low for 20 ms), and nothing answers",
        "  DQ: 1-Wire devices are asked who is there 8 times (low for 480 us), and nothing answers"]
    assert summary.other_lines_text(does, False)[3] == "  X: low pulses of 100 ms, at 1 Hz"


def test_the_four_phases_of_a_stepper_motor():
    """One after another in a ring, whatever the order of the wires; a counter's bits are none."""
    def told(seq, back=0):
        e, now = [[], [], [], []], seq[0]
        for k in range(1, 60):
            new = seq[(k if k < 60 - back else 2 * (59 - back) - k) % len(seq)]
            for b in range(4):
                if (now ^ new) >> b & 1:
                    e[b].append(2000 * k + 3 * b)
            now = new
        does = other_lines.of(_cap([(f"IN{b + 1}", seq[0] >> b & 1, e[b]) for b in (0, 2, 1, 3)]))
        assert does[0]["does"] != "phases" or does[0]["phases"] == ["IN1", "IN2", "IN3", "IN4"]
        return summary.other_lines_text(does, False)[1]
    assert told([1, 3, 2, 6, 4, 12, 8, 9]) == (
        "  IN1, IN3, IN2, IN4: a stepper motor's four phases, half steps: 59 steps, all one way, 500.8 a second")
    assert told([3, 6, 12, 9], 20) == ("  IN1, IN3, IN2, IN4: a stepper motor's four phases, full steps: 59 steps, "
                                       "39 one way, 20 the other, 499.3 a second")
    assert "or the digits of a display: 59 steps" in told([1, 2, 4, 8])
    assert "phases" not in told(list(range(16)))


def test_a_few_steps_late_are_steps_still():
    """An interrupt makes one pulse in many longer: the others are of one length all the same."""
    e = [x for k in range(200) for x in (1000 + 300 * k + k * k % 97, 1010 + 300 * k + k * k % 97 + 4 * (k == 77))]
    (d,) = other_lines.of(_cap([("STEP", 0, e)]))
    assert (d["pulses"], d["high_s"]) == (200, [1e-05, 1.4e-05])
    e[2 * 80 + 1] += 40
    assert "pulses" not in other_lines.of(_cap([("STEP", 0, e)]))[0]


def test_an_i2s_with_no_data():
    """Its bit clock and WS, in step, beside a data line that never moves or was not captured."""
    def square(half, n, at):
        return [at + k * half for k in range(n)]
    clocks = [("BCLK", 0, square(4, 5120, 100)), ("WS", 0, square(256, 78, 104 + 256))]
    cap = _cap([*clocks, ("SD", 0, [])])
    cap.rate = 24.576e6
    does = other_lines.of(cap)
    assert does[1] == {"line": "WS", "does": "i2s_clocks", "freq_hz": 48000.0, "slot_bits": 32, "with": "BCLK"}
    assert summary.other_lines_text(does, False)[1:] == [
        "  BCLK, WS: an I2S's clocks, 48 kHz with 32 bits a slot, and no data: its data line silent, or not captured",
        "  SD: stays low"]
    # (WS off the bit clock's edges, or a line beside them that moves: no more than what each does)
    for lines in ([clocks[0], ("WS", 0, square(256, 78, 102 + 256))], [*clocks, ("X", 0, [5, 90, 900])]):
        cap = _cap(lines)
        cap.rate = 24.576e6
        assert all(d["does"] != "i2s_clocks" for d in other_lines.of(cap))


def test_a_wave_in_bursts():
    """An infrared remote's carrier (Sony's marks of 2.4, 1.2 and 0.6 ms), of a format that is not read."""
    e, t = [], 1000
    for ms in [2.4] + [1.2, 0.6, 0.6, 1.2, 0.6, 1.2]:
        for k in range(round(ms * 1000 / 26)):
            e += [t + 26 * k, t + 26 * k + 9]
        t += round(ms * 1000) + 600
    for idle in (0, 1):
        assert summary.other_lines_text(other_lines.of(_cap([("IR", idle, e)])), False)[1:] == [
            "  IR: 7 bursts of a wave of 38.46 kHz (an infrared remote's carrier?), each 598 us to 2.39 ms long"]


def test_beside_a_bus():
    """The lines no claim has alone, after the buses."""
    cap = _cap([("TX", 1, [500]), ("RX", 1, []), ("INT", 1, [700, 900])], [_volts("TX", [0.0, 3.3])])
    does = other_lines.of(cap, [{"protocol": "uart", "roles": {"data": "TX"}}])
    assert does == [{"line": "RX", "does": "still", "level": 1}, {"line": "INT", "does": "moves", "changes": 2,
                                                                         "low_s": [2e-4, 2e-4]}]
    assert summary.other_lines_text(does, True) == ["in no bus:", "  RX: stays high", "  INT: 2 changes, low for 200 us"]
    assert summary.other_lines_text([], True) == []


@pytest.mark.parametrize("text, first", [("", "no line moves"), ("#10\n1!\n#30\n0!\n", "")])
def test_the_document_and_the_summary_tell(tmp_path, text, first):
    from wireskein import decode
    from wireskein.cli import _summary_of_file
    f = tmp_path / "a.vcd"
    f.write_text("$timescale 1us $end\n$var wire 1 ! SDA $end\n$var wire 1 \" SCL $end\n$enddefinitions $end\n"
                 f"#0\n0!\n1\"\n{text}#100000\n")
    doc = decode.analyze_file(f)
    p = doc["parts"][0]
    assert p["claims"] == [] and [d["line"] for d in p["other_lines"]] == ["SDA", "SCL"]
    assert p["other_lines"][1] == {"line": "SCL", "does": "still", "level": 1}
    lines = summary.text(_summary_of_file(f, None, None, None))
    assert lines[1] == "no bus found" + (f": {first}" if first else "")
    assert not any("quality" in x for x in lines)


def test_a_servo_a_receivers_channels_and_a_pwm_that_changes():
    servo = [t for k in range(20) for t in (20000 * k + 100, 20000 * k + 1300 + 30 * k)]
    still = [t for k in range(20) for t in (20000 * k + 100, 20000 * k + 1600)]
    pwm = [t for k in range(40) for t in (1000 * k + 100, 1000 * k + 200 + 20 * k)]
    at, ppm = [1500, 1200, 1000, 1500, 1800, 2000], []
    for k in range(5):
        t = 5000 + 22000 * k
        for c in [*at, 0]:
            ppm += [t, t + 300]
            t += c
    cap = _cap([("S1", 0, servo), ("S2", 0, still), ("P", 0, pwm), ("RX", 0, ppm), ("RXN", 1, ppm)])
    does = other_lines.of(cap)
    assert summary.other_lines_text(does, False) == [
        "no bus found",
        "  S1: a servo's pulses of 1.2 to 1.77 ms, at 50 Hz",
        "  S2: a servo's pulses of 1.5 ms, at 50 Hz",
        "  P: a PWM of 1 kHz, high 10 to 88 %",
        "  RX, RXN: a radio receiver's 6 channels (PPM), at 45.45 Hz: 1.5, 1.2, 1, 1.5, 1.8, 2 ms",
    ]
    assert does[3]["channels_s"] == [x / 1e6 for x in at]


def test_pulses_of_one_length_at_any_pace(tmp_path):
    at = np.cumsum([1000, 700, 900, 2500, 40000, 800, 667, 1200, 3000])
    e = np.sort(np.concatenate((at, at + 10)))
    cap = _cap([("STEP", 0, e), ("STEPN", 1, e), ("X", 0, np.sort(np.concatenate((at, at + 10 * np.arange(1, 10)))))])
    does = other_lines.of(cap)
    assert does[0] == {"line": "STEP", "does": "moves", "changes": 18, "pulses": 9, "high_s": [1e-5, 1e-5],
                       "apart_s": [0.000667, 0.04]}
    assert summary.other_lines_text(does, False)[1:] == [
        "  STEP: 9 pulses of 10 us, 667 us to 40 ms apart",
        "  STEPN: 9 low pulses of 10 us, 667 us to 40 ms apart",
        "  X: 18 changes, high for 10 us to 90 us, low for 607 us to 40 ms",
    ]
    decode._save(tmp_path / "a.wireskein", cap)
    assert decode.analyze_file(tmp_path / "a.wireskein")["parts"][0]["other_lines"] == does


def _second(k, station, ones):
    """What the line of a station's second `k` does: (from, for) in tenths of a second."""
    one = k in ones
    if station == "DCF77":
        return [] if k == 59 else [(0, 1 + one)]
    if station == "MSF":
        return [(0, 5)] if k == 0 else [(0, 1 + one)]
    mark, zero = (2, 8) if station == "JJY" else (8, 2)
    return [(0, mark if k == 0 or k % 10 == 9 else 5 if one else zero)]


# 2026-12-28 (a Monday) 10:45, each station's way: DCF77 and MSF of the minute to come, JJY and WWVB of their own
CLOCKS = {
    "DCF77": ("CET", 60, [18, 20, 21, 23, 27, 28, 33, 35, 39, 41, 42, 46, 49, 51, 52, 55]),
    "JJY": ("JST", 0, [1, 6, 8, 13, 22, 23, 26, 27, 32, 36, 37, 43, 46, 47, 52]),
    "WWVB": ("UTC", 0, [1, 6, 8, 13, 22, 23, 26, 27, 32, 37, 47, 51, 52]),
}


@pytest.mark.parametrize("station", CLOCKS)
@pytest.mark.parametrize("up", [0, 1])
def test_a_radio_clocks_time(station, up, tmp_path):
    zone, at, ones = CLOCKS[station]
    e = [300_000 + 1_000_000 * k + 100_000 * t for k in range(75) for a, n in _second(k % 60, station, ones)
         for t in (a, a + n)]
    cap = Capture(1e6, 76_000_000, [Channel("T", up, np.array(e, np.int64))], {})
    decode._save(tmp_path / "a.wireskein", cap)
    (d,) = decode.analyze_file(tmp_path / "a.wireskein")["parts"][0]["other_lines"]
    assert d == {"line": "T", "does": "radio_clock", "stations": [station], "seconds": 75,
                 "time": "2026-12-28 10:45", "zone": zone, "time_s": at + 0.3, "minutes": 1}
    assert other_lines.of(cap)[0] == d
    assert summary.other_lines_text([d], False)[1] == \
        f"  T: a radio clock's signal ({station}): 2026-12-28 10:45 {zone}, at {at + 0.3:g} s"


def test_a_blink_each_second_is_no_radio_clock():
    for high in (lambda k: 1, lambda k: 5, lambda k: 5 + 3 * (k % 2), lambda k: 2 if k % 5 == 0 else 8):
        e = [1_000_000 * k + 100_000 * t for k in range(90) for t in (1, 1 + high(k))]
        (d,) = other_lines.of(Capture(1e6, 91_000_000, [Channel("T", 0, np.array(e, np.int64))], {}))
        assert d["does"] in ("clock", "pulses")


def _clocked(words, load=None, latch=None, q=None):
    """Words of eight bits on a clock at rest low, a pulse of `load` before each or `latch` after it."""
    clk, line, pulses, level, t = [], [], [], 1, 1000
    for v in words:
        if load:
            pulses += [t, t + load]
            if q is not None and level != v >> 7:
                line.append(t + 1)
                level ^= 1
            t += load + 12
        for k in range(8):
            if q is None and level != (v >> (7 - k) & 1):
                line.append(t)
                level ^= 1
            clk += [t + 8, t + 16]
            after = (v >> (6 - k) & 1) if k < 7 else 0
            if q is not None and level != after:
                line.append(t + 9)
                level ^= 1
            t += 16
        if latch:
            pulses += [t + 8, t + 8 + latch]
        t += 4000
    return clk, line, pulses


def _read(cap):
    """What the engine reads: its claims, and what the lines in none do."""
    claims = decode.export(decode.analyze(cap), cap, "all")["claims"]
    return claims, other_lines.of(cap, claims)


def test_a_shift_register_s_latch_and_load():
    """What says when a shift register's bits count: beside its bus, and in it where the first bit is its."""
    words = [(k * 37 + 11) & 0xFF for k in range(40)]
    clk, ds, st = _clocked(words, latch=6)
    claims, does = _read(_cap([("SHCP", 0, clk), ("DS", 1, ds), ("STCP", 0, st)], rate=4e6))
    assert [t["DS"] for t in claims[0]["layers"]["transfers"]] == [f"{v:02x}" for v in words]
    assert summary.other_lines_text(does, True)[1:] == [
        "  STCP: a high pulse of 1.5 us after each transfer on SHCP, as a shift register's latch or load: 40 of them"]


@pytest.mark.skipif(_engines.engine() != "rust", reason="read by the Rust engine")
def test_a_shift_register_read_in():
    words = [0xFF] * 10 + [0xDF] * 10 + [0xF7] * 10
    clk, q, pl = _clocked(words, load=20, q=True)
    claims, does = _read(_cap([("PL", 1, pl), ("CP", 0, clk), ("Q7", 1, q)], rate=4e6))
    (c,) = claims
    assert (c["protocol"], c["verdict"], c["roles"]) == ("spi", "confirmed", {"clk": "CP", "miso": "Q7"})
    assert [t["Q7"] for t in c["layers"]["transfers"]] == [f"{v:02x}" for v in words]
    assert c["params"]["load"] == "PL"
    assert [(d["line"], d["does"], d["when"], d["low"]) for d in does] == [("PL", "latch", "before", True)]


def test_a_driver_s_enable():
    tx, de, t = [], [], 5000
    for k in range(6):
        de.append(t)
        t += 100
        level = 1
        for x in (0x11, 0x03, k, 0x20 + k, 0x55, 0xA7 ^ k):
            for b in [0, *(x >> i & 1 for i in range(8)), 1]:
                if b != level:
                    tx.append(t)
                    level = b
                t += 104
        de.append(t + 50)
        t += 20_000
    for first, low in ((0, False), (1, True)):
        claims, does = _read(_cap([("DI", 1, tx), ("DE", first, de)]))
        assert [c["protocol"] for c in claims] == ["uart"]
        assert summary.other_lines_text(does, True)[1:] == [
            f"  DE: {'low' if low else 'high'} while DI is busy and only then, 6 times: an enable (an RS-485 "
            "driver's, a select)"]


def test_a_driver_let_go_before_the_last_character_is_out():
    """An RS-485 driver whose DE falls as the last character is handed over, not as it is out: said of DE, and what the
    others got (`RO`) is read all the same, whatever stub of the last character is left."""
    for cut in (960, 700, 1010):                # (ticks before the end; a bit is 104)
        tx, de, ro, t = [], [], [], 5000
        for k in range(6):
            de.append(t)
            t += 100
            off, level = t + 6 * 1040 - cut, 1
            for x in (0x11, 0x03, k, 0x20 + k, 0x55, 0xA2 ^ k):
                for b in [0, *(x >> i & 1 for i in range(8)), 1]:
                    if b != level:
                        tx.append(t)
                        if t < off:
                            ro.append(t)
                        level = b
                    t += 104
            de.append(off)
            if len(ro) % 2:
                ro.append(off)
            t += 20_000
        claims, does = _read(_cap([("RO", 1, ro), ("DI", 1, tx), ("DE", 0, de)]))
        assert [(c["protocol"], c["roles"]) for c in claims] == [("uart", {"data": "DI"}), ("uart", {"data": "RO"})]
        assert summary.other_lines_text(does, True)[1:] == [
            "  DE: high while DI is busy and only then, 6 times: an enable (an RS-485 driver's, a select); let go before "
            "the last character is out, 6 times"], cut


def test_one_request_is_enough_of_a_line_named_an_enable():
    """One request only: DE's hold is told by its name, and the stub it leaves, a fifth of a bit, is no bit time."""
    tx, t, level = [], 2100, 1
    for x in (0x01, 0x03, 0x00, 0x00, 0x00, 0x02, 0xC4, 0x0B):
        for b in [0, *(x >> i & 1 for i in range(8)), 1]:
            if b != level:
                tx.append(t)
                level = b
            t += 104
    off = tx[-4] + 20                           # (let go a fifth of a bit after a fall in the last character)
    bus = [*tx[:-3], off]
    for name, does in (("DE", "enable"), ("LED", "moves")):
        claims, told = _read(_cap([("BUS", 1, bus), ("TX", 1, tx), (name, 0, [2000, off])]))
        assert [c["roles"]["data"] for c in claims if c["protocol"] == "uart"] == ["BUS", "TX"]
        assert [d["does"] for d in told if d["line"] == name] == [does]


@pytest.mark.parametrize("how, text", [("spike", b"Hello"), ("bounces", b"Hello"), ("clean", b"'\"EVU")])
def test_a_few_characters_with_a_spike_or_bounces_are_a_uart(how, text):
    """The bit time of a short line is taken as the spike or the bounces are out: theirs is no bit. A word that looks
    like a clock's beat is one too."""
    e, t, level = [], 3000, 1
    for x in text:
        for b in [0, *(x >> i & 1 for i in range(8)), 1]:
            if b != level:
                e.append(t)
                level = b
            t += 104
    if how == "spike":
        got = sorted([*e, e[5] + 52, e[5] + 53])
    elif how == "clean":
        got = e
    else:
        got = [y for i, x in enumerate(e) for y in ([x, x + 2, x + 4] if i % 3 == 0 else [x])]
    claims, _ = _read(_cap([("RX", 1, got)]))
    assert [(c["protocol"], round(c["params"]["baud"], -2)) for c in claims] == [("uart", 9600)]


@pytest.mark.parametrize("bit", [8.0, 8.68])
@pytest.mark.parametrize("how", ["spike", "bounces"])
def test_a_uart_of_few_samples_a_bit_with_a_spike_or_bounces(how, bit):
    """115200 baud at 1 MS/s, its edges bouncing for two samples: merged where they are, not moved; and a spike that cuts
    a bit in two is no bounce."""
    e, t, level = [], 3000.0, 1
    for x in b"ready\r\n":
        for b in [0, *(x >> i & 1 for i in range(8)), 1]:
            if b != level:
                e.append(round(t))
                level = b
            t += bit
    if how == "spike":
        got = sorted([*e, e[4] + 4, e[4] + 5])
    else:
        got = [y for i, x in enumerate(e) for y in ([x, x + 1, x + 2] if i % 3 == 0 else [x])]
    claims, _ = _read(_cap([("RX", 1, got)]))
    assert [c["protocol"] for c in claims] == ["uart"]
    assert claims[0]["params"]["baud"] == pytest.approx(1e6 / bit, rel=0.03)


def test_a_line_that_makes_a_uart_wait():
    tx, cts, t = [], [], 5000
    for k in range(200):
        level = 1
        for b in [0, *(0x21 + 7 * k % 90 >> i & 1 for i in range(8)), 1]:
            if b != level:
                tx.append(t)
                level = b
            t += 104
        if k % 40 == 38:                        # (told to wait in the middle of the next character)
            cts.append(t + 300)
        if k % 40 == 39:
            t += 30_000
            cts.append(t - 200)
    for first, low in ((0, False), (1, True)):
        claims, does = _read(_cap([("TX", 1, tx), ("CTS", first, cts)]))
        assert [c["protocol"] for c in claims] == ["uart"]
        assert summary.other_lines_text(does, True)[1:] == [
            f"  CTS: TX waits while it is {'low' if low else 'high'}, 4 times: flow control (RTS / CTS) or a busy line"]


def test_a_blink_a_fan_and_a_dimmer():
    half = 10_000
    zero = [x for k in range(60) for x in (1000 + half * k, 1400 + half * k)]
    gate = [x for k in range(60) for x in (3000 + half * k + 60 * k, 3050 + half * k + 60 * k)]
    does = other_lines.of(_cap([
        ("LED", 0, [300_000 + 500_000 * k for k in range(8)]), ("TACH", 1, [7000 + 10_000 * k for k in range(60)]),
        ("ZC", 0, zero), ("GATE", 0, gate), ("PIR", 0, [700_000, 3_200_000, 6_100_000, 8_400_000])]))
    assert summary.other_lines_text(does, False)[1:] == [
        "  LED: a steady square wave of 1 Hz, high 50 %",
        "  TACH: a steady square wave of 50 Hz, high 50 %: 1500 rpm of a fan of two pulses a turn",
        "  ZC: the zero crossings of the mains, 50 Hz, a dimmer's gate GATE fired after each",
        "  GATE: a dimmer's gate, fired 2 ms to 5.48 ms after each zero crossing on ZC: 40 to 95 % of the power",
        "  PIR: 4 changes, high for 2.3 s to 2.5 s, low for 2.9 s"]


def test_the_bits_of_a_counter():
    def lines(number, n=60):
        return [(f"S{b}", number(0) >> b & 1, [1000 * k + b for k in range(1, n)
                                               if (number(k) ^ number(k - 1)) >> b & 1]) for b in range(4)]
    for number, a, b in ((lambda k: k % 16, 0, 15), (lambda k: k % 10, 0, 9), (lambda k: 15 - k % 16, 15, 0)):
        does = other_lines.of(_cap(lines(number)))
        assert summary.other_lines_text(does, False)[1:] == [
            f"  S{k}: bit {k} of a number counted from {a} to {b} (S0, S1, S2, S3), a step every 1 ms" for k in range(4)]
    does = other_lines.of(_cap(lines(lambda k: (k % 16) ^ (k % 16) >> 1)))
    assert all(d["does"] != "counter" for d in does)
