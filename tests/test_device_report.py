"""A device report (docs/device-report.md): made in both command lines of an instrument that falls silent, read and
replayed by tools/device_report.py to the same failure."""

import importlib.util
import json
import os
import socket
import subprocess
import sys
import threading
import zipfile
from pathlib import Path

import pytest

from wireskein import _rust

ROOT = Path(__file__).parents[1]
RS = Path(os.environ.get("WIRESKEIN_RS") or ROOT / "target" / "debug" / "wireskein-rs")
pytestmark = pytest.mark.skipif(not _rust.built(), reason="reports are the Rust core's")

_spec = importlib.util.spec_from_file_location("device_report", ROOT / "tools" / "device_report.py")
tool = importlib.util.module_from_spec(_spec)
sys.modules["device_report"] = tool
_spec.loader.exec_module(tool)

SERIAL = "DHO9S260100123"


@pytest.fixture(params=["python", "rust"])
def which(request):
    if request.param == "rust" and not RS.exists():
        pytest.skip("no wireskein-rs built")
    return request.param


def _run(which: str, *args, reports="off") -> subprocess.CompletedProcess:
    cmd = [str(RS)] if which == "rust" else [sys.executable, "-m", "wireskein"]
    return subprocess.run([*cmd, "capture", *map(str, args)], capture_output=True, text=True, timeout=60,
                          stdin=subprocess.DEVNULL, env={**os.environ, "WIRESKEIN_REPORTS": str(reports)})


@pytest.fixture
def scope():
    """An instrument of a maker WireSkein does not know: it says who it is, and nothing else. -> its port"""
    s = socket.create_server(("127.0.0.1", 0))

    def serve():
        while True:
            try:
                c, _ = s.accept()
            except OSError:
                return
            with c:
                got = b""
                while b := c.recv(4096):
                    got += b
                    while b"\n" in got:
                        line, got = got.split(b"\n", 1)
                        if line == b"*IDN?":
                            c.sendall(f"NOBODY,X100,{SERIAL},1.0\n".encode())
    threading.Thread(target=serve, daemon=True).start()
    yield s.getsockname()[1]
    s.close()


def _args(port: int, out: Path) -> list:
    return ["--source", f"scope:127.0.0.1:{port}", "--analog", "V=A1", "--rate", "1M", "--samples", "1000", "-o", out]


def test_a_report_is_made_and_replayed(which, scope, tmp_path):
    zipped = tmp_path / "r.zip"
    r = _run(which, *_args(scope, tmp_path / "x.wireskein"), "--report", zipped)
    assert r.returncode == 1 and f"report: {zipped}" in r.stderr, r.stderr
    said = r.stderr.splitlines()
    assert SERIAL in said[0] and said[1].startswith("report: ")              # (the error itself first)
    assert not (tmp_path / "r.zip.txt").exists()

    doc, talk = tool.load(zipped)
    assert doc["failure"]["kind"] == "unknown" and "NOBODY" in doc["failure"]["text"]
    with zipfile.ZipFile(zipped) as z:
        whole = b"".join(z.read(n) for n in z.namelist())
    assert SERIAL.encode() not in whole
    assert str(Path.home()).encode() not in whole
    asked = [e["data"] for e in talk if e["way"] == ">"]
    assert asked[0] == b"*IDN?\n"

    there = threading.Event()
    port = []
    threading.Thread(target=lambda: tool.replay(zipped, once=True, ready=lambda p: (port.append(p), there.set())),
                     daemon=True).start()
    assert there.wait(10)
    again = _run(which, *_args(port[0], tmp_path / "y.wireskein"))
    assert again.returncode == 1 and "NOBODY,X100," in again.stderr and "not known" in again.stderr
    assert "report:" not in again.stderr


def test_one_is_kept_by_itself_when_a_device_fails(which, scope, tmp_path):
    kept = tmp_path / "reports"
    for _ in range(2):
        r = _run(which, *_args(scope, tmp_path / "x.wireskein"), reports=kept)
        assert r.returncode == 1 and "kept in" in r.stderr, r.stderr
    files = sorted(kept.iterdir())
    assert len(files) == 2 and all(f.name.startswith("wireskein-report-") for f in files)
    doc, _ = tool.load(files[0])
    assert doc["command"][0] == "capture" and not doc["every_byte"]
    # one that cannot be, and one of the demo device: no fault of a device's
    r = _run(which, "--source", "demo:counter", "--channels", "D99", "--rate", "1M", "--samples", "10",
             "-o", tmp_path / "d.wireskein", reports=kept)
    assert r.returncode == 1 and "report:" not in r.stderr
    assert sorted(kept.iterdir()) == files


def test_a_report_of_what_went_well(which, tmp_path):
    zipped = tmp_path / "ok.zip"
    r = _run(which, "--source", "demo:counter", "--samples", "100", "-o", tmp_path / "d.wireskein", "--report", zipped)
    assert r.returncode == 0, r.stderr
    doc, talk = tool.load(zipped)
    assert doc["failure"] is None and any("captured: 1 parts" in e.get("text", "") for e in talk)


def _report(path: Path, talk: list[dict]) -> Path:
    with zipfile.ZipFile(path, "w") as z:
        z.writestr("report.json", json.dumps({"format": tool.FORMAT, "command": [], "by": "t"}))
        z.writestr("report.txt", "x\n")
        z.writestr("talk.jsonl", "\n".join(map(json.dumps, talk)))
    return path


def test_the_answers_come_in_the_order_they_came(tmp_path):
    e = {"t": 0.0, "of": "scope"}
    _, talk = tool.load(_report(tmp_path / "r.zip", [
        {**e, "way": ">", "text": "T?\n", "bytes": 3, "again": 2},
        {**e, "way": "<", "text": "WAIT\n", "bytes": 5, "again": 2},
        {**e, "way": ">", "text": "T?\n", "bytes": 3}, {**e, "way": "<", "text": "STOP\n", "bytes": 5},
        {**e, "way": ">", "text": "D?\n", "bytes": 3}, {**e, "way": "<", "hex": "00ff", "bytes": 6}]))
    d = tool.Device(talk, "scope")
    got = [d.answer(b"T?\n").answers[0][1] for _ in range(5)]
    assert got == [b"WAIT\n"] * 3 + [b"STOP\n"] * 2                         # (asked more often: as it was last)
    a, b = socket.socketpair()
    with a, b:
        threading.Thread(target=d.serve, args=(b,), daemon=True).start()
        a.sendall(b"D?\n")
        a.settimeout(10)
        came = b""
        while len(came) < 6:
            came += a.recv(100)
    assert came == b"\x00\xff\0\0\0\0"                                      # (what was cut: zeros)
    assert d.answer(b"X?\n") is None and d.asked[-1] == (b"X?\n", False)
