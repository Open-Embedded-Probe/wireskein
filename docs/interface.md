# The command line and the Python API

[日本語](interface.ja.md)

This document states what WireSkein offers its users to build on: the `wireskein` and `wireskein-rs` commands (subcommands, options, exit codes, stdout and stderr, environment variables) and the public Python API. The file formats have their own documents ([file format](wireskein-format.md), [run format](run-format.md), [analysis format](analysis-format.md)).

> **Status: a proposal for the maintainer to review.** Each item is marked **S** (stable: to be kept for 1.0) or **P** (provisional: may change before or after 1.0). The split is proposed from how well each item is already documented (README, docs/) and tested (tests/); it has not been decided. The facts are those of version 0.1.1.

What "stable" would mean: from 1.0, a stable item is not removed or changed in meaning within a major version. Additions (a new subcommand, option, JSON key, check, protocol) are not changes. Until 1.0, incompatible changes are allowed ([design decisions](design.md) §1), so S here is the list to settle before 1.0, not a promise for 0.x.

## 1. The two command lines

| Command | What it is | Status |
| --- | --- | --- |
| `wireskein` | The Python package's entry point (`wireskein.cli:main`; also `python -m wireskein`). Its parts run on the Rust core built into the wheel, or on Python's (§5) | S |
| `wireskein-rs` | The command line in Rust alone, no Python (crates/wireskein-cli), attached to each GitHub release. The subcommands of `wireskein` with the same arguments, output, messages and exit codes, except what §6 lists | S (its name and that it follows `wireskein`); P (what it lacks, §6) |

The two are compared side by side in tests/test_rust_cli.py: the same stdout, stderr (the program's name aside) and exit code for each subcommand they share.

## 2. Subcommands

| Subcommand | What it does | Options | Status |
| --- | --- | --- | --- |
| `analyze CAPTURE` | Finds the buses and decodes them; prints the analysis document (`wireskein-analysis/1`) | `--mode final\|all\|select`, `--select PATH...`, `--hint NAMES\|JSON\|@FILE`, `--alternatives`, `--depth transport\|frames\|protocol\|device`, `--devices PATTERN...`, `--out FILE`, `--threshold NAME=V\|NAME=LOW,HIGH` (repeatable), `--window FROM TO` (seconds), `--segment PATH`, `--markers JSON`, `--events`, `--split SPEC\|off`, `--items FILE`, `--pins A,B`, `--part K` | S (command, `--mode`, `--select`, `--hint`, `--out`, `--threshold`, `--window`, `--segment`, `--pins`, `--part`); P (`--alternatives`, `--depth`, `--devices`, `--split`, `--items`, `--events`, `--markers`) |
| `decode CAPTURE --spec JSON\|@FILE\|FILE` | Decodes the buses a spec names, with exactly those roles (`wireskein-analysis/1`) | `--out`, `--split`, `--items`, `--pins` | S (command, `--spec`, `--out`, `--pins`); P (`--split`, `--items`) |
| `segments CAPTURE` | The marker segment tree with each segment's activity | `--hint`, `--threshold`, `--markers JSON`, `--results`, `--events`, `--out` | P |
| `verify RUN_DIR` | Checks a recorded run ([run format](run-format.md)) | `--json FILE`, `--junit FILE`, `--log`, `--allow-unchecked`, `-v`/`--verbose`, `--mark` | S |
| `survey CAPTURE` | An overview of a capture read once, of any length | `--pins`, `--bins N`, `--top N`, `--plan`, `--split`, `--json`, `--out` | P |
| `states FILE\|RUN_DIR` | Each logic line as its stretches (levels, waves) and the odd pulses between | `--section GLOB`, `--pin P` (repeatable), `--part K`, `--tol X`, `--min-periods N`, `--max-odd N`, `--json` | P |
| `convert IN OUT` | Writes a capture in another format: `.sr` or `.vcd` by OUT's suffix, else WireSkein | `--from S`, `--to S`, `--pins A,B`, `--part K` | S |
| `info FILE` | What a file holds: channels, rates, losses, meta, attachments, notes | none | S (command); P (its text) |
| `note FILE TEXT` | Appends a note; prints its number | `--json` (TEXT is JSON), `--kind K` | S |
| `attach FILE NAME [SRC]` | Stores a file as `attach/NAME` | `--text TEXT`, `--replace` | S |
| `annotate FILE` | The decoding as rows for the viewer (`decode/annotations.json`) | `--save`, `--hint`, `--threshold` | P |
| `align FILE` | Aligns analog tracks to the logic ticks, or the file onto another (`attach/alignment.json`) | `--reference CH` (required), `--via CH` (required), `--to OTHER`, `--threshold`, `--max-ppm X`, `--max-offset T`, `--apply-to A,B`, `--save` | P |
| `capture` | Captures from a device into a file | `--source KIND:ADDRESS` (required), `-o`/`--output OUT` (required), `--channels`, `--analog`, `--rate`, `--samples`, `--analog-rate`, `--analog-samples`, `--trigger`, `--pretrigger`, `--arm pretrigger\|now`, `--mode oneshot\|stream\|repeat`, `--segments K`, `--duration T`, `--on-loss stop\|continue`, `--glitch-filter NS`, `--timeout S`, `--fast RATES`, `--note TEXT` | S (command, `--source`, `-o`, `--channels`, `--rate`, `--samples`, `--trigger`, `--pretrigger`, `--mode`, `--duration`, `--on-loss`, `--note`); P (the rest; the source kinds and their addresses) |
| `gui [PATH]` | The viewer in the browser (a local server) | `--port N`, `--no-browser` | P (the viewer is being redesigned) |

Global options, before the subcommand:

| Option | Meaning | Status |
| --- | --- | --- |
| `--version` | Prints `PROG VERSION` (`wireskein 0.1.1`, `wireskein-rs 0.1.1`), exit 0 | S |
| `--definitions DIR` | A definitions directory (protocols, `devices/`, `markers/`; [extending](extending.md)); repeatable; added to `WIRESKEIN_DEFINITIONS` | S |

Common forms of values (S): `--pins A,B` (channel names, comma-separated, blanks dropped); `--threshold NAME=V` or `NAME=LOW,HIGH` (volts, hysteresis); times in seconds from the capture's (or part's) start (`--window`, `--from`, `--to`); `--part K` from 0; `--hint` protocol names (`uart,spi`), JSON, or `@file.json`. Options take `--opt value` or `--opt=value`.

## 3. Conventions

**Exit codes** (S):

| Code | When |
| --- | --- |
| 0 | Done (for `verify`: no result fails) |
| 1 | The command failed: an error said on stderr as `PROG CMD: MESSAGE` (a file not found, not readable, refused); `verify` with a result that fails (`ng`, or `unchecked` without `--allow-unchecked`); `capture` that lost data (the file is kept, the losses said on stderr); `segments` with no marker stream |
| 2 | A usage error: an unknown subcommand or option, a missing argument, a value not among the choices (`PROG CMD: error: MESSAGE` on stderr) |

**stdout and stderr** (S):

- A subcommand's result goes to stdout: a JSON document (`analyze`, `decode`, `segments`, `survey --json`, `states --json`) or lines to read.
- With `--out FILE` the document goes to the file instead, and `N bytes -> FILE` (N in characters) goes to stderr.
- Errors, warnings and notes go to stderr (`note: ...`, the losses of a capture, a channel that may be undersampled).
- Lines meant for people (`info`, `survey` and `states` without `--json`, `verify`'s result lines and summary, `capture`'s summary, `annotate` without `--save`) are not a format: their shape may change (P). Programs read the JSON documents, whose formats are versioned (`wireskein-analysis/1`, `wireskein-report/1`, `wireskein-annotations/1`, ...) and whose readers refuse a number they do not know.
- Files are told apart by content, not by name ([file format](wireskein-format.md) §2.3); an output is written as `.sr` or VCD when its name ends so, else as a WireSkein file.

## 4. Environment variables

| Variable | Read by | Meaning | Status |
| --- | --- | --- | --- |
| `WIRESKEIN_DEFINITIONS` | both | Definitions directories, separated by the path separator; `--definitions` adds to it (so a split read's worker processes have them) | S |
| `WIRESKEIN_ENGINE` | `wireskein` | `python` runs the Python implementation of the engine and of every part (the same as `WIRESKEIN_RUST=none`); `rust` (the default where the Rust core is built) | P (a way out while the two implementations live side by side) |
| `WIRESKEIN_RUST` | `wireskein` | Which parts are the Rust core's: unset (all, where built), `none`, `all`, or a comma list of `engine`, `io`, `write`, `verify`, `analyze`, `decode`, `split`, `mark`, `states`, `survey`, `annotate`, `align`, `segments`, `note`, `attach`, `capture` (src/wireskein/_rust.py). An unknown name is an error | P (for comparing the two and for development) |
| `WIRESKEIN_CAPTURE_FLOW` (`WIRESKEIN_OEP_FLOW` the older name) | Rust capture | The shape of a stream's flow, e.g. `budget=MIB` ([devices](devices.md)) | P |
| `WIRESKEIN_FIRMWARE_<KIND>`, `WIRESKEIN_FIRMWARE_DIR` | Rust capture | Where a device's firmware file is looked for ([devices](devices.md)) | P |
| `WIRESKEIN_I2CDB` | `wireskein` (Python engine) | An I2CDeviceDB `chips/` folder for address-only device candidates | P |
| `WIRESKEIN_WEB_DIR` | `wireskein gui` | Another build of the viewer | P |
| `OEP_BROKER` | `wireskein capture` | OEP's own (the host guide §7.2), not WireSkein's: when set, a broker serves the probe, and the capture goes through oep-client-python | not part of the interface |
| `WIRESKEIN_BENCH_DIR`, `WIRESKEIN_RS`, `CARGO_TARGET_DIR` | benches and tests | Where bench files go; which `wireskein-rs` the tests run | not part of the interface |

`wireskein-rs` reads neither `WIRESKEIN_ENGINE` nor `WIRESKEIN_RUST`: it is Rust's throughout.

## 5. Python API

`import wireskein` gives `__version__` (S). The public modules are those below; everything else (`wireskein._engine`, `wireskein._core`, `wireskein._rust`, `wireskein.cli`, `wireskein.gui`, `wireskein.split`, the modules' names starting with `_`, and names not listed) may change between versions.

| Module | Names | Status |
| --- | --- | --- |
| `wireskein.capture` | `read`, `write`, `Capture`, `Part`, `Channel`, `Events`, `Reduced`, `Analog`, `logic`, `events`, `analog_raw`, `analog_volts`, `from_interleaved`, `pack`, `attach`, `attachments`, `note`, `notes`, `markers`, `add_markers`, `annotations`, `write_annotations` (its `__all__`). Standard library only for reading and writing | S |
| `wireskein.runlog` | `Recorder` (and its `section`, `heading`, `capture`, `armed`, `expect`, `result`, `probe_lines`, `use_clock`, `close`), the check builders (`becomes`, `square`, `level`, `starts`, `ends`, `only_moving`, `pulses`, `i2c`, `i2c_timing`, `spi`, `qspi`, `uart`, `rs485`, `can`, `lin`, `onewire`, `ir`, `rgb_led`, `i2s`, `spdif`, `quadrature`, `sd_spi`, `phase`, `skew`, `dead_time`, `voltage`, `protocol`, `trim`), `FORMAT`. Standard library only | S (`Recorder`, the builders documented in [capture-test-guide](capture-test-guide.md) §4); P (builders added since: `can`, `rs485`, `qspi`, `protocol`) |
| `wireskein.verify` | `verify`, `sections`, `failed`, `dumps`, `junit`, `summary_line`, `REPORT_FORMAT`; `lines` (its text is for people) | S; `lines`' text P |
| `wireskein.decode` | `analyze_file`, `decode_file`, `analyze`, `export`, `dumps`, `annotations`, `annotations_file`, `as_logic`, `states`, `states_file` | S (`analyze_file`, `decode_file`, `analyze` + `export`); P (the rest; the keyword arguments for splitting, items and depth) |
| `wireskein.sources` | `Request`, `Result`, `capture`, `run`; the source kinds `oep:`, `sigrok:`, `demo:` | P (devices are being added: [devices](devices.md)) |
| `wireskein.plugins` | `add_definitions`, `remove_definitions`; `definitions`, `protocols`, `buses`, `registry` | S (`add_definitions`, `remove_definitions`, as [extending](extending.md) documents them); P (the rest) |
| `wireskein.states`, `wireskein.survey`, `wireskein.annotate`, `wireskein.align` | What the subcommands of the same names use | P |

## 6. Where the two command lines differ

As found at 0.1.1. Each is either a part `wireskein-rs` does not have yet or a difference to settle before 1.0.

| Where | `wireskein` | `wireskein-rs` |
| --- | --- | --- |
| `gui` | The viewer | Exit 2: "gui is not in the Rust command line yet: use `wireskein gui`" |
| `--definitions DIR` with declared protocols (`protocols/*.toml`) or marker dialects (`markers/*.toml`) | Read | Exit 2 ("read by Python's wireskein only"); only `devices/` is read |
| `capture` sources | `oep:` (through the Rust client where it can, else oep-client-python: a broker, `tcp://HOST` without a port, ...), `sigrok:`, `demo:` | `oep:` (USB bulk, HID, CDC, TCP, DNS-SD, a serial port) and `demo:`; the others refused with a pointer to `wireskein capture` |
| `capture --list` | Not an option (exit 2) | Lists the sources it can see (`SOURCE<TAB>LABEL`), `--source KIND` to narrow |
| `capture --threshold V` | Not an option (exit 2) | The logic threshold, for a device that sets one |
| `verify` of a run that cannot be read (no directory, no `run.json`) | A Python traceback, exit 1 | The message, exit 2 |
| `verify --json -`, `--junit -` | Writes a file named `-` | Writes to stdout |
| No subcommand | Usage and error on stderr, exit 2 | Its help on stdout, exit 2 |
| `CMD -h` | The subcommand's help, exit 0 | A usage error, exit 2 (`wireskein-rs -h` prints the help) |
| A usage error's first line | argparse's full usage | `usage: wireskein-rs CMD ... (see wireskein-rs --help)` (the error line has the same form) |
| The engine | Rust's by default; Python's with `WIRESKEIN_ENGINE=python` or `WIRESKEIN_RUST` | Rust's always |
