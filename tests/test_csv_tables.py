"""Tables of numbers read as lines (docs/interface.md §2): the shapes oscilloscopes save, and those made by hand. The
truth is what each text was written from."""

import numpy as np
import pytest

import wireskein
from wireskein import decode
from wireskein._engine import csvio, csvtable

TEXT = b"Hello, table"


def volts(rate, baud=9600, text=TEXT):
    """A UART's line in volts, a sample each 1/rate."""
    bits = [1] * 12
    for b in text:
        bits += [0, *((b >> k) & 1 for k in range(8)), 1]
    bits += [1] * 12
    n = int(len(bits) * rate / baud)
    return [round(3.3 * bits[int(k * baud / rate)] + 0.01 * (k % 3), 2) for k in range(n)]


V = volts(200e3)
N = len(V)


def rows(line):
    return "".join(line(k, v) + "\n" for k, v in enumerate(V))


SHAPES = {
    "names and units on two lines": "x-axis,1\nsecond,Volt\n" + rows(lambda k, v: f"{-1e-3 + k * 5e-6:.8E},{v:+.3E}"),
    "metadata first": ("Record Length,Analog:%d\nSample Interval,Analog:5.000000e-06\nVertical Units,CH1:V\n"
                       "Model Number,X\nSource,CH1\nSecond,Volt\n" % N
                       + rows(lambda k, v: f"{-0.005 + k * 5e-6:.8f},{v:.5f}")),
    "the samples' numbers and the time between them": ("X,CH1,Start,Increment,\nSequence,Volt,-1.0e-03,5.0e-06\n"
                                                      + rows(lambda k, v: f"{k},{v:.2e},")),
    "no times, the one between samples in the head": ("CH1V,t0 =-1.250000e-03, tInc = 5.000000e-06,\n"
                                                    + rows(lambda k, v: f"{v:.4f},,")),
    "words beside the first numbers": "".join(
        f"{w},{-0.002 + k * 5e-6:.12f},{v:9.5f},\n" for k, (w, v) in enumerate(zip(
            ["Record Length,2.5e+03,", "Sample Interval,5.0e-06,", "Trigger Point,1.25e+03,", ",,", ",,", "Source,CH1,",
             "Vertical Units,V,"] + [",,"] * N, V))),
    "milliseconds and millivolts": ("Time,Channel A\n(ms),(mV)\n\n"
                                  + rows(lambda k, v: f"{k * 5e-3 - 1:.8f},{v * 1000:.1f}")),
    "units in the names": "Time (us),CH1 (V)\r\n" + rows(lambda k, v: f"{k * 5},{v}\r"),
    "semicolons and decimal commas": "Zeit (s);CH1 (V)\n" + rows(
        lambda k, v: f"{k * 5e-6:.6f};{v:.2f}".replace(".", ",")),
    "tabs and no names": rows(lambda k, v: f"{k * 5e-6:.6f}\t{v}"),
    # (six digits: five samples to each time written)
    "times written coarsely": "TIME,CH1\n" + rows(lambda k, v: f"{k * 5e-6:.5f},{v}"),
}


@pytest.fixture(params=SHAPES, ids=lambda x: x.replace(" ", "-"))
def shape(request, tmp_path):
    p = tmp_path / "scope.csv"
    p.write_text(SHAPES[request.param], encoding="utf-8", newline="")
    return p


def test_each_shape_is_the_same_recording(shape):
    cap = csvio.read_csv(shape)
    assert not cap.channels and len(cap.analog) == 1
    a = cap.analog[0]
    assert a.unit == "V" and a.name in ("CH1", "Channel A")
    assert float(a.rate_hz) == pytest.approx(200e3, rel=1e-4) and len(a.values) == N
    assert np.allclose(a.values, V, atol=6e-3)


def test_and_its_bus_is_found(shape):
    ex = decode.analyze_file(shape) if hasattr(decode, "analyze_file") else wireskein.analyze(shape)
    c = ex["parts"][0]["claims"]
    assert [x["protocol"] for x in c] == ["uart"]


def test_the_rate_is_the_roundest_that_fits():
    f = csvtable._round_rate
    assert f(1 / 4.0000001e-7, 1e-6) == 2_500_000 and f(999_999.7, 1e-6) == 1_000_000
    assert f(1 / 3e-6, 1e-9) == csvtable.Fraction(1_000_000, 3)


def test_logic_levels_at_uneven_times(tmp_path):
    p = tmp_path / "x.csv"
    p.write_text("Time,SCL,SDA\n0,1,1\n0.000010,1,0\n0.000013,0,0\n0.000020,1,0\n0.000021,1,1\n")
    cap = csvio.read_csv(p)
    assert [(c.name, c.initial) for c in cap.channels] == [("SCL", 1), ("SDA", 1)]
    t = [round(float(e / cap.rate) * 1e6, 3) for e in cap.channels[0].edges]
    assert t == [13, 20] and not cap.analog


@pytest.mark.parametrize("text", [
    "a,b\nhello,1\n", "name,count\napples,3\npears,4\n", "3,1\n2,5\n9,1\n", "0.5\n0.6\n0.7\n", "1,2\n", "",
    "x\n1;2;3\n", "0,1\n0,2\n",
    "a,b,c\n0,0,1\n1,1,0\n", "SCL,SDA\n0,1\n0,0\n1,0\n1,1\n"])
def test_other_text_is_none(text):
    assert not csvio.looks_like(text.encode())


@pytest.mark.parametrize("more, why", [
    ("0.3,x\n", "line 5: x is no number"), ("0.3\n", "line 5: 1 fields"), ("0.1,1.5\n", "line 5: time 0.1 before")])
def test_a_line_with_something_wrong_is_named(tmp_path, more, why):
    p = tmp_path / "x.csv"
    p.write_text("Time,V\n0,1.5\n0.1,2.5\n0.2,1.5\n" + more)
    with pytest.raises(ValueError, match=why):
        csvio.read_csv(p)
