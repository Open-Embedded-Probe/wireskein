"""The links between the documents: each leads to a file that is there, and to a heading it has."""
import re
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[1]
HERE = "https://github.com/Open-Embedded-Probe/wireskein/blob/main/"
PAGES = sorted([*ROOT.glob("*.md"), *(ROOT / "docs").glob("*.md"), *(ROOT / "src/wireskein/decl").rglob("*.md"),
                *(ROOT / d / f for d in ("bench", "eval", "tests", "tools") for f in ("README.md", "README.ja.md"))])


def _prose(page):
    """A page without its code, where a bracket and a hash mean something else."""
    s = page.read_text(encoding="utf-8")
    return re.sub(r"^( *)(```+).*?^ *\2 *$", "", s, flags=re.M | re.S)


def _anchors(page):
    """What GitHub calls the headings of a page."""
    got, seen = set(), {}
    for m in re.finditer(r"^#{1,6} +(.+?) *#* *$", _prose(page), re.M):
        t = re.sub(r"\[([^\]]*)\]\([^)]*\)", r"\1", m[1]).replace("`", "").replace("*", "").lower()
        t = re.sub(r"[^\w\- ]", "", t).replace(" ", "-")
        n = seen[t] = seen.get(t, -1) + 1
        got.add(f"{t}-{n}" if n else t)
    return got


@pytest.mark.parametrize("page", PAGES, ids=lambda p: str(p.relative_to(ROOT)))
def test_every_link_leads_somewhere(page):
    lost = []
    for m in re.finditer(r"\]\(<?([^)\s>]+)>?\)", re.sub(r"`[^`\n]*`", "", _prose(page))):
        to = m[1].removeprefix(HERE) if m[1].startswith(HERE) else m[1]
        if re.match(r"[a-z]+:", to):
            continue
        name, _, at = to.partition("#")
        base = ROOT if m[1].startswith(HERE) else page.parent
        f = (base / name).resolve() if name else page
        if not f.exists():
            lost.append(f"{m[1]}: no such file")
        elif at and f.suffix == ".md" and at not in _anchors(f):
            lost.append(f"{m[1]}: no such heading")
    assert not lost, "\n".join(lost)
