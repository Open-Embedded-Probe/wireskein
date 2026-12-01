# The font carried by wireskein-gui

`WireSkeinUI-JP.otf` is the Japanese font the app falls back to when the system has none it knows
(src/theme.rs looks for Noto Sans CJK, Yu Gothic, Meiryo, MS Gothic and Hiragino first). It holds only the
characters of the screen's own text (the GUI core's strings and command labels in both languages, the app's
sources), kana, CJK punctuation and full-width forms, so the screen never shows boxes; a recording's own Japanese
names outside those need a system font.

- Made from Noto Sans CJK JP Regular (https://github.com/notofonts/noto-cjk) by `tools/gui_font_subset.py`,
  renamed "WireSkein UI JP" as a modified version.
- Licence: SIL Open Font License 1.1 (`LICENSE-OFL.txt`). Copyright 2014-2021 Adobe, with Reserved Font Name
  'Source' (not used here).
- Made again when the screen's text changes (new Japanese strings): `uv run --with fonttools python
  tools/gui_font_subset.py NotoSansCJK-Regular.ttc`.
