"""The commands docs/guide-advanced.md shows, run in its order in one directory, answer as it says they do (figures of
time, speed and size apart), the test guide's first run too; and each page in Japanese shows the same code."""

import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[1]
GUIDE = ROOT / "docs" / "guide-advanced.md"
# what needs a network, a board, or a file the guide leaves to the reader
NOT_RUN = ("pip install", "make flash", "long.wireskein", "good.wireskein", "@hints.json", "corpus/", "sim.vcd",
           "wireskein measure")


def _blocks(path: Path) -> list[tuple[str, str]]:
    return re.findall(r"^```(\w*)\n(.*?)^```$", path.read_text(encoding="utf-8"), re.S | re.M)


def _plain(line: str) -> str:
    """A line of output without what differs from one run, or one machine, to the next."""
    line = re.sub(r"[\d.]+ (KB/s|KB|bytes)", r"N \1", line.rstrip())
    line = re.sub(r"(opened in|over|in) [\d.]+ s", r"\1 N s", line)
    return re.sub(r"\d+ samples evaluated \(\d+ matches\)|\d+ frames over", "N", line)


def _code(block: str) -> list[str]:
    return [re.sub(r"(^|\s)(#|//).*", "", ln).rstrip() for ln in block.splitlines() if not ln.lstrip().startswith("#")]


@pytest.fixture(scope="module")
def shell(tmp_path_factory):
    d = tmp_path_factory.mktemp("guide")
    b = d / "bin"
    b.mkdir()
    for name, args in (("wireskein", "-m wireskein"), ("python", ""), ("wireskein-rs", "-m wireskein")):
        rs = os.environ.get("WIRESKEIN_RS")
        run = f'"{rs}"' if rs and name == "wireskein-rs" else f'"{sys.executable}" {args}'
        (b / name).write_text(f'#!/bin/sh\nexec {run} "$@"\n')
        (b / name).chmod(0o755)
    env = {**os.environ, "PATH": f"{b}{os.pathsep}{os.environ['PATH']}", "LC_ALL": "C.UTF-8",
           "PYTHONPATH": str(ROOT / "src")}

    def run(cmd: str) -> str:
        return subprocess.run(["bash", "-c", cmd], cwd=d, env=env, stdin=subprocess.DEVNULL, text=True,
                              stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=120).stdout

    run.dir = d
    return run


@pytest.mark.skipif(os.environ.get("WIRESKEIN_RUST") == "none", reason="the Rust engine's words")
@pytest.mark.skipif(not (shutil.which("jq") and shutil.which("bash")), reason="needs bash and jq")
def test_the_guide_s_commands_answer_as_it_says(shell):
    blocks = _blocks(GUIDE)
    python = [c for lang, c in blocks if lang == "python"]
    (shell.dir / "spec.json").write_text(next(c for lang, c in blocks if lang == "json" and c.startswith('{"buses"')))
    # the run the guide verifies is recorded by the Python it shows further on
    (shell.dir / "record.py").write_text(python[0] + "\n" + python[1])
    said = [re.sub(r"  +\(one line.*", "", ln[2:]) for ln in python[1].splitlines() if ln.startswith("# ")]
    assert shell("python record.py").splitlines()[1:] == said
    checked, wrong = 0, []
    for (lang, cmd), (then, out) in zip(blocks, [*blocks[1:], ("", "")]):
        if not cmd.startswith("$ ") and lang != "sh" or any(x in cmd for x in NOT_RUN):
            continue
        if re.search(r"^\$ ", cmd, re.M):                 # each command with what it answers, up to an empty line
            for one in re.findall(r"^\$ (.*?)(?=^\$ |^# |\Z)", cmd, re.S | re.M):
                lines = one.rstrip().splitlines()
                n = next(k for k, ln in enumerate(lines) if not ln.endswith("\\")) + 1
                got = [_plain(x) for x in shell("\n".join(lines[:n])).splitlines()]
                want = [_plain(x) for x in lines[n:]]
                if got != want:
                    wrong.append(("\n".join(lines[:n]), want, got))
                checked += 1
            continue
        got = [_plain(x) for x in shell(cmd).splitlines()]
        if then == "text" and not out.startswith("$ "):
            want = [_plain(x) for x in out.splitlines()]          # (what the last of the commands says)
            if "..." in want:                                     # (lines left out)
                k = want.index("...")
                got = [*got[:k], "...", *got[len(got) - len(want) + k + 1:]]
            if got[-len(want):] != want:
                wrong.append((cmd, want, got))
            checked += 1
    assert not wrong, "\n\n".join("\n".join([cmd, "-- the guide:", *want, "-- now:", *got]) for cmd, want, got in wrong)
    assert checked >= 15


@pytest.mark.skipif(os.environ.get("WIRESKEIN_RUST") == "none", reason="the Rust engine's words")
@pytest.mark.skipif(not shutil.which("bash"), reason="needs bash")
def test_the_test_guide_s_first_run(shell):
    """docs/capture-test-guide.md §2.1: "runs as it stands", and what verify says of it."""
    blocks = _blocks(GUIDE.with_name("capture-test-guide.md"))
    (shell.dir / "first.py").write_text(next(c for lang, c in blocks if lang == "python"))
    assert "Traceback" not in shell("python first.py")
    cmd, *want = next(c for lang, c in blocks if lang == "console").splitlines()
    assert shell(cmd.removeprefix("$ ")).splitlines() == want


PAIRS = [p for p in [*sorted((ROOT / "docs").glob("*.md")), ROOT / "README.md", ROOT / "CONTRIBUTING.md"]
         if p.with_suffix(".ja.md").exists()]


@pytest.mark.parametrize("page", PAIRS, ids=lambda p: p.stem)
def test_the_japanese_page_shows_the_same_code(page):
    en, ja = _blocks(page), _blocks(page.with_suffix(".ja.md"))
    assert [lang for lang, _ in en] == [lang for lang, _ in ja]
    for (lang, a), (_, b) in zip(en, ja):
        if lang not in ("", "text") or page == GUIDE and lang:      # (a drawing in words is another in each)
            # (what is said in words, a note or a docstring, is translated)
            both = [(x, y) for x, y in zip(_code(a), _code(b), strict=True) if y.isascii()]
            assert [x for x, _ in both] == [y for _, y in both]
