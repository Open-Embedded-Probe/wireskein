"""docs/supported.md, the list of what WireSkein reads (tools/supported.py): as it would be written now, and with
everything in it that the registry, the definitions and the analysis' format name."""
import importlib.util
import re
import tomllib
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[1]


@pytest.fixture(scope="module")
def m():
    spec = importlib.util.spec_from_file_location("supported", ROOT / "tools/supported.py")
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def first_column(section):
    """The names in the first column of the table of a section of docs/analysis-format.md."""
    s = (ROOT / "docs/analysis-format.md").read_text(encoding="utf-8")
    part = re.search(rf"^### {re.escape(section)} .*?(?=^##)", s, re.M | re.S)[0]
    heads = [line.split(" | ")[0] for line in part.splitlines() if line.startswith("| `")]
    return {name for h in heads for name in re.findall(r"`([^`]+)`", h)} - {"module", "does"}


@pytest.mark.parametrize("lang", ["en", "ja"])
def test_the_list_is_as_it_would_be_written_now(m, lang):
    assert m.OUT[lang].read_text(encoding="utf-8") == m.text(lang), "run: python tools/supported.py"


def test_every_protocol_of_the_registry_is_told(m):
    with open(ROOT / "src/wireskein/registry.toml", "rb") as f:
        there = set(tomllib.load(f)["protocols"])
    told = [n for _, rows in m.BUSES for names, *_ in rows for n in names.split()] + [n for n, _ in m.UPPER]
    assert len(told) == len(set(told))
    assert set(told) | m.NO_ROW == there


def test_every_part_is_in_one_group(m):
    told = [s for _, stems in m.PARTS for s in stems.split()]
    assert len(told) == len(set(told))
    assert set(told) == {stem for _, stem in m.parts()}


def test_every_module_and_every_kind_of_line_is_told(m):
    told = {n for _, names in m.MODULES for n in names.split(", ")}
    assert told == first_column("3.4")
    kinds = {k for *_, names in m.LINES for k in names.split()}
    assert kinds | m.PLAIN == first_column("4.3")
