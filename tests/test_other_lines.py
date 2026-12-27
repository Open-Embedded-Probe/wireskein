"""What the lines in no bus do, alike in both engines, and the words the command lines say."""
import numpy as np
import pytest

from wireskein import decode, summary
from wireskein._engine import other_lines
from wireskein._engine.model import AnalogTrace, Capture, Channel


def _cap(channels, analog=()):
    return Capture(1e6, 100_000, [Channel(n, i, np.array(e, np.int64)) for n, i, e in channels], {}, list(analog))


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
    assert said[:4] == ["no bus found", "  D0, L: stays low", "  D1: 1 change", "  D2: 2 changes"]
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
        "  C: 20 changes; read as a UART at 1200 baud: 'O' 'K' 0x0a", "  D, E: 6 changes"]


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
        "  H: a steady square wave of 1 kHz, high 50 %", "  L: a steady square wave of 1 kHz, high 51 %"]
    assert (does[3]["with"], does[4]["with"]) == ("B", "A")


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
    assert does == [{"line": "RX", "does": "still", "level": 1}, {"line": "INT", "does": "moves", "changes": 2}]
    assert summary.other_lines_text(does, True) == ["in no bus:", "  RX: stays high", "  INT: 2 changes"]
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
        "  X: 18 changes",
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
