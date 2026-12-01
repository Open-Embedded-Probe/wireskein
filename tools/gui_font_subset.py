"""The Japanese font wireskein-gui carries (crates/wireskein-gui/fonts/WireSkeinUI-JP.otf), made again when the
screen's text changes: a subset of Noto Sans CJK JP Regular (SIL Open Font License 1.1) with the characters of the
screen's own strings (the GUI core's text catalogue and command labels, the protocols' settings, the app's sources),
kana, CJK punctuation and full-width forms. The app uses the system's Japanese font when it finds one; this one is
the fallback, so the screen's own text never shows as boxes.

    uv run --with fonttools python tools/gui_font_subset.py NotoSansCJK-Regular.ttc

FONT: Noto Sans CJK's Regular (a .ttc, its Japanese face the first, or NotoSansCJKjp-Regular.otf), from
https://github.com/notofonts/noto-cjk or a system's fonts (Debian: fonts-noto-cjk).
"""

import sys
from pathlib import Path

from fontTools import subset
from fontTools.ttLib import TTFont

ROOT = Path(__file__).resolve().parent.parent
SOURCES = [
    *sorted((ROOT / "crates/wireskein-view/src").glob("*.rs")),
    *sorted((ROOT / "crates/wireskein-gui/src").rglob("*.rs")),
]
OUT = ROOT / "crates/wireskein-gui/fonts/WireSkeinUI-JP.otf"
FAMILY = "WireSkein UI JP"


def chars() -> set[int]:
    cs: set[int] = set()
    for p in SOURCES:
        cs.update(ord(c) for c in p.read_text(encoding="utf-8") if ord(c) > 0x7F)
    for a, b in [(0x3000, 0x303F), (0x3040, 0x309F), (0x30A0, 0x30FF), (0xFF00, 0xFFEF)]:
        cs.update(range(a, b + 1))
    return cs


def main() -> None:
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    font = TTFont(sys.argv[1], fontNumber=0)
    opts = subset.Options()
    opts.layout_features = ["*"]
    opts.name_IDs = ["*"]
    opts.notdef_outline = True
    s = subset.Subsetter(opts)
    s.populate(unicodes=sorted(chars()))
    s.subset(font)
    # a modified version under a name of its own (OFL §3)
    for rec in font["name"].names:
        if rec.nameID in (1, 3, 4, 6, 16):
            v = FAMILY if rec.nameID in (1, 16) else FAMILY + " Regular"
            if rec.nameID == 6:
                v = FAMILY.replace(" ", "") + "-Regular"
            rec.string = v
    OUT.parent.mkdir(parents=True, exist_ok=True)
    font.save(OUT)
    print(f"{OUT.relative_to(ROOT)}: {len(chars())} characters, {OUT.stat().st_size} bytes")


if __name__ == "__main__":
    main()
