# src

[日本語](README.ja.md)

The Python package `wireskein` (what `pip install wireskein` installs).

| Place | Contents |
| --- | --- |
| `wireskein/runlog.py` | The test-run recorder and the check helpers. Standard library only ([run format](../docs/run-format.md)) |
| `wireskein/verify.py` | Checking a recorded run (`wireskein verify`) |
| `wireskein/capture.py`, `fileformat.py` | A `.wireskein` as one value (`capture`, public) and its container (`fileformat`). Standard library only ([file format](../docs/wireskein-format.md)) |
| `wireskein/decode.py`, `annotate.py` | Decoding (`wireskein analyze`, `wireskein decode`) and storing decode annotations |
| `wireskein/align.py` | Aligning analog channels and other files in time (`wireskein align`) |
| `wireskein/sources/` | Capture sources (`oep:`, `sigrok:`) |
| `wireskein/gui.py` | The web app's local server (`wireskein gui`). The app itself, `wireskein/web/`, is not in git: the Build workflow puts web/dist there for the wheel; a checkout serves web/dist (`sh web/build.sh`) |
| `wireskein/cli.py` | The command entry point |
| `wireskein/decl/` | Definitions: protocols (`*.toml`), devices (`devices/`), marker dialects (`markers/`) |
| `wireskein/_engine/` | Internal: the analysis engine (stages, the TOML interpreter, `.sr` and VCD I/O, ...). Not a promised API |

Design decisions and their reasons: [docs/design.md](../docs/design.md).
