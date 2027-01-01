# tools

[日本語](README.ja.md)

Scripts for development and releases. Not part of the package.

| File | Contents |
| --- | --- |
| `degrade.py` | Makes a capture worse for test data: a lower sample rate (`--every N[:PHASE]`), glitches, a neighbouring line picked up (crosstalk), ringing at edges, jitter. The output's `meta.degraded` keeps the steps, the source's sha256 and the random seed (`--seed`; drawn and printed when not given), so it is made again exactly. `uv run python tools/degrade.py IN OUT --help` |
| `knowledge_decl.py` | Generates the I²C device definitions (`src/wireskein/decl/devices`) from EmbedBenchDeviceData's knowledge (`--devicedata DIR` or `WIRESKEIN_DEVICEDATA`); `--check` tells any drift between them (exit 1). Needs pyyaml (in the dev group) |
| `device_report.py` | Reads the report of a device that could not be used ([docs/device-report.md](../docs/device-report.md)): `show REPORT.zip` prints it, `replay REPORT.zip` stands in for the device, so that the same failure is had without it |
| `ci_failed.py` | Called by the test workflows when a step failed: from its output, what failed and in what words, as annotations beside the run (read without the log). `python tools/ci_failed.py LOG` |
| `cli_help.py`, `mcp_data.py`, `supported.py` | Write files that follow from others: the help of `wireskein-rs`, the MCP server's tools, and the list of what is read ([docs/supported.md](../docs/supported.md)). The tests say when one is behind |
| `prepare_release.py` | Called by the release workflow: sets the version in `pyproject.toml` and `src/wireskein/__init__.py`, and moves `## Unreleased` in `CHANGELOG.md` under the version's heading |

The release steps are in [CONTRIBUTING](../CONTRIBUTING.md#5-releasing).
