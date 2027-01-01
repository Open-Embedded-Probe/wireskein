# Building and testing WireSkein

[日本語](CONTRIBUTING.ja.md)

For those who build WireSkein from its source, change it or release it. To add a protocol, a part or a meter you need none of this: see [your own analysis](docs/extending.md).

Found something wrong? [Open an issue](https://github.com/Open-Embedded-Probe/wireskein/issues). A recording that is read wrongly is worth more than a description of it ([how to send one](docs/capturing.md#7-still-read-wrongly-send-the-recording)). For a capture device that fails, see [When a device cannot be used](docs/device-report.md).

## 1. What is where

| Directory | What is in it |
| --- | --- |
| `src/wireskein/` | The Python package: the command line, recordings, test runs, checks, the Python engine (`_engine`), the definitions of parts and meters (`decl/`) |
| `crates/` | The Rust code: the engine, the sources of captures, `wireskein-rs`, the app's core and the desktop app |
| `web/` | The browser version's page; its core is the app's, in wasm |
| `docs/` | The documents, English and Japanese. What the program should do is written here first |
| `tests/` | pytest, with recordings and examples in `tests/data` ([README](tests/README.md)) |
| `eval/`, `bench/` | How well `analyze` reads, measured ([eval](eval/README.md), [bench](bench/README.md)) |
| `tools/` | Scripts for development and releases ([README](tools/README.md)) |
| `packaging/` | The desktop app's installers and portable archive |

Why it is built this way: [design decisions](docs/design.md).

## 2. Building and testing

[uv](https://docs.astral.sh/uv/) and Rust (stable) are needed. `uv sync` builds the Rust core into `src/wireskein/`, again whenever the Rust changes.

```sh
uv sync                                       # the Rust core (wireskein._core) and Python's packages
uv run pytest -m "not slow"                   # the quick tests, with the Rust core
WIRESKEIN_RUST=none uv run pytest -m "not slow"   # the same with the Python engine
cargo test --workspace --exclude wireskein-py
uv build                                      # the sdist and a wheel for this machine
```

- Two engines read a recording, one in Rust and one in Python, and give the same. A change to how something is read goes into both.
- CI also runs `cargo fmt --all --check` and `cargo clippy` with warnings as errors, for the computer and for wasm.
- Three files are written by scripts. Run them when what they come from changes: `tools/cli_help.py` (the help of `wireskein-rs`), `tools/mcp_data.py` (the MCP server's tools), `tools/supported.py` (the list of what is read). The tests say so when one is behind.

## 3. The desktop app

```sh
cargo run --release -p wireskein-gui -- capture.wireskein
cargo run --release -p wireskein-gui -- --synth 1e8                    # a made-up recording of 10^8 edges
cargo run --release -p wireskein-gui -- --synth 1e8 --bench out.txt    # zooms and sweeps over it, its figures in out.txt
```

It needs Rust 1.95. The workflow *GUI bench* runs the app's bench and the browser's on GitHub's machines, by hand; `python bench/gui_compare.py OLD_DIR NEW_DIR` compares two of its results.

## 4. The browser version

```sh
rustup target add wasm32-unknown-unknown
cargo install --locked wasm-bindgen-cli --version 0.2.130
web/build.sh                                            # into web/dist; needs Node.js 22.12 or later
cd web && node tools/serve.mjs --files ../tests/data    # http://127.0.0.1:8080/
```

`http://127.0.0.1:8080/?file=files/examples/mixed-1.wireskein` opens an example, `?synth=1e8` a made-up recording. `wireskein gui` serves `web/dist` too. A wheel carries it when `web/dist` is copied to `src/wireskein/web/` before `uv build`.

These check the built page in a Chrome without a window (`web/tools/`):

| Script | What it does |
| --- | --- |
| `smoke.mjs` | Works through the screen's functions. `--only NAME` for one part |
| `shake.mjs` | Presses, drags and types at random, and prints the few steps a failure needs |
| `shots.mjs OUT` | Pictures of the screen's states at three widths, and what is wider than its room |
| `webusb.mjs` | Captures over WebUSB from a stand-in for a probe |

The workflow *Web smoke* runs them on GitHub and keeps the pictures. The page at <https://open-embedded-probe.github.io/wireskein/> is put there by a release, or by the workflow *Build* started by hand with `pages` ticked.

## 5. Releasing

1. Bring `## Unreleased` in `CHANGELOG.md` up to date.
2. Start the workflow *Release* by hand and enter the version (`X.Y.Z`).

The workflow does the rest: it sets the version everywhere, moves the changelog's entries under it, runs the tests, commits and tags `vX.Y.Z`. From the tag it builds the wheels, the sdist, the app's installers and portable archives and the browser version, makes the GitHub release, and publishes to PyPI (Trusted Publishing). Nothing built is kept in git.
