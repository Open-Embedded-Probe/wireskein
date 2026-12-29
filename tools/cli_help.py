"""wireskein-rs's help, from the parser of Python's command line (the two take the same arguments): each command's
options with what they mean, in crates/wireskein-cli/src/help.txt. Run after changing an option or its help
(tests/test_cli_help.py says when the file is behind): python tools/cli_help.py"""
from __future__ import annotations

import argparse
import textwrap
from pathlib import Path

OUT = Path(__file__).resolve().parents[1] / "crates/wireskein-cli/src/help.txt"
PYTHONS = ("gui",)                   # not in the Rust command line
WIDTH, LEFT = 100, 26


def _names(a: argparse.Action) -> str:
    """An argument as it is written: "-o, --output OUTPUT", "--window FROM TO", "CAPTURE"."""
    if isinstance(a.metavar, tuple):
        value = " ".join(a.metavar)
    elif a.choices:
        value = "{" + ",".join(map(str, a.choices)) + "}"
    else:
        value = a.metavar or a.dest.upper()
        value = " ".join([value] * a.nargs) if isinstance(a.nargs, int) and a.nargs else value
    many = {"*": f"[{value} ...]", "+": f"{value} [{value} ...]", "?": f"[{value}]"}
    value = "" if a.nargs == 0 else many.get(a.nargs, value)
    return f"{', '.join(a.option_strings)} {value}".strip()


def _row(left: str, what: str, wide: int = LEFT) -> str:
    lines = textwrap.wrap(what, WIDTH - wide, break_on_hyphens=False, break_long_words=False) or [""]
    head = f"  {left}"
    if len(head) > wide - 2:
        return "\n".join([head, *(" " * wide + x for x in lines if x)])
    return "\n".join([head.ljust(wide) + lines[0], *(" " * wide + x for x in lines[1:])]).rstrip()


def _what(p: argparse.ArgumentParser, a: argparse.Action) -> str:
    text = (a.help or "") % {**vars(a), "prog": "{PROG}"} if a.help else ""
    return text.replace("wireskein-rs ", "wireskein ")


def text() -> str:
    from wireskein.cli import _parser
    _, sub = _parser()
    whats = {c.dest: c.help or "" for c in sub._choices_actions}
    commands = [c for c in sub.choices if c not in PYTHONS]
    out = ["%% ", *(_row(c, whats[c], 13) for c in commands), ""]
    for c in commands:
        p = sub.choices[c]
        acts = [a for a in p._actions if a.help != argparse.SUPPRESS and not isinstance(a, argparse._HelpAction)]
        files, options = [a for a in acts if not a.option_strings], [a for a in acts if a.option_strings]
        usage = " ".join(["{PROG}", c, *(_names(a) for a in files),
                          *(f"{a.option_strings[0]} {_names(a).split()[-1]}" for a in options if a.required), "[options]"])
        out += [f"%% {c}", f"usage: {usage}", "", *textwrap.wrap(whats[c], WIDTH, break_on_hyphens=False), ""]
        if any(a.help for a in files):
            out += [*(_row(_names(a), _what(p, a)) for a in files), ""]
        out += ["options:", *(_row(_names(a), _what(p, a)) for a in options), ""]
    return "\n".join(out)


if __name__ == "__main__":
    OUT.write_text(text(), encoding="utf-8")
    print(f"{OUT}: {len(OUT.read_text(encoding='utf-8').splitlines())} lines")
