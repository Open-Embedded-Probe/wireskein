"""What instruments save in files of their own (.isf, .trc, Logic 2's .bin): read as a recording, those of one shot as
one."""
import struct

import numpy as np
import pytest

from wireskein import cli, decode
from wireskein._engine import gen
from wireskein._fileformat import sniff

RATE = 5e6


def _bus():
    """An I2C bus's two lines, in volts at 5 MS/s."""
    scl, sda = gen.Wave(1), gen.Wave(1)
    t = 40e-6
    for _ in range(4):
        t = gen.i2c(scl, sda, t, [{"addr": 0x68, "rw": "write", "bytes": b"\x00\x12"}], 100e3) + 40e-6
    cap = gen.quantize({"SCL": scl, "SDA": sda}, RATE, t, np.random.default_rng(1))
    out = {}
    for c in cap.channels:
        level = np.zeros(cap.n_samples, np.int64)
        level[np.asarray(c.edges)] = 1
        out[c.name] = 0.1 + 3.2 * ((np.cumsum(level) + c.initial) & 1)
    return out, cap


def _isf(name, volts):
    raw = np.round(volts / 0.002).astype(">i2").tobytes()
    head = (f':WFMPRE:BYT_NR 2;BIT_NR 16;ENCDG BINARY;BN_FMT RI;BYT_OR MSB;WFID "{name}, DC coupling";PT_FMT Y;'
            f'XUNIT "s";XINCR {1 / RATE:.4E};XZERO -1.0E-3;PT_OFF 0;YUNIT "V";YMULT 2.0E-3;YOFF 0.0;YZERO 0.0;:CURVE ')
    return head.encode() + b"#%d%d" % (len(str(len(raw))), len(raw)) + raw


def _digital(c, cap):
    t = np.asarray(c.edges) / cap.rate
    return (b"<SALEAE>" + struct.pack("<iiIddQ", 0, 0, c.initial, 0.0, cap.n_samples / cap.rate, len(t))
            + t.astype("<f8").tobytes())


def _convert(monkeypatch, *files):
    monkeypatch.setattr("sys.argv", ["wireskein", "convert", *map(str, files)])
    cli.main()


def _claims(path):
    return [(c["protocol"], c["verdict"], c["roles"]) for c in decode.analyze_file(path)["parts"][0]["claims"]]


def test_two_channels_of_one_shot_are_a_bus(tmp_path, monkeypatch):
    volts, cap = _bus()
    a, b = tmp_path / "tek0000CH1.isf", tmp_path / "tek0000CH2.isf"
    a.write_bytes(_isf("Ch1", volts["SCL"]))
    b.write_bytes(_isf("Ch2", volts["SDA"]))
    assert sniff(a) == "isf"
    one = decode._load(a)
    assert (one.rate, one.analog[0].name, one.n_samples) == (RATE, "CH1", cap.n_samples)
    _convert(monkeypatch, a, b, tmp_path / "out.wireskein")
    assert _claims(tmp_path / "out.wireskein") == [("i2c", "confirmed", {"scl": "CH1", "sda": "CH2"})]
    with pytest.raises((SystemExit, ValueError)):                  # (the last is not written over)
        _convert(monkeypatch, a, b)
    assert sniff(b) == "isf"


@pytest.mark.parametrize("cookie, long", [(b"AG10", "I"), (b"RG01", "Q")])
def test_an_oscilloscope_s_channels_in_one_file(tmp_path, cookie, long):
    volts, _ = _bus()
    b = cookie + struct.pack("<" + long + "I", 0, 2)
    for k, v in enumerate(volts.values()):
        v = v.astype("<f4").tobytes()
        b += (struct.pack("<iiiiifdddii", 140, 1, 1, len(v) // 4, 0, 1.0, 0.0, 1 / RATE, -1e-3, 2, 1)
              + struct.pack("<16s16s24s16sdI", b"", b"", b"", b"%d" % (k + 1), 0.0, 0)
              + struct.pack("<ihh" + long, 12 if long == "I" else 16, 1, 4, len(v)) + v)
    (tmp_path / "scope.bin").write_bytes(b)
    assert sniff(tmp_path / "scope.bin") == "bin"
    assert _claims(tmp_path / "scope.bin") == [("i2c", "confirmed", {"scl": "CH1", "sda": "CH2"})]


def test_a_logic_export_is_its_lines(tmp_path, monkeypatch):
    _, cap = _bus()
    files = []
    for k, c in enumerate(cap.channels):
        files.append(tmp_path / f"digital_{k}.bin")
        files[-1].write_bytes(_digital(c, cap))
    assert sniff(files[0]) == "saleae"
    _convert(monkeypatch, *files, tmp_path / "out.wireskein")
    got = decode._load(tmp_path / "out.wireskein")
    assert [c.name for c in got.channels] == ["D0", "D1"]
    assert _claims(tmp_path / "out.wireskein") == [("i2c", "confirmed", {"scl": "D0", "sda": "D1"})]


def test_what_is_no_wave_over_time_is_said(tmp_path):
    f = tmp_path / "rf.isf"
    f.write_bytes(b':WFMPRE:XUNIT "Hz";XINCR 3.0E+6;YMULT 1.0;:CURVE #11a')
    with pytest.raises(ValueError, match="over Hz"):
        decode._load(f)


def test_a_scope_s_segments_are_parts(tmp_path):
    from wireskein import capture, summary
    n, d = 2000, bytearray(346)
    seg = []
    for text in (b"first shot", b"the second"):
        w = gen.Wave(1)
        gen.uart(w, 100e-6, text, 115200)
        c = gen.quantize({"T": w}, 2e6, n / 2e6, np.random.default_rng(1)).channels[0]
        level = np.zeros(n, np.int64)
        level[np.asarray(c.edges)] = 1
        seg.append((1000 + 9000 * ((np.cumsum(level) + c.initial) & 1)).astype("<i2").tobytes())
    for at, form, *v in ((0, "8s", b"WAVEDESC"), (32, "<hh", 1, 1), (36, "<i", 346), (48, "<i", 32), (60, "<i", 4 * n),
                         (116, "<i", 2 * n), (144, "<i", 2), (156, "<ff", 3e-4, 0), (176, "<fd", 5e-7, 0.0),
                         (244, "1s", b"S")):
        struct.pack_into(form, d, at, *v)
    f = tmp_path / "C1--Trace--00000.trc"
    f.write_bytes(b"#9000000000" + d + struct.pack("<4d", 0, 0, 0.25, 0) + b"".join(seg))
    doc = decode.analyze_file(f)
    assert [(p["part"], [c["protocol"] for c in p["claims"]]) for p in doc["parts"]] == [(0, ["uart"]), (1, ["uart"])]
    assert doc["parts"][1]["tick0"] == 500_000
    c = capture.read(f)
    assert (len(c.parts), c.layout, c.parts[1].tick0) == (2, "segments", 500_000)
    assert len(summary.rec_of(f)["ticks"]) == 2
    with pytest.raises(ValueError, match="2 parts"):
        decode._load(f)
