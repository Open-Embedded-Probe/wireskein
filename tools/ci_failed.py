"""What failed in a CI step, from its output, as GitHub's annotations: shown beside the run and read without its log.

    python tools/ci_failed.py LOG

A failed Rust test's own words, a test program that crashed with the last it said, a compiler's or a lint's error, a file
rustfmt would write otherwise, pytest's line of each failed test; ten at most (GitHub keeps ten a step). None of these:
the output's last lines."""

import re
import sys
from pathlib import Path

MOST = 10
LAST = 15           # lines of the output's end, where nothing in it is known


def failures(text: str) -> list[tuple[str, str]]:
    """(what, its words) of each failure in a step's output."""
    out = []
    # cargo test: "---- NAME stdout ----", what it said, up to the next one or the list of failures
    for m in re.finditer(r"^---- (.+?) stdout ----\n(.*?)(?=^---- |^failures:$|\Z)", text, re.M | re.S):
        said = [x for x in m[2].strip().splitlines() if not x.startswith("note: run with")]
        # (where it panicked, whatever it printed before)
        at = next((i for i, x in enumerate(said) if " panicked at " in x), 0)
        out.append((m[1], "\n".join(said[at:])))
    # a test program ended by a signal, not by a test that failed: the last lines before cargo says so
    for m in re.finditer(r"process didn't exit successfully: .*\((?!exit status: 101\)).*\)", text):
        out.append(("crashed", "\n".join([m[0], *text[:m.start()].strip().splitlines()[-LAST:]])))
    # rustc and clippy: "error: ..." with its place, up to an empty line or the next one
    for m in re.finditer(r"^error(?:\[\w+\])?: .*?(?=\n\n|\nerror|\Z)", text, re.M | re.S):
        if not re.match(r"error: (could not compile|test failed|\d+ targets? failed|process didn't exit)", m[0]):
            out.append(("compiler", m[0]))
    out += [("rustfmt", m[1]) for m in re.finditer(r"^Diff in (\S+)", text, re.M)]
    out += [("pytest", m[0]) for m in re.finditer(r"^(?:FAILED|ERROR) \S+.*$", text, re.M)]
    return out


def annotation(what: str, said: str) -> str:
    said = said[:1500]
    for a, b in ("%", "%25"), ("\r", ""), ("\n", "%0A"):
        said = said.replace(a, b)
    return f"::error title={what}::{said}"


if __name__ == "__main__":
    log = Path(sys.argv[1])
    # (none: it failed before anything was run)
    text = log.read_text(encoding="utf-8", errors="replace") if log.exists() else ""
    text = re.sub(r"\x1b\[[0-9;]*m", "", text)
    found = failures(text)
    if not found and text.strip():
        found = [("the output's end", "\n".join(text.strip().splitlines()[-LAST:]))]
    for what, said in found[:MOST - (len(found) > MOST)]:
        print(annotation(what, said))
    if len(found) > MOST:
        print(annotation("more", f"{len(found) - MOST + 1} more failed: see the log"))
