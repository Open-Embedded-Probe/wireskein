# tests

[日本語](README.ja.md)

The pytest suite. Run it with `uv run pytest`.

| File | Contents |
| --- | --- |
| `test_*.py` | Tests per feature |
| `test_oep_virtual_bench.py` | The OEP source over a real link to oep-client-python's virtual bench (`virtual_bench_serve`, on TCP). Skipped without oep-client-python |
| `test_real.py` and `data/real/` | Real-hardware captures that once exposed a bug in the checks (gzipped samples or JSON, with the expectations in `manifest.json`), so the bugs stay fixed |
| `test_p4x_i1.py` and `data/p4x-i1/` | The checks of lines and peripherals on VCD captures from an ESP32-P4 probe, each with the settings that made it in the JSON of the same name |
| `test_uart_receiver.py` and `data/uart_truth/` | The uart check as a receiver reads: glitches, breaks, errors one after another, on lines encoded in the test; and an OEP probe's ESP-IDF UART driver sending framing and parity errors and rates off by up to 3 %, with what it sent (`<name>.truth.json`) |
| `test_examples.py` and `data/examples/` | The analyze examples (analysis-format §4): captures with the buses they hold (`<name>.truth.json`) |
| `test_bench_oep.py` | Captures from a real OEP probe. Skipped unless `WIRESKEIN_BENCH_OEP=oep://<unit_id>` is set |
| `test_rvswd_long.py` and `data/rvswd_long_truth/` | RVSWD and SWIO from WCH-LinkE captures, with ch32rv's output as the truth; some are bad captures kept on purpose (too slow for the clock, noisy: the data's [README](data/rvswd_long_truth/README.md)) |
| `test_knowledge_decl.py` | The device definitions against EmbedBenchDeviceData's knowledge (`tools/knowledge_decl.py --check`). Skipped unless `WIRESKEIN_DEVICEDATA` names a clone of it |
| `test_degrade.py` | `tools/degrade.py`: test data made worse from a capture, made again from its seed |
| `demo_run.py` | Synthesizes a recorded test run with injected bugs. Used by `test_verify.py`; also runs on its own (`uv run python tests/demo_run.py OUT && uv run wireskein verify OUT`) |

How correct the inference is (accuracy on the corpus with ground truth) is measured in [eval/](../eval/README.md), not here.

## The same count in another checkout (a git worktree)

A worktree has its own `.venv` and `target/`. Until both are built there, the tests that need them are skipped, not
failed: those marked "the Rust core (wireskein._core) not built" (the Python package's Rust part, built by `uv sync`)
and "wireskein-rs not built" (`tests/test_rust_cli.py`, which looks in `target/release` before `target/debug`). A
worktree run without them counted about 1300 passed and 290 skipped where the main checkout counted about 1570 and 23.
To count as the main checkout does:

1. `uv.lock` is not in git: copy it from the main checkout.
2. `uv sync` in the worktree (it builds `wireskein._core` into the worktree's `.venv`; a `VIRTUAL_ENV` of another
   checkout is ignored, with a warning).
3. `cargo build -p wireskein-cli` (and `--release` again if a release build is there: an old one is used first).
4. `uv run --no-sync pytest -m 'not slow' -rs`, and as CI's Python 3.13 job also does,
   `WIRESKEIN_RUST=none uv run --no-sync pytest -m 'not slow' -rs` (Python's parts only).

`-rs` lists why each test was skipped: neither reason above should be among them. On 2026-12-10 both runs counted
1622 passed, 23 skipped, 18 deselected; the 23 need a bench probe (`WIRESKEIN_BENCH_OEP`), a clone of
EmbedBenchDeviceData (`WIRESKEIN_DEVICEDATA`) or wireskein-captures' monitor (`WIRESKEIN_LINKE_MONITOR`), or are
skipped by design (the Python engine's reading, RVSWD / SWIO's layers in all mode, a truth with no buses).
