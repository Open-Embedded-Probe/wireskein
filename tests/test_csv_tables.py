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
    "the unit after the name": "time_us,CH1_mV\n" + rows(lambda k, v: f"{k * 5},{v * 1000:.0f}"),
    "as Arduino names it": "micros,CH1\n" + rows(lambda k, v: f"{k * 5},{v}"),
    "a data frame's rows numbered": ",Time,CH1\n" + rows(lambda k, v: f"{k},{k * 5e-6:.6f},{v}"),
    "the unit in the name": "timeUs,CH1\n" + rows(lambda k, v: f"{k * 5},{v}"),
    "the unit in Japanese": "時間 (ミリ秒),CH1\n" + rows(lambda k, v: f"{k * 5e-3:.3f},{v}"),
    "no times, the rate in the head": "; made by x\n; Samplerate: 200 kHz\nCH1\n" + rows(lambda k, v: f"{v}"),
    "the samples' numbers and the rate": ("index, CH1(mV)\nSampling Rate: 200KSa/s\n"
                                          + rows(lambda k, v: f"{k},{v * 1000:.0f}")),
    "times and the rate": "# Sample rate: 2e+05Hz\n\nTime (s),CH1 (V)\n" + rows(lambda k, v: f"{k * 5e-6:.8f},{v}"),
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


def test_levels_a_sample_a_row_with_the_rate_in_the_head(tmp_path):
    """Lines of 0s and 1s alone, no times: samples at the rate the head says, the first column a line too."""
    p = tmp_path / "x.csv"
    bits = [int(v > 1) for v in V]
    p.write_text("; Channels (2/8): TX, nTX\n; Samplerate: 200 kHz\nTX,nTX\n" + "".join(f"{b},{1 - b}\n" for b in bits))
    d = decode.analyze_file(p)
    assert d["capture"]["tick_hz"] == [200_000, 1]
    c = d["parts"][0]["claims"]
    assert [(x["protocol"], x["roles"]) for x in c] == [("uart", {"data": "TX"}), ("uart", {"data": "nTX"})]


def test_samples_numbers_alone_are_no_times(tmp_path):
    """No rate in the file: said, not a sample a second."""
    p = tmp_path / "x.csv"
    p.write_text("Sample,TX\n" + "".join(f"{k},{k & 1}\n" for k in range(20)))
    for read in (csvio.read_csv, wireskein.decode.analyze_file):
        with pytest.raises(ValueError, match=r"its first column \(Sample\) is the samples' numbers, not times"):
            read(p)


@pytest.mark.parametrize("encoding, name", [("utf-16", "TX"), ("utf-16-be", "TX"), ("cp932", "CH1")])
def test_other_encodings(tmp_path, encoding, name):
    """A spreadsheet's "Unicode text" (UTF-16) is read; names in a code page not known are CH1 ..., not broken ones."""
    p = tmp_path / "x.csv"
    head = "Time\tTX\n" if name == "TX" else "時間\t送信\n"
    text = ("\ufeff" if encoding == "utf-16-be" else "") + head + rows(lambda k, v: f"{k * 5e-6:.6f}\t{v}")
    p.write_bytes(text.encode(encoding))
    assert csvio.looks_like(p.read_bytes()[:4096])
    assert [a.name for a in csvio.read_csv(p).analog] == [name]
    (c,) = decode.analyze_file(p)["parts"][0]["claims"]
    assert c["protocol"] == "uart" and c["roles"] == {"data": name}


def _of_i2c(tmp_path, names, heads=("CH1", "CH2")):
    """An I2C bus's two lines, a file each."""
    from wireskein._engine import gen
    w = [gen.Wave(1), gen.Wave(1)]
    end = gen.i2c(*w, 100e-6, [dict(addr=0x48, rw="write", bytes=b"\x01\x60"),
                               dict(addr=0x48, rw="read", bytes=b"\x19\x80")], 100e3) + 100e-6
    out = []
    for name, head, x in zip(names, heads, w):
        t = np.arange(int(end * 2e6)) / 2e6
        level = (x.initial if hasattr(x, "initial") else 1) ^ (np.searchsorted(x.times, t, "right") & 1)
        p = tmp_path / name
        p.write_text(f"TIME,{head}\n" + "".join(f"{a - 1e-3:.7f},{3.3 * b + 0.02:.2f}\n" for a, b in zip(t, level)))
        out.append(p)
    return out


def test_a_file_a_channel_is_joined(tmp_path, monkeypatch):
    from wireskein import cli
    a, b = _of_i2c(tmp_path, ("F0001CH1.CSV", "F0001CH2.CSV"))
    out = tmp_path / "both.wireskein"
    monkeypatch.setattr("sys.argv", ["wireskein", "convert", str(a), str(b), str(out)])
    cli.main()
    c = decode.analyze_file(out)["parts"][0]["claims"]
    assert [x["protocol"] for x in c] == ["i2c"] and set(c[0]["roles"].values()) == {"CH1", "CH2"}


def test_what_is_joined_and_how_it_is_named(tmp_path):
    from wireskein._engine import csvjoin
    a, b = ("a/F0001CH1.CSV", "Time,V\n0,0.5\n1,2\n2,3\n"), ("a/F0001CH2.CSV", "Time,V\n0,1.5\n1,2\n2,3\n")
    name, text = csvjoin.joined([a, b], False)
    assert name == "F0001.csv" and text.startswith("time_s,tick,CH1 (V),CH2 (V)\n0.0,0,0.5,1.5\n")
    with pytest.raises(ValueError, match="a line of one name in two files"):
        csvjoin.joined([a, ("a/F0002CH1.CSV", b[1])], False)
    assert csvjoin.joined([("SCL.csv", a[1]), ("SDA.csv", b[1])], True)[1].startswith("time_s,tick,SCL (V),SDA (V)\n")
    with pytest.raises(ValueError, match="its times are not those of a"):
        csvjoin.joined([("a", a[1]), ("b", "Time,V\n5,1.5\n6,2\n7,3\n")], True)
