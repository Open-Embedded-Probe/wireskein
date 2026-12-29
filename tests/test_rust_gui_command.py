"""`wireskein-rs gui` starts the desktop app beside it with the arguments as given: tried with a script in its place, never
the app itself (the command copied to a directory of its own, so that none built beside it is found)."""
import os
import shutil
import subprocess
import sys

import pytest

from test_rust_cli import _binary

pytestmark = pytest.mark.skipif(sys.platform == "win32" or not _binary(), reason="a shell script; wireskein-rs built")


@pytest.fixture
def rs(tmp_path):
    there = tmp_path / "bin"
    there.mkdir()
    return shutil.copy2(_binary(), there / "wireskein-rs")


def _run(rs, *args, path=""):
    return subprocess.run([str(rs), "gui", *args], capture_output=True, text=True, timeout=30,
                          env={**os.environ, "PATH": path})


def _app(where, code):
    where.mkdir(exist_ok=True)
    p = where / "wireskein-gui"
    p.write_text(f'#!/bin/sh\necho "{where.name}: $# $1 $2"\nexit {code}\n', encoding="utf-8")
    p.chmod(0o755)


def test_the_app_is_started_with_the_arguments_and_its_exit_code_given(rs, tmp_path):
    _app(tmp_path / "elsewhere", 0)
    r = _run(rs, "a b.wireskein", "--dark", path=str(tmp_path / "elsewhere"))
    assert (r.returncode, r.stdout) == (0, "elsewhere: 2 a b.wireskein --dark\n")
    # the one beside the command before the one on PATH
    _app(tmp_path / "bin", 3)
    r = _run(rs, "x.sr", path=str(tmp_path / "elsewhere"))
    assert (r.returncode, r.stdout) == (3, "bin: 1 x.sr \n")


def test_no_app_is_told(rs):
    r = _run(rs, "x.sr", path="/nonexistent")
    assert r.returncode == 1 and "no desktop app" in r.stderr and "Traceback" not in r.stderr


def test_its_help_is_the_command_s_own(rs):
    r = _run(rs, "--help")
    assert r.returncode == 0 and r.stdout.startswith("usage: wireskein-rs gui [FILE") and "--port" not in r.stdout
