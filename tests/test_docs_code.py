"""The code the README and the documents show is right as it stands, without a run of it: Python's parts compile, what
they import from wireskein is there and takes the arguments given, the command lines' options are the commands' own,
JSON and TOML can be read. What docs/guide-advanced.md shows is run, too (test_guide_examples.py)."""
import ast
import contextlib
import importlib
import inspect
import io
import json
import re
import shlex
import textwrap
import tomllib
from pathlib import Path

import pytest

from wireskein import cli

ROOT = Path(__file__).resolve().parents[1]
PARSER = cli._parser()[0]
PAGES = [*(ROOT / f for f in ("README.md", "README.ja.md", "CONTRIBUTING.md", "CONTRIBUTING.ja.md")),
         *sorted((ROOT / "docs").glob("*.md"))]
PAGES = [p for p in PAGES if p.exists()]


def blocks(page, *langs):
    """(line, text) of the page's fenced parts in one of these languages."""
    for m in re.finditer(r"^( *)```(\w+)\n(.*?)^ *```$", s := page.read_text(encoding="utf-8"), re.M | re.S):
        if m[2] in langs:
            yield s[:m.start()].count("\n") + 2, textwrap.dedent(m[3])


def _imported(tree):
    """The names a part takes from wireskein, what each is; those that are not there."""
    got, gone = {}, []
    for n in ast.walk(tree):
        if isinstance(n, ast.ImportFrom) and (n.module or "").split(".")[0] == "wireskein":
            mod = importlib.import_module(n.module)
            for a in n.names:
                try:
                    got[a.asname or a.name] = (getattr(mod, a.name, None)
                                               or importlib.import_module(f"{n.module}.{a.name}"))
                except ModuleNotFoundError:
                    gone.append(f"line {n.lineno}: {n.module} has no {a.name}")
        elif isinstance(n, ast.Import):
            for a in n.names:
                if a.name.split(".")[0] == "wireskein":
                    importlib.import_module(a.name)
                    got[(a.asname or a.name).split(".")[0]] = importlib.import_module(
                        a.name if a.asname else a.name.split(".")[0])
    return got, gone


def _what(f, names):
    """The object an expression names, from the names known; None where it is of no known one."""
    if isinstance(f, ast.Name):
        return names.get(f.id)
    if isinstance(f, ast.Attribute):
        at = _what(f.value, names)
        if at is not None and not hasattr(at, f.attr):
            raise AttributeError(f"{ast.unparse(f.value)} has no {f.attr}")
        return getattr(at, f.attr, None)
    return None


def python_slips(text, known, made):
    tree = ast.parse(text)
    got, slips = _imported(tree)
    known.update(got)
    # (an object made of a class known here: its methods' arguments are held as well)
    of = {t.id: known[n.value.func.id] for n in ast.walk(tree)
          if isinstance(n, ast.Assign) and isinstance(n.value, ast.Call) and isinstance(n.value.func, ast.Name)
          and inspect.isclass(known.get(n.value.func.id))
          for t in n.targets if isinstance(t, ast.Name)}
    known.update(of)
    made.update(of)
    for n in ast.walk(tree):
        if not isinstance(n, ast.Call):
            continue
        try:
            f = _what(n.func, known)
        except AttributeError as e:
            slips.append(f"line {n.lineno}: {e}")
            continue
        if not callable(f) or any(isinstance(a, ast.Starred) for a in n.args) or any(k.arg is None for k in n.keywords):
            continue
        mine = isinstance(n.func, ast.Attribute) and isinstance(n.func.value, ast.Name) and n.func.value.id in made
        try:
            inspect.signature(f).bind(*[None] * (len(n.args) + mine), **{k.arg: None for k in n.keywords})
        except TypeError as e:
            slips.append(f"line {n.lineno}: {ast.unparse(n.func)}: {e}")
        except ValueError:
            pass    # (no signature to be had)
    return slips


def commands(text, console):
    """Each `wireskein ...` of a part, as its words."""
    if console:
        text = "\n".join(x[2:] for x in text.splitlines() if x.startswith("$ "))
    lex = shlex.shlex(text.replace("\\\n", " ").replace("\n", "\n;\n"), posix=True, punctuation_chars=True)
    lex.whitespace_split = True
    words = []
    for w in [*lex, ";"]:
        if w and set(w) <= set("|&;()"):
            # (after what stands before it: a variable, uvx)
            if "wireskein" in words[:3] and words[-1] != "wireskein":
                yield words[words.index("wireskein") + 1:]
            words = []
        else:
            words.append(w)


def option_slip(words):
    said = io.StringIO()
    try:
        with contextlib.redirect_stderr(said), contextlib.redirect_stdout(io.StringIO()):
            PARSER.parse_args(words)
    except SystemExit as e:
        return said.getvalue().strip().splitlines()[-1] if e.code else None
    return None


@pytest.mark.parametrize("page", PAGES, ids=lambda p: p.name)
def test_the_code_a_page_shows_is_right_as_it_stands(page, monkeypatch):
    monkeypatch.setattr(cli, "_no_place", lambda path: None)        # (the folders a page writes to are the reader's)
    slips, known, made = [], {}, set()
    for at, text in blocks(page, "python"):
        try:
            slips += [f"part at line {at}, {s}" for s in python_slips(text, known, made)]
        except (SyntaxError, ImportError) as e:
            slips.append(f"part at line {at}: {e}")
    for lang, console in (("sh", False), ("console", True)):
        for at, text in blocks(page, lang):
            slips += [f"part at line {at}: wireskein {' '.join(w)}: {s}"
                      for w in commands(text, console) if (s := option_slip(w))]
    for at, text in blocks(page, "json"):
        text = f"{{{text}}}" if text.startswith('"') else text      # (a key of an object, by itself)
        try:
            while "..." not in text and text.strip():       # (a sketch leaves something out; a part may hold several)
                text = text.lstrip()
                text = text[json.JSONDecoder().raw_decode(text)[1]:]
        except ValueError as e:
            slips.append(f"part at line {at}: {e}")
    for at, text in blocks(page, "toml"):
        try:
            tomllib.loads(text.replace("\n...\n", "\n"))
        except ValueError as e:
            slips.append(f"part at line {at}: {e}")
    assert not slips, "\n".join(slips)


def test_a_slip_in_a_page_is_found(tmp_path):
    page = tmp_path / "page.md"
    page.write_text("""
```python
from wireskein.runlog import Recorder, uart, nothing
rec = Recorder("out")
rec.sektion(1, "a")
rec.note("a", other=1)
uart("TX", 115200, txt="a")
```

```console
$ wireskein verify out --junitt out.xml | head
not a command: wireskein --nor-this
```

```sh
wireskein analyze a.wireskein --mode all   # as it should be
wireskein survey a.wireskein && wireskein decod a.wireskein
```
""")
    ((_, code),) = blocks(page, "python")
    assert [s.split(":")[0] for s in python_slips(code, {}, set())] == ["line 1", "line 3", "line 4", "line 5"]
    told = [option_slip(w) is not None for lang, c in (("console", True), ("sh", False)) for _, t in blocks(page, lang)
            for w in commands(t, c)]
    assert told == [True, False, False, True]
