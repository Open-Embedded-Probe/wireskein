"""The command line's contract (docs/interface.md), the same for `wireskein` and `wireskein-rs`: help is exit 0 on
stdout, a usage error exit 2 on stderr, a failure of the command exit 1 in one line, `-` for stdout."""

import json
import os
import shutil
import subprocess
import sys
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
