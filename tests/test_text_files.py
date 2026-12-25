"""Text files are UTF-8 wherever WireSkein runs: none is read or written in the system's own encoding (a Japanese
Windows has another, and the Rust parts write UTF-8)."""
import ast
from pathlib import Path

import pytest

SRC = Path(__file__).parents[1] / "src" / "wireskein"


def _text_without_encoding(tree):
    """The calls that open a text file (open, Path.open, read_text, write_text) and name no encoding."""
    for call in (n for n in ast.walk(tree) if isinstance(n, ast.Call)):
        f = call.func
        name = f.id if isinstance(f, ast.Name) else f.attr if isinstance(f, ast.Attribute) else ""
        if any(k.arg in ("encoding", None) for k in call.keywords):
            continue
        if name in ("read_text", "write_text"):
            yield call.lineno
        elif name == "open":
            args = call.args[1:] if isinstance(f, ast.Name) else call.args
            mode = args[0] if args else next((k.value for k in call.keywords if k.arg == "mode"), None)
            if mode is None and isinstance(f, ast.Name) or (isinstance(mode, ast.Constant) and isinstance(mode.value, str)
                                                            and set(mode.value) <= set("rwax+t") and mode.value):
                yield call.lineno


@pytest.mark.parametrize("path", sorted(SRC.rglob("*.py")), ids=lambda p: str(p.relative_to(SRC)))
def test_every_text_file_is_utf8(path):
    at = list(_text_without_encoding(ast.parse(path.read_text(encoding="utf-8"))))
    assert not at, f"{path.name}: a text file opened without encoding= at line {', '.join(map(str, at))}"
