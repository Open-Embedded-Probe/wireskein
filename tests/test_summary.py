"""`wireskein summary`, a loss said by the commands that read a recording, and one capture judged against checks
(`verify CAPTURE --checks`), on whichever engine runs (CI's WIRESKEIN_RUST=none too: Python's); both command lines
side by side are in test_rust_cli.py. The truth: the examples' truth files and demo_run's injected faults."""
import contextlib
import io
import json
import sys
from fractions import Fraction
from pathlib import Path

import demo_run
import pytest

from wireskein import capture as wc, cli
from wireskein.runlog import square
from wireskein.verify import with_defaults

DATA = Path(__file__).resolve().parent / "data"


def run(*args) -> tuple[str, str, int]:
    out, err = io.StringIO(), io.StringIO()
    code, old = 0, sys.argv
    sys.argv = ["wireskein", *map(str, args)]
    try:
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            try:
                cli.main()
            except SystemExit as e:
                code = e.code if isinstance(e.code, int) else 1
                if not isinstance(e.code, int) and e.code is not None:
                    err.write(f"{e.code}\n")
    finally:
        sys.argv = old
    return out.getvalue(), err.getvalue(), code


def test_summary_of_an_example():
    f = DATA / "examples" / "mixed-0.wireskein"
    truth = json.loads((DATA / "examples" / "mixed-0.truth.json").read_text())["buses"]
    out, _, code = run("summary", f, "--json")
    doc = json.loads(out)
    assert code == 0 and doc["format"] == "wireskein-summary/1" and doc["recording"]["complete"] is True
    assert sorted(b["protocol"] for b in doc["buses"]) == sorted(b["protocol"] for b in truth)
    i2c = next(b for b in doc["buses"] if b["protocol"] == "i2c")
    assert i2c["roles"] == {"scl": "D6", "sda": "D11"} and i2c["errors"] == 0
    text, _, _ = run("summary", f)
    lines = text.splitlines()
    assert lines[0].startswith(f"{f.name}: ") and lines[0].endswith(", 12 channels, complete")
    assert any(x.startswith("i2c  confirmed  scl=D6 sda=D11  3 transactions, 0 errors") for x in lines), text
    assert lines[-1].startswith("quality: ")


def test_a_loss_is_said_and_fails(tmp_path):
    n = 4000
    parts = [wc.Part(n, [wc.logic("D0", 0, [100 * (k + 1), 100 * (k + 1) + 50], n)]) for k in range(2)]
    f = wc.write(tmp_path / "lost.wireskein", wc.Capture(Fraction(1_000_000), parts, layout="segments", lost=[
        {"after_part": 0, "reason": "a test", "ticks": 7, "stopped": False}]))
    for args in (["summary"], ["analyze"]):
        out, err, code = run(args[0], f, *args[1:])
        assert code == 1 and out and "INCOMPLETE: 1 loss, 7 ticks lost against 8000 taken" in err, (args, err)
    # survey reads one part: a capture stopped by its loss
    one = wc.write(tmp_path / "stopped.wireskein", wc.Capture(Fraction(1_000_000), parts[:1], lost=[
        {"after_part": 0, "reason": "a test", "stopped": True}]))
    out, err, code = run("survey", one)
    assert code == 1 and out and "INCOMPLETE: 1 loss" in err and "stopped there" in err, err
    doc = json.loads(run("summary", f, "--json")[0])
    assert doc["recording"]["complete"] is False and doc["recording"]["lost"][0]["ticks"] == 7


def test_a_check_left_short_takes_its_builders_defaults():
    x = {"kind": "square", "pin": "PA1", "freq_hz": 1000.0, "duty": 0.5}
    assert with_defaults(x) == square("PA1", 1000.0, 0.5)
    assert with_defaults({**x, "freq_rel": 0.1})["freq_rel"] == 0.1
    assert with_defaults({"kind": "square", "pin": "PA1"}) == {"kind": "square", "pin": "PA1"}   # freq_hz needed
    assert with_defaults({"kind": "nothing"}) == {"kind": "nothing"}


@pytest.fixture(scope="module")
def demo(tmp_path_factory):
    out = tmp_path_factory.mktemp("run1")
    demo_run.main(out)
    return out


def test_one_capture_against_checks(demo, tmp_path):
    cap = demo / "c0003.wireskein"                # duty=192 written with a duty of 0.7 (demo_run's injected fault)
    checks = [{"kind": "square", "pin": "PA1", "freq_hz": 1003.5, "duty": 0.7}, {"kind": "only_moving",
                                                                                "pins": ["PA1"]}]
    out, _, code = run("verify", cap, "--checks", json.dumps(checks), "--junit", tmp_path / "j.xml")
    assert code == 0 and out.splitlines()[-1] == "2 ok, 0 ng, 0 unchecked, 0 measured (1 segments, 1 captures)"
    assert out.splitlines()[0].startswith(f"OK  c0003  square  {cap}  ")
    assert '<testsuite name="wireskein verify c0003.wireskein"' in (tmp_path / "j.xml").read_text()
    (tmp_path / "c.json").write_text(json.dumps({"checks": [{**checks[0], "duty": 0.75}]}))
    out, _, code = run("verify", cap, "--checks", f"@{tmp_path / 'c.json'}", "--quiet")
    assert code == 1 and out.splitlines()[0].startswith(f"NG  c0003  square  {cap}  duty 0.6999 vs 0.7500")
    out, _, code = run("verify", demo, "--quiet", "--junit", tmp_path / "r.xml", "--suite", "nightly")
    assert code == 1 and len(out.splitlines()) == 5 and not out.startswith("OK")
    assert '<testsuite name="nightly"' in (tmp_path / "r.xml").read_text()
