"""Several devices taken at the same time (`capture ... --and ...`), each into its own recording, and one recording laid
onto another by the computer's clock or by hand (`align --clock / --offset / --move`), in both command lines."""

import json
import os
import subprocess
import sys
from pathlib import Path

import pytest

from wireskein import _rust, align
from wireskein import _fileformat as fileformat

RS = Path(os.environ.get("WIRESKEIN_RS") or Path(__file__).parents[1] / "target" / "debug" / "wireskein-rs")
needs_core = pytest.mark.skipif(not _rust.built(), reason="devices taken together are the Rust core's")


def _run(which: str, *args, **env) -> subprocess.CompletedProcess:
    cmd = [str(RS)] if which == "rust" else [sys.executable, "-m", "wireskein"]
    return subprocess.run([*cmd, *map(str, args)], capture_output=True, text=True, timeout=60,
                          env={**os.environ, **env})


@pytest.fixture(params=["python", "rust"])
def which(request):
    if request.param == "rust" and not RS.exists():
        pytest.skip("no wireskein-rs built")
    return request.param


@needs_core
def test_two_devices_at_once(which, tmp_path):
    a = tmp_path / "run.wireskein"
    r = _run(which, "capture", "--source", "demo:counter?type=memory", "--channels", "A=D3", "--rate", "100k",
             "--samples", "20k", "-o", a,
             "--and", "--source", "demo:counter", "--channels", "B=D3", "--rate", "50k", "--mode", "stream", "--note", "2")
    assert r.returncode == 0, r.stderr
    b = tmp_path / "run.demo.wireskein"                     # (named by its kind beside the first)
    entry = align.load(b)["files"]["run.wireskein"]
    assert entry["capture_id"] == fileformat.read_header(a)["id"]
    assert entry["method"] == "clock" and entry["scale"] == 2.0 and entry["uncertainty_us"] > 0
    assert abs(entry["offset_us"]) < 500_000                # (started together, on a computer that may be busy)
    assert "onto run.wireskein: tick 0 at" in r.stdout
    assert fileformat.read_header(b)["parts"][0]["ticks"] >= 5_000      # a stream of no length: while the other ran


@needs_core
def test_what_cannot_be_taken_together(which, tmp_path):
    one = ["--source", "demo:counter", "--channels", "D3", "--rate", "100k"]
    out = ["-o", tmp_path / "a.wireskein"]
    stream = ["--mode", "stream"]
    # none of them ends; one that does not open; an option of one device only; the same file twice
    r = _run(which, "capture", *one, *stream, *out, "--and", *one, *stream)
    assert r.returncode == 1 and "none of them ends by itself" in r.stderr
    r = _run(which, "capture", *one, "--samples", "100", *out, "--and", "--source", "demo:nothing", *one[2:], *stream)
    assert r.returncode == 1 and "demo:nothing" in r.stderr
    r = _run(which, "capture", *one, "--samples", "100", *out, "--and", "--list")
    assert r.returncode == 2 and "not with --and" in r.stderr
    r = _run(which, "capture", *one, "--samples", "100", *out, "--and", *one, "--samples", "100", *out)
    assert r.returncode == 1 and "the output of two of them" in r.stderr
    assert not list(tmp_path.iterdir())


def _taken_at(path: Path, rate: int, unix_ns: int | None, off: int | None = None) -> Path:
    meta = {} if unix_ns is None else {"start_unix_ns": unix_ns}
    if off is not None:
        meta["start_unix_uncertainty_ns"] = off
    fileformat.write(path, rate, [fileformat.Channel("D0", bytes(13), 100)], **meta)
    return path


def test_laid_by_the_clock_and_by_hand(which, tmp_path):
    a = _taken_at(tmp_path / "a.wireskein", 1_000_000, 1_700_000_000_000_000_000, 5_000)
    b = _taken_at(tmp_path / "b.wireskein", 100_000, 1_700_000_000_002_500_000, 1_000)
    none = _taken_at(tmp_path / "c.wireskein", 100_000, None)

    def laid(*how, of=b):
        r = _run(which, "align", of, "--to", a, *how, "--save", WIRESKEIN_RUST="none")
        assert r.returncode == 0, r.stderr
        return align.load(of)["files"]["a.wireskein"], r.stdout.splitlines()[0]

    e, said = laid("--clock")
    assert (e["offset_ticks"], e["scale"], e["method"]) == (2500.0, 10.0, "clock")
    assert said == f"{b} onto a.wireskein: tick 0 at +2500.000 us, by this computer's clock, to +-6.000 us"
    e, said = laid("--move", "-300us")
    assert (e["offset_ticks"], e["scale"], e["method"]) == (pytest.approx(2200.0), 10.0, "manual")
    assert said.endswith("tick 0 at +2200.000 us, by hand")
    assert laid("--offset", "1.5ms")[0]["offset_ticks"] == pytest.approx(1500.0)
    assert laid("--move", "1ms", of=none)[0]["offset_ticks"] == pytest.approx(1000.0)      # (from both starts together)
    r = _run(which, "align", none, "--to", a, "--clock")
    assert r.returncode == 1 and "when it was taken is not in it" in r.stderr
    for bad in (["--clock", "--move", "1ms"], ["--clock", "--via", "D0"]):
        assert _run(which, "align", b, "--to", a, *bad).returncode == 2
    assert _run(which, "align", b, "--clock").returncode == 2


@needs_core
def test_from_python(tmp_path):
    from wireskein import sources
    a, b = tmp_path / "a.wireskein", tmp_path / "b.wireskein"
    one = sources.Request([("A", "D3")], rate_hz=100_000, samples=20_000)
    rest = sources.Request([("B", "D3")], 50_000, 0, mode="stream", duration_s=sources.UNTIL_THE_OTHERS)
    assert sources.capture_together([("demo:counter?type=memory", one, a), ("demo:counter", rest, b)]) == [a, b]
    assert align.load(b)["files"]["a.wireskein"]["method"] == "clock"
    assert fileformat.read_header(a)["parts"][0]["ticks"] == 20_000
    a.unlink()
    with pytest.raises(ValueError):                      # one that does not open: nothing is taken
        sources.capture_together([("demo:counter", one, a), ("demo:nothing", one, b)])
    assert not a.exists()


def test_a_probes_start_on_the_computers_clock():
    clock = {"rate_ppm": 1000, "before": {"unix_ns": 1_700_000_000_000_000_000, "uptime_ns": 5_000_000, "uncertainty_ns": 70},
             "after": {"unix_ns": 1_700_000_009_000_000_000, "uptime_ns": 9_005_000_000}}
    got = align.start_unix({"probe": {"clock": clock}}, {"start_ns": 8_000_000, "start_uncertainty_ns": 30})
    assert got == (1_700_000_000_000_000_000 + 2_997_003, 100)
    assert align.start_unix({}, {"start_ns": 8}) is None
    assert json.dumps(got)
