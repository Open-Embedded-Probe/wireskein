"""What the lines in no bus do, alike in both engines, and the words the command lines say."""
import numpy as np
import pytest

from wireskein import summary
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
               [_volts("VDD", [3.28, 3.3, 3.29]), _volts("IN", [0.2, 1.4, 0.6])])
    assert summary.other_lines_text(other_lines.of(cap), False) == [
        "no bus found",
        "  SDA: stays low",
        "  SCL: stays high",
        "  PWM: a steady square wave of 10 kHz, high 25 %",
        "  CLK: 400 changes, most within 2 samples of the last: capture faster",
        "  RST: 1 change",
        "  VDD: stays at 3.29 V",
        "  IN: 0.2 to 1.4 V, not a digital signal",
    ]


def test_nothing_moves_and_a_long_list():
    does = other_lines.of(_cap([(f"D{k}", 0, [100 * (j + 1) ** 2 for j in range(k)]) for k in range(20)]
                              + [("L", 0, [])]))
    said = summary.other_lines_text(does, False)
    # (those that do the same told together)
    assert said[:4] == ["no bus found", "  D0, L: stays low", "  D1: 1 change", "  D2: 2 changes"]
    assert said[-1] == "  ... 4 more lines" and len(said) == 18
    assert summary.other_lines_text([does[0], does[-1]], False) == ["no bus found: no line moves", "  D0, L: stays low"]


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
