"""VCD: written with only the changes (and wireskein's own data in a $comment),
read back, and read from other tools."""

import subprocess
import sys
import zipfile
from fractions import Fraction

import numpy as np
import pytest

from wireskein import _fileformat as fileformat
from wireskein._engine import fileio
from wireskein.decode import _load as load


def cli(*args):
    return subprocess.run([sys.executable, "-m", "wireskein", *map(str, args)], capture_output=True, text=True)


def source(tmp_path):
    fast = np.array([(k // 3) & 1 for k in range(300)], np.uint8)
    slow = np.array([(k // 5) & 1 for k in range(30)], np.uint8)
    p = tmp_path / "a.wireskein"
    fileformat.write(p, Fraction(160_000_000, 3), [
        fileformat.Channel("CLK", fileformat.pack(fast.tobytes()), 300, acquisition={"pin": 4}),
        fileformat.Channel("SLOW", fileformat.pack(slow.tobytes()), 30, step=10, phase=2),
        fileformat.analog_raw("VBUS", [100, 200, 300], Fraction(160_000_000, 300), t0_ticks=5, zero=0,
                              scale_nv=1_000_000),
    ], probe={"chip": "esp32"})
    fileformat.note(p, "kept in the .wireskein only")
    return p


def test_round_trip_keeps_rates_steps_and_meta(tmp_path):
    p = source(tmp_path)
    r = cli("convert", p, tmp_path / "a.vcd")
    assert r.returncode == 0, r.stderr
    assert "not carried" in r.stdout                                  # the note has no place in a VCD
    with zipfile.ZipFile(p, "a") as z:
        z.writestr("view/layout.json", "{}")                          # (a CSV's values follow it)
    r = cli("convert", p, tmp_path / "a.csv")
    assert "note: a CSV has no place for attachments and notes: 1 entries not carried" in r.stdout
    text = (tmp_path / "a.vcd").read_text()
    assert "$timescale 10 ps $end" in text                            # 18.75 ns = 1875 x 10 ps
    assert fileformat.sniff(tmp_path / "a.vcd") == "vcd"
    back = load(tmp_path / "a.vcd")
    orig = fileio.load(p)
    assert back.meta["tick_hz"] == Fraction(160_000_000, 3) and back.n_samples == orig.n_samples
    for a, b in zip(orig.channels, back.channels):
        assert (a.name, a.initial, a.step, a.phase) == (b.name, b.initial, b.step, b.phase)
        assert np.array_equal(a.edges, b.edges)
    assert back.channel("CLK").acquisition == {"pin": 4}
    (v,) = back.analog
    assert v.rate_hz == Fraction(160_000_000, 300) and v.t0_ticks == 5
    assert np.allclose(v.volts(), [0.1, 0.2, 0.3])
    assert back.meta["probe"] == {"chip": "esp32"}
    assert cli("convert", tmp_path / "a.vcd", tmp_path / "b.wireskein").returncode == 0
    assert fileformat.read(tmp_path / "b.wireskein")[1][1].step == 10


def test_a_vcd_from_elsewhere(tmp_path):
    p = tmp_path / "saleae.vcd"                                       # 100 MHz samples at a 1 ns timescale
    p.write_text("""$date today $end
$timescale 1 ns $end
$scope module top $end
$var wire 1 ! SDA $end
$var wire 1 " SCL $end
$var wire 4 # BUS [3:0] $end
$var real 1 $ SAW $end
$upscope $end
$enddefinitions $end
#0
$dumpvars
1!
1"
b0101 #
r0.5 $
$end
#20
0!
x"
#30
b1 #
#50
1!
1"
r1.5 $
#70
r0.25 $
""")
    cap = load(p)
    assert cap.rate == 1e8                                            # the common divisor of the times: 10 ns
    assert [c.name for c in cap.channels] == ["SDA", "SCL", "BUS[0]", "BUS[1]", "BUS[2]", "BUS[3]"]
    sda = cap.channel("SDA")
    assert sda.initial == 1 and list(sda.edges) == [2, 5]
    assert list(cap.channel("SCL").edges) == [2, 5] and cap.meta["vcd_x_or_z"] == 1
    assert cap.channel("BUS[0]").initial == 1 and cap.channel("BUS[2]").initial == 1
    assert list(cap.channel("BUS[2]").edges) == [3]                   # 0101 -> 0001
    assert cap.analog == [] and cap.meta["vcd_not_read"][0]["name"] == "SAW"   # 0, 50, 70: not evenly spaced
    r = cli("convert", p, tmp_path / "s.wireskein")
    assert r.returncode == 0 and "SAW not read" in r.stdout


def test_evenly_spaced_reals_are_analog(tmp_path):
    p = tmp_path / "r.vcd"
    p.write_text("$timescale 1 us $end\n$scope module m $end\n$var real 64 a V $end\n$upscope $end\n"
                 "$enddefinitions $end\n#10\nr1.0 a\n#20\nr2.0 a\n#30\nr3.0 a\n")
    (v,) = load(p).analog
    assert v.rate_hz == 100_000 and list(v.volts()) == [1.0, 2.0, 3.0]


def test_a_simulators_vcd(tmp_path):
    """One name in two scopes, a vector's range as written (both ways), a bit declared alone, steps of no time; a
    time before the one before it refused."""
    p = tmp_path / "sim.vcd"
    text = ("$timescale 1ns $end\n$scope module top $end\n$var wire 1 ! clk $end\n$scope module dut $end\n"
            '$var wire 1 " clk $end\n$var reg 2 # bus [9:8] $end\n$var reg 2 % le [0:1] $end\n'
            "$var wire 1 & d [3] $end\n$var wire 1 ' ! $end\n$var wire 1 ( ! $end\n$upscope $end\n$upscope $end\n"
            '$enddefinitions $end\n#0\n$dumpvars\nx!\n0"\nb00 #\nb01 %\n0&\n0\'\n0(\n$end\n1!\n#5\n1"\nb10 #\n'
            '1&\n0&\n#10\n0!\n0"\n1!\n#15\n0!\n')
    p.write_text(text)
    cap = load(p)
    assert cap.rate == 2e9                                            # (scopes in one another: 10 ticks in the 5 ns)
    assert [(c.name, c.initial, list(c.edges)) for c in cap.channels] == [
        ("clk", 1, [30]), ("dut.clk", 0, [10, 20]), ("bus[8]", 0, []), ("bus[9]", 0, [10]), ("le[1]", 1, []),
        ("le[0]", 0, []), ("d[3]", 0, []), ("!", 0, []), ("! (2)", 0, [])]
    p.write_text(text.replace("#10", "#3"))
    with pytest.raises(ValueError, match="sim.vcd: its time goes from 5 to 3"):
        load(p)


SIM_UART = [t for i, b in enumerate(b"Hello, simulator") for k in range(10)      # 1 Mbaud, 3 bits between: 1000 ns
            for t in [(1000 * (5 + 13 * i + k), 0 if k == 0 else 1 if k == 9 else b >> (k - 1) & 1)]]


@pytest.mark.parametrize("version, kind, rate", [
    ("Icarus Verilog", "wire", 1e7), ("Generated by VerilatedVcd", "wire", 1e7), ("something else", "reg", 1e7),
    ("libsigrok 0.5.2", "wire", 1e6)])
def test_a_simulators_times_are_no_samples(tmp_path, version, kind, rate):
    """A simulator's UART changes on whole bits: read as a bit a sample, none was found ("capture faster"). An
    instrument's keeps the divisor: its samples are no finer."""
    p = tmp_path / "sim.vcd"
    p.write_text(f"$version {version} $end\n$timescale 1ns $end\n$scope module tb $end\n$var {kind} 1 ! tx $end\n"
                 "$upscope $end\n$enddefinitions $end\n#0\n1!\n"
                 + "".join(f"#{t}\n{v}!\n" for t, v in SIM_UART) + "#230000\n")
    cap = load(p)
    assert cap.rate == rate and cap.n_samples == 230_000 * rate / 1e9
    if rate == 1e7:
        r = cli("analyze", p)
        assert r.returncode == 0 and "uart(data=tx) confirmed" in r.stdout + r.stderr, r.stdout + r.stderr


@pytest.mark.parametrize("end, ticks", [("", 4), ("#30\n", 4), ("#120\n", 12), ("#125\n", 13)])
def test_the_last_time_written_is_the_recordings_end(tmp_path, end, ticks):
    """A time with no change after it (sigrok's end, a simulator's) is how long the lines stayed as they were: the last
    character of a UART has its stop bit there."""
    p = tmp_path / "end.vcd"
    p.write_text("$timescale 1ns $end\n$var wire 1 ! a $end\n$enddefinitions $end\n#0\n0!\n#10\n1!\n#30\n0!\n" + end)
    cap = load(p)
    assert (cap.rate, cap.n_samples, list(cap.channels[0].edges)) == (1e8, ticks, [1, 3])


def test_not_a_vcd(tmp_path):
    (tmp_path / "x.vcd").write_text("hello\n")
    with pytest.raises(ValueError, match="not a WireSkein file, a sigrok session"):
        load(tmp_path / "x.vcd")


def test_the_capture_id_survives_conversions(tmp_path):
    p = source(tmp_path)
    cid = fileformat.read_header(p)["id"]
    for src, dst in (("a.wireskein", "b.sr"), ("b.sr", "c.wireskein"), ("c.wireskein", "d.vcd"),
                     ("d.vcd", "e.wireskein")):
        assert cli("convert", tmp_path / src, tmp_path / dst).returncode == 0
    assert fileformat.read_header(tmp_path / "e.wireskein")["id"] == cid
    import zipfile
    with zipfile.ZipFile(tmp_path / "b.sr") as z:
        assert "wireskein/sr-extra.json" in z.namelist() and "wireskein.json" not in z.namelist()


def test_a_rate_whose_tick_is_no_whole_number_of_units(tmp_path):
    # 60 MHz: a tick is 16.67 ns, 50 / 3 of the timescale's ns. Each change is rounded to the unit (half to even),
    # and read back to its tick exactly through the tick_hz kept in the $comment
    bits = np.array([(k // 7) & 1 for k in range(600)], np.uint8)
    p = tmp_path / "a.wireskein"
    fileformat.write(p, Fraction(60_000_000), [fileformat.Channel("PA8", fileformat.pack(bits.tobytes()), 600)])
    r = cli("convert", p, tmp_path / "a.vcd")
    assert r.returncode == 0, r.stderr
    back, orig = load(tmp_path / "a.vcd"), fileio.load(p)
    assert back.n_samples == orig.n_samples
    assert np.array_equal(back.channel("PA8").edges, orig.channel("PA8").edges)
