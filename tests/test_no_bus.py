"""Where no bus is found: what each line does, alike in both engines, and the words the command lines say."""
import numpy as np
import pytest

from wireskein import summary
from wireskein._engine import no_bus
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
    assert summary.no_bus_text(no_bus.of(cap)) == [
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
    does = no_bus.of(_cap([(f"D{k}", k % 2, []) for k in range(20)]))
    said = summary.no_bus_text(does)
    assert said[0] == "no bus found: no line moves"
    assert said[-1] == "  ... 4 more lines" and len(said) == 18


@pytest.mark.parametrize("text, first", [("", "no line moves"), ("#10\n1!\n#30\n0!\n", "")])
def test_the_document_and_the_summary_tell(tmp_path, text, first):
    from wireskein import decode
    from wireskein.cli import _summary_of_file
    f = tmp_path / "a.vcd"
    f.write_text("$timescale 1us $end\n$var wire 1 ! SDA $end\n$var wire 1 \" SCL $end\n$enddefinitions $end\n"
                 f"#0\n0!\n1\"\n{text}#100000\n")
    doc = decode.analyze_file(f)
    p = doc["parts"][0]
    assert p["claims"] == [] and [d["line"] for d in p["no_bus"]] == ["SDA", "SCL"]
    assert p["no_bus"][1] == {"line": "SCL", "does": "still", "level": 1}
    lines = summary.text(_summary_of_file(f, None, None, None))
    assert lines[1] == "no bus found" + (f": {first}" if first else "")
    assert not any("quality" in x for x in lines)
