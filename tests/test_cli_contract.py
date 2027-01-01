"""The command line's contract (docs/interface.md), the same for `wireskein` and `wireskein-rs`: help is exit 0 on
stdout, a usage error exit 2 on stderr, a failure of the command exit 1 in one line, `-` for stdout."""

import json
import os
import re
import shutil
import subprocess
import sys
import zipfile
from pathlib import Path

import pytest

import demo_run

ROOT = Path(__file__).resolve().parent.parent
RS = os.environ.get("WIRESKEIN_RS") or next(
    (p for p in (ROOT / "target/release/wireskein-rs", ROOT / "target/debug/wireskein-rs") if p.exists()),
    shutil.which("wireskein-rs"))

CLIS = [pytest.param([sys.executable, "-m", "wireskein"], id="wireskein"),
        pytest.param([str(RS)] if RS else None, id="wireskein-rs",
                     marks=pytest.mark.skipif(RS is None, reason="wireskein-rs is not built"))]


def run(cli, *args):
    r = subprocess.run([*cli, *map(str, args)], capture_output=True, text=True, timeout=120)
    return r.returncode, r.stdout, r.stderr


@pytest.mark.parametrize("cli", CLIS)
def test_help_is_exit_0_on_stdout(cli):
    for cmd in ("analyze", "verify", "convert", "info", "capture"):
        code, out, err = run(cli, cmd, "-h")
        assert code == 0 and out.startswith("usage:") and err == "", (cmd, code, out[:200], err)


@pytest.mark.parametrize("cli", CLIS)
def test_usage_errors_are_exit_2_on_stderr(cli):
    # (nothing given: where to start)
    code, out, err = run(cli)
    assert code == 2 and out == "" and err.startswith(("usage:", "Start here:", "error:")), (code, out[:200], err)
    for args in (("info", "--no-such-option"), ("capture", "--source", "demo:counter")):
        code, out, err = run(cli, *args)
        assert code == 2 and out == "" and "error:" in err, (args, code, out[:200], err)


@pytest.mark.parametrize("cli", CLIS)
def test_a_failure_is_exit_1_in_one_line(cli, tmp_path):
    f = tmp_path / "x.wireskein"
    f.write_bytes(b"not a run")
    for args in (("verify", f), ("verify", tmp_path / "missing"), ("info", tmp_path / "missing.wireskein")):
        code, out, err = run(cli, *args)
        assert code == 1 and len(err.strip().splitlines()) == 1 and "Traceback" not in err, (args, code, err)


@pytest.mark.parametrize("cli", CLIS)
def test_verify_writes_dash_to_stdout(cli, tmp_path):
    d = demo_run.main(tmp_path / "run").parent          # the run's directory
    code, out, _ = run(cli, "verify", d, "--json", "-")
    assert code in (0, 1) and not (tmp_path / "-").exists() and not Path("-").exists()
    doc = json.loads(out.splitlines()[-1])                     # after the lines, as one line
    assert "results" in doc


@pytest.mark.parametrize("cli", CLIS)
def test_a_file_that_cannot_be_written_is_told_before_the_work(cli, tmp_path):
    """The folder is not there, or it is one: nothing is read first, and no lines of a result come before it."""
    f, gone = tmp_path / "a.wireskein", tmp_path / "gone"
    assert run(cli, "capture", "--source", "demo:buses", "--samples", "20k", "-o", f)[0] == 0
    spec = '{"buses": [{"protocol": "i2c", "pins": {"scl": "SCL", "sda": "SDA"}}]}'
    for args in (["analyze", f, "--out"], ["analyze", f, "--split", "workers=1", "--items"],
                 ["decode", f, "--spec", spec, "--out"], ["survey", f, "--out"], ["verify", f, "--junit"],
                 ["measure", f, "--out"], ["image", f, "-o"], ["convert", f], ["capture", "--source", "demo:buses", "-o"]):
        code, out, err = run(cli, *args, gone / "x.svg")
        last = err.splitlines()[-1]
        assert code in (1, 2) and out == "" and "Traceback" not in err, (args, code, out[:200], err)
        assert last.endswith(f"{gone / 'x.svg'}: there is no folder {gone}"), err
        assert run(cli, *args, tmp_path)[2].rstrip().endswith(f"{tmp_path}: a directory, not a file"), args


@pytest.mark.parametrize("cli", CLIS)
def test_out_dash_is_stdout(cli, tmp_path):
    f = tmp_path / "a.wireskein"
    assert run(cli, "capture", "--source", "demo:buses", "--samples", "20k", "-o", f)[0] == 0
    for args in (["analyze", f], ["survey", f]):
        code, out, _ = run(cli, *args, "--out", "-")
        assert code == 0 and "wireskein" in json.loads(out) and not Path("-").exists(), args


@pytest.mark.parametrize("cli", CLIS)
def test_the_file_to_write_is_one_option_by_three_names(cli, tmp_path):
    f = tmp_path / "a.wireskein"
    assert run(cli, "capture", "--source", "demo:buses", "--samples", "20k", "--out", f)[0] == 0 and f.exists()
    for k, name in enumerate(("-o", "--out", "--output")):
        for cmd, end in (("analyze", "json"), ("survey", "json"), ("image", "svg")):
            to = tmp_path / f"{cmd}{k}.{end}"
            code, _, err = run(cli, cmd, f, name, to)
            assert code == 0 and to.stat().st_size, (cmd, name, err)


@pytest.mark.parametrize("cli", CLIS)
def test_the_file_read_is_not_written_over(cli, tmp_path):
    f = tmp_path / "a.wireskein"
    assert run(cli, "capture", "--source", "demo:buses", "--samples", "2k", "-o", f)[0] == 0
    held = f.read_bytes()
    for args in (("analyze", f, "-o", f), ("analyze", f, "--items", f), ("image", f, "-o", f), ("convert", f, f),
                 ("survey", f, "--out", tmp_path / "." / "a.wireskein")):
        code, out, err = run(cli, *args)
        assert code == 2 and out == "" and "not written over" in err and f.read_bytes() == held, (args, err)


@pytest.mark.parametrize("cli", CLIS)
def test_a_recording_goes_to_a_file_not_to_stdout(cli, tmp_path):
    f = tmp_path / "a.wireskein"
    assert run(cli, "capture", "--source", "demo:buses", "--samples", "2k", "-o", f)[0] == 0
    for args in (("capture", "--source", "demo:buses", "--samples", "2k", "-o", "-"), ("convert", f, "-")):
        code, out, err = run(cli, *args)
        assert code == 1 and out == "" and "not to stdout" in err and not Path("-").exists(), (args, err)


@pytest.mark.parametrize("cli", CLIS)
def test_capture_list_and_threshold(cli, tmp_path):
    code, out, _ = run(cli, "capture", "--list", "--source", "demo")
    assert code == 0 and out.splitlines() == ["demo:counter\tthe demo device (a counter, no hardware)",
                                         "demo:buses\tthe demo device (UART, I2C and SPI, no hardware)",
                                         "demo:analog\tthe demo device (voltages: UART, I2C and a sine, no hardware)"]
    o = tmp_path / "t.wireskein"
    code, _, err = run(cli, "capture", "--source", "demo:?lines=8", "--channels", "A=D0", "--rate", "1M",
                       "--samples", "10k", "--threshold", "1.4V", "-o", o)
    assert code == 0, err
    import zipfile
    with zipfile.ZipFile(o) as z:
        assert json.loads(z.read("capture.json"))["meta"]["probe"]["threshold_v"] == 1.4


@pytest.mark.parametrize("cli", CLIS)
@pytest.mark.parametrize("source, told, held", [
    ("demo:buses", "--channels TX=D0,SCL=D1,SDA=D2,SCLK=D3,MOSI=D4,MISO=D5,CS=D6,RX=D7 --rate 10M --samples 1000000",
     "8 logic channels, 1000000 ticks at 10 MS/s (0.1 s)"),
    ("demo:buses?lines=2 --rate 2M", "--channels TX=D0,SCL=D1 --samples 200000",
     "2 logic channels, 200000 ticks at 2 MS/s (0.1 s)"),
    ("demo:analog --samples 1k", "--analog TX=A0,SCL=A1,SDA=A2,SINE=A3 --rate 5M",
     "4 analog channels, 1000 ticks at 5 MS/s (0.0002 s)"),
    ("demo:counter --channels D3 --rate 1M --samples 100", None, "1 logic channel, 100 ticks at 1 MS/s (0.0001 s)")])
def test_the_demo_device_needs_its_name_only(cli, tmp_path, source, told, held):
    """What the options do not say of the demo device is chosen, and told; what they say is taken as said."""
    out = tmp_path / "a.wireskein"
    code, stdout, stderr = run(cli, "capture", "--source", *source.split(), "-o", out)
    assert code == 0, stderr
    said = [x for x in stderr.splitlines() if x.startswith("not given")]
    assert said == ([f"not given, so taken with {told}"] if told else [])
    assert stdout.splitlines()[0] == f"{out}: {held}"


@pytest.mark.parametrize("cli", CLIS)
def test_how_long_is_a_time_or_samples(cli, tmp_path):
    """--duration alone says how long a capture is, streamed or not; what is wrong is told with how it is written."""
    def taken(*args):
        out = tmp_path / "d.wireskein"
        code, told, err = run(cli, "capture", "--source", "demo:buses", *args, "-o", out)
        if code:
            return code, err.strip().splitlines()[-1].partition("wireskein")[2].partition("capture: ")[2]
        return re.search(r"channels, (.*? ticks)", told)[1]

    assert taken("--duration", "2ms", "--rate", "5M") == "10000 ticks"
    assert taken("--duration", "0.0001m", "--rate", "1M") == "6000 ticks"
    assert taken("--duration", "1ms", "--mode", "repeat", "--segments", "2", "--rate", "1M") == "2 parts, 2000 ticks"
    assert taken("--duration", "1ms", "--samples", "5") == (1, "--duration: --samples says how long (one of the two)")
    assert taken("--duration", "0") == (1, "--duration 0: more than 0 is needed")
    assert taken("--duration", "2d") == (1, "not a time: '2d'")
    kinds = "(the kinds: rise, fall, both, high, low)"
    assert taken("--trigger", "D0=rise") == (1, f"trigger D0=rise: write NAME:KIND, such as D0:rise {kinds}")
    assert taken("--trigger", "D0") == (1, f"trigger D0: write NAME:KIND, such as D0:fall {kinds}")
    # an option it does not have: in one line, the same for an option's beginning (they are written whole)
    for args, told in ((["--seconds", "1"], "--seconds"), (["--time", "2"], "--time"),
                       (["--sampels", "9"], "--sampels, did you mean --samples?")):
        assert taken(*args) == (2, f"error: unrecognized arguments: {told}")


@pytest.mark.parametrize("cli", CLIS)
def test_checks_written_wrongly_are_told_where(cli, tmp_path):
    f = ROOT / "tests/data/examples/mixed-1.wireskein"
    (tmp_path / "c.json").write_text('[{"kind": "uart"]', encoding="utf-8")

    def told(*args):
        code, _, err = run(cli, "verify", f, *args)
        assert code == 1, err
        return err.strip()

    assert f"--checks: {tmp_path / 'c.json'}: not JSON: " in told("--checks", tmp_path / "c.json")
    assert "--checks: not JSON: " in told("--checks", "[1,")
    assert told("--checks", "none.json").endswith("--checks: neither JSON nor a file: none.json")
    assert """such as --checks '[{"kind": "uart", "pin": "TX", "text": "ok"}]'""" in told()


@pytest.mark.parametrize("cli", CLIS)
def test_voltages_are_repeated_where_the_device_does(cli, tmp_path):
    """--mode repeat with an analog channel: a part at each trigger."""
    out = tmp_path / "a.wireskein"
    how = ("--rate", "5M", "--samples", "1k", "--mode", "repeat", "--segments", "3")
    code, _, err = run(cli, "capture", "--source", "demo:analog", "--analog", "SDA=A2", *how,
                       "--trigger", "SDA:fall:1.65", "--pretrigger", "100", "-o", out)
    assert code == 0, err
    import zipfile
    with zipfile.ZipFile(out) as z:
        head = json.loads(z.read("capture.json"))
    assert head["layout"] == "segments"
    assert [(p["ticks"], p["meta"]["trigger_tick"]) for p in head["parts"]] == [(1000, 100)] * 3
    first = [p["tick0"] for p in head["parts"]]
    assert first[0] + 1000 < first[1] < first[2] - 1000


@pytest.mark.parametrize("cli", CLIS)
@pytest.mark.skipif(sys.platform == "win32", reason="a Ctrl-C sent to one program is POSIX's")
def test_ctrl_c_ends_a_capture_with_what_was_taken(cli, tmp_path):
    """The first Ctrl-C ends a capture as its stop does: a stream written up to there, a wait for a trigger that never
    comes told as such; before it, that it waits."""
    import signal
    import time

    def stopped(out, *args):
        p = subprocess.Popen([*cli, "capture", "--source", "demo:buses", *args, "-o", str(out)], text=True,
                             stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                             preexec_fn=lambda: signal.signal(signal.SIGINT, signal.default_int_handler))
        time.sleep(2.5)
        p.send_signal(signal.SIGINT)
        try:
            return p, *p.communicate(timeout=20)
        finally:
            p.kill()

    f = tmp_path / "s.wireskein"
    p, out, err = stopped(f, "--mode", "stream", "--duration", "60")
    assert p.returncode == 0 and "stopped by Ctrl-C" in err and f.exists() and "8 logic channels" in out, err
    f = tmp_path / "t.wireskein"
    p, out, err = stopped(f, "--soft-trigger", "uart(RX,57600)=0x55", "--post", "1ms")
    assert p.returncode == 1 and "waiting for uart(RX,57600)=0x55 until Ctrl-C" in err and "did not come" in err, err
    assert not f.exists()


@pytest.mark.parametrize("cli", CLIS)
def test_the_channels_and_a_time_range_are_said_alike_in_every_command(cli, tmp_path):
    """--pins, --pin and --lines are one option; so are --window FROM TO and --from FROM --to TO."""
    f = tmp_path / "x.wireskein"
    assert run(cli, "capture", "--source", "demo:buses", "--samples", "50k", "-o", f)[0] == 0

    def out(*args):
        code, text, err = run(cli, *args)
        assert code == 0, (args, err)
        return re.sub(r'"analysis_seconds": ?[\d.e-]+', "", text)

    for cmd in (("analyze", f), ("summary", f), ("survey", f), ("states", f), ("image", f, "-o", "-", "--plain")):
        said = [out(*cmd, name, "SCL,SDA") for name in ("--pins", "--pin", "--lines")]
        assert said[0] == said[1] == said[2] and said[0] != out(*cmd), cmd
    assert out("states", f, "--pin", "SCL,SDA") == out("states", f, "--pin", "SCL", "--pin", "SDA")
    for cmd in (("analyze", f), ("summary", f), ("measure", f), ("image", f, "-o", "-")):
        assert out(*cmd, "--window", "1ms", "2ms") == out(*cmd, "--from", "1ms", "--to", "2ms") != out(*cmd), cmd
    for k, a in enumerate((("--window", "1ms", "2ms"), ("--from", "1ms", "--to", "2ms"))):
        assert run(cli, "convert", f, tmp_path / f"{k}.vcd", *a)[0] == 0
    assert (tmp_path / "0.vcd").read_text() == (tmp_path / "1.vcd").read_text()
    assert out("summary", f, "--to", "2ms") == out("summary", f, "--window", "0", "2ms")
    code, _, err = run(cli, "analyze", f, "--from", "1ms")
    assert code == 2 and "argument --from: needs --to too (or --window FROM TO)" in err, err


@pytest.mark.parametrize("cli", CLIS)
def test_a_long_spec_is_no_file_name(cli, tmp_path):
    """A spec written on the command line longer than a file's name can be: read as the JSON it is."""
    f = tmp_path / "x.wireskein"
    assert run(cli, "capture", "--source", "demo:buses", "--samples", "20k", "-o", f)[0] == 0
    buses = [{"protocol": "uart", "pins": {"data": p}, "params": {"baud": 115200}} for p in ("TX", "RX", "CS", "MOSI")]
    code, _, err = run(cli, "decode", f, "--spec", json.dumps({"buses": buses}), "--out", tmp_path / "o.json")
    assert code == 0 and "Traceback" not in err, err


@pytest.mark.parametrize("cli", CLIS)
def test_a_file_alone_is_attached_under_its_own_name(cli, tmp_path):
    f, notes = tmp_path / "x.wireskein", tmp_path / "notes.txt"
    assert run(cli, "capture", "--source", "demo:buses", "--samples", "10k", "-o", f)[0] == 0
    notes.write_text("seen twice\n")
    assert run(cli, "attach", f, notes)[0] == 0
    with zipfile.ZipFile(f) as z:
        assert z.read("attach/notes.txt") == b"seen twice\n"
    code, _, err = run(cli, "attach", f, "gone.txt")
    assert code == 1 and err.endswith("attach: gone.txt: no such file: give the file to store, or --text TEXT\n"), err
    code, _, err = run(cli, "attach", f, "x", notes, "--text", "y")
    assert code == 1 and err.endswith("attach: give SRC (a file) or --text, not both\n"), err


@pytest.mark.parametrize("cli", CLIS)
def test_a_channel_not_read_is_named(cli, tmp_path):
    """A VCD's `real` of values not evenly spaced (samples never taken are not made up): told, not left out in
    silence, by summary and analyze as by convert; one evenly spaced is read and nothing is told."""
    head = "$timescale 1us $end\n$var real 64 # v $end\n$var wire 1 ! d $end\n$enddefinitions $end\n#0\n0!\n"
    f, g = tmp_path / "f.vcd", tmp_path / "g.vcd"
    f.write_text(head + "r3.3 #\n#1000\nr0.0 #\n#1420\nr3.3 #\n1!\n#1520\nr0.0 #\n#1730\nr3.3 #\n")
    g.write_text(head + "".join(f"#{100 * k}\nr{k % 7}.5 #\n" for k in range(1, 40)))
    for command in ("summary", "analyze"):
        rc, _, err = run(cli, command, f)
        assert rc == 0 and "note: v not read (vcd real, not evenly spaced)" in err.splitlines(), err
        rc, _, err = run(cli, command, g)
        assert rc == 0 and "not read" not in err, err


@pytest.mark.parametrize("cli", CLIS)
def test_the_file_to_write_is_last_or_an_option(cli, tmp_path):
    """convert and image take it both ways, wherever the option stands."""
    f = tmp_path / "f.vcd"
    f.write_text("$timescale 1us $end\n$var wire 1 ! d $end\n$enddefinitions $end\n"
                 + "".join(f"#{100 * k}\n{k % 2}!\n" for k in range(40)))
    for command, end in (("convert", "csv"), ("image", "svg")):
        a = [tmp_path / f"{k}.{end}" for k in range(4)]
        for args in ((f, a[0]), (f, "-o", a[1]), (f"--out={a[2]}", f), ("--output", a[3], f, "--from", "0")):
            rc, _, err = run(cli, command, *args)
            assert rc == 0, err
        assert a[0].read_bytes() == a[1].read_bytes() == a[2].read_bytes() and a[3].exists()
        for args in ((f,), (f, "-o"), ("-o", a[0])):
            assert run(cli, command, *args)[0] == 2
    for px in ("0", "-5", "wide"):
        rc, _, err = run(cli, "image", f, f"--width={px}", a[0])
        assert rc == 2 and f"argument --width: {px}: a number of px over 0 is needed" in err
    rc, _, err = run(cli, "decode", f, "--spec", '[{"protocol": "uart", "pins": {"data": "d"}}]')
    assert rc == 1 and '--spec: not an object: {"buses": [' in err


@pytest.mark.parametrize("cli", CLIS)
def test_measures_not_there_are_told(cli, tmp_path):
    f = tmp_path / "f.vcd"
    f.write_text("$timescale 1us $end\n$var wire 1 ! d $end\n$enddefinitions $end\n#0\n0!\n#10\n1!\n#30\n0!\n")
    assert "--setup FILE.json" in run(cli, "measure", f)[1]
    rc, _, err = run(cli, "measure", f, "--setup", tmp_path / "none.json")
    assert rc == 1 and err.rstrip().endswith("none.json: no such file")
    # so is any other file an option names
    none = tmp_path / "none.json"
    for args in (("measure", f, "--measures", none), ("analyze", f, "--hint", f"@{none}"),
                 ("analyze", f, "--markers", f"@{none}"), ("segments", f, "--markers", f"@{none}"),
                 ("verify", f, "--checks", f"@{none}"),
                 ("capture", "--source", "demo:buses", "--preset", none, "-o", tmp_path / "o.wireskein")):
        rc, _, err = run(cli, *args)
        assert rc == 1 and err.rstrip().endswith("none.json: no such file") and "Errno" not in err, (args, err)
    rc, _, err = run(cli, "analyze", f, "--markers", "D6")
    assert rc == 1 and "--markers: not JSON; give {" in err
    none.write_text('{"pin": "d", "dialect": "heading"}')
    assert run(cli, "analyze", f, "--markers", f"@{none}")[0] == 0


@pytest.mark.parametrize("cli", CLIS)
def test_the_same_waves_are_read_alike_from_every_kind_of_file(cli, tmp_path):
    """A command that takes a recording takes one of any kind: the states of a .vcd, a .sr and a .csv are the
    WireSkein file's."""
    f = tmp_path / "x.wireskein"
    assert run(cli, "capture", "--source", "demo:buses", "--samples", "20k", "-o", f)[0] == 0
    first = run(cli, "states", f)
    assert first[0] == 0 and "level" in first[1]
    for kind in ("sr", "vcd", "csv"):
        assert run(cli, "convert", f, tmp_path / f"x.{kind}")[0] == 0
        assert run(cli, "states", tmp_path / f"x.{kind}")[:2] == first[:2], kind


@pytest.mark.parametrize("cli", CLIS)
def test_the_buses_to_decode_are_written_short(cli, tmp_path):
    """decode --spec 'uart(TX,115200)': the spec the JSON says, and what is wrong with one said."""
    f = tmp_path / "x.wireskein"
    assert run(cli, "capture", "--source", "demo:buses", "--samples", "20k", "-o", f)[0] == 0

    def spec(text):
        code, out, err = run(cli, "decode", f, "--json", "--spec", text)
        return json.loads(out)["spec"]["buses"] if code == 0 else err.partition("--spec: ")[2].strip()

    uart = {"protocol": "uart", "pins": {"data": "TX"}}
    framed = {**uart, "params": {"baud": 115200, "data_bits": 8, "parity": "even", "stop_bits": 1}}
    i2c = {"protocol": "i2c", "pins": {"scl": "SCL", "sda": "SDA"}, "params": {}}
    assert spec("uart(TX,115.2k,8E1)") == spec(json.dumps({"buses": [framed]})) == [framed]
    assert spec("I2C(SCL, SDA); uart(data=TX,baud=115200)") == [i2c, {**uart, "params": {"baud": 115200}}]
    spi = {"protocol": "spi", "pins": {"clk": "SCLK", "mosi": "MOSI", "cs": "CS"}}
    assert spec("spi(SCLK,MOSI,cs=CS,mode=0,bit_order=msb)") == [{**spi, "params": {"mode": 0, "bit_order": "msb"}}]
    assert spec("spi(SCLK,MOSI,CS)") == "spi: CS: say which line it is, ROLE=CS (roles left: miso, cs, dc, data)"
    assert spec("i2c(clk=SCL,sda=SDA)").startswith("i2c has no clk (its roles: scl, sda; its settings: freq_hz")
    assert spec("i2c(SCL,SDA,CS)") == "i2c: CS: a line too many"
    assert spec("uart(data=)") == "uart: data=: nothing after it"
    assert spec("uart(TX,fast)") == "uart: fast: neither a baud rate nor a frame as 8n1"
    assert spec("uartt(TX)").startswith("no protocol uartt, did you mean uart?")
    assert spec("uart(TX") == "neither JSON nor a file, nor buses as i2c(SCL,SDA): uart(TX"

    def hints(text):
        code, out, err = run(cli, "analyze", f, "--hint", text)
        return json.loads(out)["hints"] if code == 0 else err.partition("--hint: ")[2].strip()

    assert hints("uart(TX,115200)") == {"buses": [{**uart, "params": {"baud": 115200}}]}
    assert hints("uart(tx=TX)").startswith("uart has no tx (its roles: data; its settings: baud")
    assert hints("uart(TX") == "'uart(TX' is neither JSON nor protocol names, nor buses as i2c(SCL,SDA)"

    def required(text):
        code, _, err = run(cli, "analyze", f, "--out", tmp_path / "a.json", "--require", text)
        return code, err.partition("--require: ")[2].strip()

    assert required("uart(TX)") == required("uart(data=TX)") == required("uart") == (0, "")
    assert required("uart(RX)")[0] == 1 and required("i2c(SCL,SDA)")[0] == 1
    assert required("uart(tx=TX)")[1].startswith("uart has no tx (its roles: data")
    assert required("uart(TX,9600)") == (2, "a bus and its lines, without settings (baud): 'uart(TX,9600)'")
    assert required("uart(TX) uart(RX)") == (2, "not PROTOCOL or PROTOCOL(LINE,...), one bus: 'uart(TX) uart(RX)'")
