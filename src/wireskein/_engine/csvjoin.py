"""Tables saved at one time, a file a channel (an oscilloscope's `F0001CH1.CSV` and `F0001CH2.CSV`), as one CSV of all
their lines: apart, a bus on two of them cannot be read. The CSV is ours (`time_s,tick,...`), so whatever reads a
recording reads it. The Rust wireskein-io's `joined` makes the same."""

from __future__ import annotations

import re

from . import csvtable
from .csvio import _field


def _stem(name: str) -> str:
    n = re.split(r"[/\\]", name)[-1]
    return n.rpartition(".")[0] if "." in n else n


def _inside(a: str, b: str) -> bool:
    """Whether a cut between two characters would part a word or a number."""
    def digit(c):
        return c.isascii() and c.isdigit()
    return a.isalpha() and b.isalpha() or digit(a) and digit(b)


def _common(names: list[str]) -> int:
    """How many characters all the names begin with, no word or number cut in two."""
    n = 0
    while all(len(x) > n and x[n] == names[0][n] for x in names):
        n += 1
    while n > 0 and any(len(x) > n and _inside(x[n - 1], x[n]) for x in names):
        n -= 1
    return n


def tails(names: list[str]) -> tuple[str, list[str]]:
    """What the files' names have in common before what tells them apart, and that of each ("F0001CH", ["1", "2"])."""
    every = [_stem(n) for n in names]
    n = _common(every)
    back = [x[n:][::-1] for x in every]
    m = _common(back)
    return every[0][:n], [x[m:][::-1] for x in back]


def _trimmed(s: str) -> str:
    while s and not s[0].isalnum():
        s = s[1:]
    while s and not s[-1].isalnum():
        s = s[:-1]
    return s


def joined(files: list[tuple[str, str]], sure: bool) -> tuple[str, str]:
    """The files' lines in one CSV (each file: its name and text): that CSV's name and text. `sure`: they were named to
    be joined, so lines of one name are told apart by their files; else only files that say they are a channel each are
    joined (their lines have names of their own, or the files' names end in CH1, CH2, ...): two captures of one channel
    are as long as each other too."""
    found = []
    for name, text in files:
        text = text.removeprefix("\ufeff")
        r = None
        if not text.startswith(("time_s,tick", "Time [s],", "Trigger [s],", ";")):
            try:
                r = csvtable.read(text)
            except ValueError as e:
                raise ValueError(f"{name}: {e}") from None
        if r is None:
            raise ValueError(f"{name}: no table of numbers with their times first: only those are joined")
        found.append(r)
    if len(found) < 2:
        raise ValueError("one file: nothing to join")
    _, _, _, ticks, hz, _, start = found[0]
    for r, (name, _) in zip(found[1:], files[1:]):
        if r[4] != hz or r[3] != ticks or abs(r[6] - start) > hz.denominator / hz.numerator:
            raise ValueError(f"{name}: its times are not those of {files[0][0]}")
    before, each = tails([n for n, _ in files])
    numbered = all(t and t.isascii() and t.isdigit() for t in each)
    channels = numbered and before.lower().endswith("ch")
    names = [list(r[0]) for r in found]
    seen = [n for own in names for n in own]
    if len(set(seen)) < len(seen):
        if not sure and not channels:
            raise ValueError(f"{files[0][0]}: a line of one name in two files")
        for k, (own, tail) in enumerate(zip(names, each)):
            by = f"CH{tail}" if numbered else _trimmed(tail) if tail else _stem(files[k][0])
            names[k] = [by] if len(own) == 1 else [f"{by} {n}" for n in own]
    cols = [c for r in found for c in r[2]]
    heads = ["time_s", "tick"]
    for r, own in zip(found, names):
        for name, unit, col in zip(own, r[1], r[2]):
            heads.append(_field(name if all(x in ("0", "1") for x in col) else f"{name} ({unit})"))
    rows = (",".join([repr(float(t) * hz.denominator / hz.numerator), str(t), *(c[i] for c in cols)])
            for i, t in enumerate(ticks))
    shot = before[:-2] if channels else before
    while shot and not shot[-1].isalnum():
        shot = shot[:-1]
    return f"{shot or _stem(files[0][0])}.csv", "\n".join([",".join(heads), *rows]) + "\n"


def read_joined(paths: list) -> object:
    """The capture of files named to be joined."""
    from .. import _fileformat as fileformat
    from .csvio import _read
    from .fileio import sound
    if any(fileformat.sniff(p) in ("isf", "trc", "saleae", "bin") for p in paths):
        from .._rust import core                       # (waves of an oscilloscope's own files, or Logic 2's)
        try:
            text = core().joined([str(p) for p in paths], [p.read_bytes() for p in paths], True)[1]
        except ValueError as e:
            raise ValueError(str(e)) from None
        return sound(_read(text), paths[0])
    texts = []
    for p in paths:
        with fileformat.readable(p):
            texts.append((str(p), p.read_bytes().decode("utf-8", "replace")))
    return sound(_read(joined(texts, True)[1]), paths[0])
