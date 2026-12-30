"""Meters (`meter:`) and readings of another program (`readings:`) recorded, in both command lines, against stand-ins:
a load that sends its readings by itself, a display's segments, lines of JSON over TCP and by standard input."""

import json
import math
import os
import socket
import subprocess
import sys
import threading
import time
from pathlib import Path

import pytest

from wireskein import _fileformat as fileformat
from wireskein import _rust

RS = Path(os.environ.get("WIRESKEIN_RS") or Path(__file__).parents[1] / "target" / "debug" / "wireskein-rs")
pytestmark = pytest.mark.skipif(not _rust.built(), reason="meters are the Rust core's")


def _run(which: str, *args, **kw) -> subprocess.CompletedProcess:
    cmd = [str(RS)] if which == "rust" else [sys.executable, "-m", "wireskein"]
    kw = kw or {"stdin": subprocess.DEVNULL}
    return subprocess.run([*cmd, "capture", *map(str, args)], capture_output=True, text=True, timeout=60, **kw)


@pytest.fixture(params=["python", "rust"])
def which(request):
    if request.param == "rust" and not RS.exists():
        pytest.skip("no wireskein-rs built")
    return request.param


@pytest.fixture
def sender():
    """sender(lines, every_s, first=b"") -> "tcp:HOST:PORT", each sent `first`, then the lines, over again."""
    servers = []

    def start(lines, every_s, first=b""):
        s = socket.create_server(("127.0.0.1", 0))
        servers.append(s)

        def serve():
            while True:
                try:
                    c, _ = s.accept()
                except OSError:
                    return
                try:
                    c.sendall(first)
                    k = 0
                    while True:
                        c.sendall(lines[k % len(lines)])
                        k += 1
                        time.sleep(every_s)
                except OSError:
                    c.close()
        threading.Thread(target=serve, daemon=True).start()
        return f"tcp:127.0.0.1:{s.getsockname()[1]}"
    yield start
    for s in servers:
        s.close()


def _lines(path: Path) -> dict:
    """{name: (unit, its values that are there)}"""
    return {a.name: (a.unit, [v for v in a.volts() if not math.isnan(v)])
            for a in fileformat.read(path)[1] if hasattr(a, "volts")}


def test_a_load_that_sends_by_itself(which, sender, tmp_path):
    at = sender([b"11.90V,0.11A,0.004Ah,00:02\r"], 0.05)
    out = tmp_path / "load.wireskein"
    r = _run(which, "--source", f"meter:xy-fz25@{at}", "--samples", "40", "-o", out)
    assert r.returncode == 0, r.stderr
    assert "--analog Voltage,Current,Charge --rate 100" in r.stderr        # (not told which: all of them)
    got = _lines(out)
    assert {k: v[0] for k, v in got.items()} == {"Voltage": "V", "Current": "A", "Charge": "Ah"}
    assert got["Voltage"][1] and all(abs(v - 11.9) < 1e-5 for v in got["Voltage"][1])
    assert "start_unix_ns" in fileformat.read_header(out)["parts"][0]["meta"]


def test_a_definition_of_ones_own(which, sender, tmp_path):
    mine = tmp_path / "mine.toml"
    mine.write_text('format = "wireskein-meter/1"\ntitle = "Mine"\nevery_ms = 50\nlines = [["Temp", "°C"]]\n'
                    '[link]\nbaud = 9600\n[text]\nend = "\\n"\nread = ["T={Temp}"]\n', encoding="utf-8")
    at = sender([b"T=21.5\r\n"], 0.05)
    out = tmp_path / "t.wireskein"
    room = ("--analog", "Room=Temp", "--rate", "20", "--samples", "10")
    r = _run(which, "--source", f"meter:{mine}@{at}", *room, "-o", out)
    assert r.returncode == 0, r.stderr
    assert _lines(out)["Room"][0] == "°C" and set(_lines(out)["Room"][1]) == {21.5}
    mine.write_text(mine.read_text(encoding="utf-8").replace("{Temp}", "{Tmp}"), encoding="utf-8")
    r = _run(which, "--source", f"meter:{mine}@{at}", "--samples", "10", "-o", out)
    assert r.returncode == 1 and "Tmp: not one of its lines" in r.stderr


SAYS = {"format": "wireskein-readings/1", "title": "Mine", "every_ms": 50, "lines": {"Voltage": "V", "Light": "lx"}}


def test_readings_of_another_program(which, sender, tmp_path):
    first = json.dumps(SAYS).encode() + b"\n"
    at = sender([b'{"Voltage": 3.25, "Light": 100}\n', b'{"Light": null}\n'], 0.03, first)
    out = tmp_path / "r.wireskein"
    r = _run(which, "--source", f"readings:{at}", "--mode", "stream", "--rate", "100", "--duration", "0.4", "-o", out)
    assert r.returncode == 0, r.stderr
    got = _lines(out)
    assert got["Voltage"][0] == "V" and set(got["Voltage"][1]) == {3.25}
    assert got["Light"][0] == "lx" and set(got["Light"][1]) == {100.0}


def test_readings_by_standard_input(which, tmp_path):
    readings = [{"t": 5.0 + k / 10, "Voltage": k + 1} for k in range(3)]
    text = "\n".join(map(json.dumps, [SAYS, *readings]))
    out = tmp_path / "p.wireskein"
    r = _run(which, "--source", "readings:-", "--samples", "1000", "-o", out, input=text + "\n")
    assert r.returncode == 0, r.stderr
    v = _lines(out)["Voltage"][1]
    assert [v.count(x) for x in (1.0, 2.0)] == [10, 10] and v[-1] == 3.0      # (their own times, not when they came)
    r = _run(which, "--source", "readings:-", "--samples", "10", "-o", out, input="hello\n")
    assert r.returncode == 1 and "not JSON" in r.stderr
