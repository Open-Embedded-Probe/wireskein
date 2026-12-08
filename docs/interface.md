# The command line and the Python API

[日本語](interface.ja.md)

This document states what WireSkein offers its users to build on: the `wireskein` and `wireskein-rs` commands (subcommands, options, exit codes, stdout and stderr, environment variables) and the public Python API. The file formats have their own documents ([file format](wireskein-format.md), [run format](run-format.md), [analysis format](analysis-format.md)).

> **Status: the contract for 1.0.** Each item is marked **S** (stable: kept for 1.0) or **P** (provisional: may change before or after 1.0). An item is S when it is documented (README, docs/) and tested (tests/), and is not being redesigned; the rest is P. The facts are those of the current version; `tests/test_cli_contract.py` checks the conventions of §3 on both commands.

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
| `convert IN OUT` | Writes a capture in another format: `.sr`, `.vcd` or `.csv` by OUT's suffix, else WireSkein. A CSV is the lines as text, the same from both command lines: `time_s,tick,` then a column a logic line (0 / 1) and a column an analog line (`name (unit)`: volts, else `raw`; the latest sample, empty before its first), a row at tick 0 and where any line changes or an analog line has a sample (as the GUI's *Save the lines as CSV*); `--every S` instead writes a row every S seconds (rounded to whole ticks) with each line's level and value there. An analog line's values and unit are written as the recording's view layout shows them (`view/layout.json`'s probe, offset and unit, [file format](wireskein-format.md) §5.5; as the GUI saves them), and the digital lines it makes from them by a threshold (its `derived`) are columns after the recording's logic lines, made at the ticks the samples are written at; the analog lines it makes by an expression (its `math`, §7) are columns after the recording's analog lines, at the samples of the line each names first (one named as a line of the recording's or an earlier one, one that does not read or names a line that is not one, left out), and a threshold may be from one. IN is read by content, a CSV of this form too (`time_s,tick,...`, in both command lines and both apps): its ticks from its first row's, its tick rate from its time and tick columns, a column of only `0` and `1` a logic line and any other an analog line (`name (unit)`, its samples evenly spaced on the rows, else refused); the end is its last row. Other tools' CSV of lines are read the same way: Logic 2's export (digital `Time [s],NAME,...`, `X` the level before held, a column of only `X` left out; analog `Trigger [s],Time [s],NAME,...` in volts; the tick the largest whole number of nanoseconds every row's time is a multiple of) and DSView's (its `;` lines' `; Sample rate: 250 MHz` the tick rate, `Time(s), NAME, ...`, a row's tick its time times the rate, rounded) | `--from S`, `--to S`, `--pins A,B`, `--part K`, `--every S` (a CSV only) | S |
| `info FILE` | What a file holds: channels, rates, losses, meta, attachments, notes | none | S (command); P (its text) |
| `note FILE TEXT` | Appends a note; prints its number | `--json` (TEXT is JSON), `--kind K` | S |
| `attach FILE NAME [SRC]` | Stores a file as `attach/NAME` | `--text TEXT`, `--replace` | S |
| `annotate FILE` | The decoding as rows for the viewer (`decode/annotations.json`) | `--save`, `--hint`, `--threshold` | P |
| `align FILE` | Aligns analog tracks to the logic ticks, or the file onto another (`attach/alignment.json`) | `--reference CH` (required), `--via CH` (required), `--to OTHER`, `--threshold`, `--max-ppm X`, `--max-offset T`, `--apply-to A,B`, `--save` | P |
| `capture` | Captures from a device into a file | `--source KIND:ADDRESS` (required), `-o`/`--output OUT` (required), `--list` (the devices the drivers see now, `SOURCE<TAB>LABEL`; `--source KIND` narrows; nothing else needed), `--threshold VOLTS` (the logic threshold, for a device that sets one: the Rust drivers), `--channels`, `--analog`, `--rate`, `--samples`, `--analog-rate`, `--analog-samples`, `--trigger`, `--pretrigger`, `--arm pretrigger\|now`, `--mode oneshot\|stream\|repeat`, `--segments K`, `--duration T`, `--on-loss stop\|continue`, `--glitch-filter NS`, `--timeout S`, `--fast RATES`, `--note TEXT`, `--soft-trigger SPEC` with `--post N\|T` (a stream's trigger decided on the host, for a device that streams: a pattern, a width, stages, a UART byte, an I2C address, an SPI word; `--pretrigger` and `--post` in samples or a time, `--segments K` windows, 0 until `--duration`; [capturing](capturing.md) §5) | S (command, `--source`, `-o`, `--channels`, `--rate`, `--samples`, `--trigger`, `--pretrigger`, `--mode`, `--duration`, `--on-loss`, `--note`); P (the rest, with `--list`, `--threshold` and `--soft-trigger` / `--post`; the source kinds and their addresses) |
| `gui [PATH]` | The web app (§7) in the browser, on a local server (127.0.0.1, a token per start). PATH: a recording (`.wireskein`, `.sr`, `.vcd`) opened as the app's `?file=`; a run's directory opens as the app's `?run=` (the run, verified by the server); another directory, a page listing the recordings and runs below it (two checked: compared, `&ref=`). The app saves a recording back to its file through it (§7) | `--port N`, `--no-browser` | P (the GUI is being redesigned) |
| `mcp` | An MCP server on stdio for AI agents: the desktop app's automation API (§7.2) and analyze / decode without it | `--file PATH`, `--timeout S` | P |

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
| 0 | Done (for `verify`: no result fails); `-h` / `--help` (on stdout) |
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
| `WIRESKEIN_WEB_DIR` | `wireskein gui` | Another build of the web app (a `web/dist`); without it, the wheel's, else a checkout's `web/dist` | P |
| `OEP_BROKER` | `wireskein capture` | OEP's own (the host guide §7.2), not WireSkein's: when set, a broker serves the probe, and the capture goes through oep-client-python | not part of the interface |
| `WIRESKEIN_BENCH_DIR`, `WIRESKEIN_RS`, `CARGO_TARGET_DIR` | benches and tests | Where bench files go; which `wireskein-rs` the tests run | not part of the interface |

`wireskein-rs` reads neither `WIRESKEIN_ENGINE` nor `WIRESKEIN_RUST`: it is Rust's throughout.

## 5. Python API

`import wireskein` gives `__version__` (S). The public modules are those below; everything else (`wireskein._engine`, `wireskein._core`, `wireskein._rust`, `wireskein.cli`, `wireskein.gui`, `wireskein.split`, the modules' names starting with `_`, and names not listed) may change between versions.

| Module | Names | Status |
| --- | --- | --- |
| `wireskein.capture` | `read`, `write`, `Capture`, `Part`, `Channel`, `Events`, `Reduced`, `Analog`, `logic`, `events`, `analog_raw`, `analog_volts`, `from_interleaved`, `pack`, `attach`, `attachments`, `note`, `notes`, `markers`, `add_markers`, `annotations`, `write_annotations` (its `__all__`). Standard library only for reading and writing | S |
| `wireskein.runlog` | `Recorder` (and its `section`, `heading`, `capture`, `armed`, `expect`, `result`, `probe_lines`, `use_clock`, `close`), the check builders (`becomes`, `square`, `level`, `starts`, `ends`, `only_moving`, `pulses`, `i2c`, `i2c_timing`, `spi`, `qspi`, `uart`, `rs485`, `can`, `lin`, `onewire`, `ir`, `rgb_led`, `i2s`, `spdif`, `quadrature`, `sd_spi`, `phase`, `skew`, `dead_time`, `voltage`, `protocol`, `trim`), `FORMAT`. Standard library only | S (`Recorder` and every builder, as [capture-test-guide](capture-test-guide.md) §4 and [protocols](protocols.md) document them) |
| `wireskein.verify` | `verify`, `sections`, `failed`, `dumps`, `junit`, `summary_line`, `REPORT_FORMAT`; `lines` (its text is for people) | S; `lines`' text P |
| `wireskein.decode` | `analyze_file`, `decode_file`, `analyze`, `export`, `dumps`, `annotations`, `annotations_file`, `as_logic`, `states`, `states_file` | S (`analyze_file`, `decode_file`, `analyze` + `export`); P (the rest; the keyword arguments for splitting, items and depth) |
| `wireskein.sources` | `Request`, `Result`, `capture`, `run`; the source kinds `oep:`, `sigrok:`, `demo:` | P (devices are being added: [devices](devices.md)) |
| `wireskein.plugins` | `add_definitions`, `remove_definitions`; `definitions`, `protocols`, `buses`, `registry` | S (`add_definitions`, `remove_definitions`, as [extending](extending.md) documents them); P (the rest) |
| `wireskein.states`, `wireskein.survey`, `wireskein.annotate`, `wireskein.align` | What the subcommands of the same names use | P |
| `wireskein.gui_remote` | `Client` (`state`, `claims`, `rows`, `measure`, `periods`, `delays`, `pattern`, `commands`, `command`, `open`, `tabs`, `tab`, `info`), `connect`, `RemoteError`: the desktop app's automation API (§7.1) from Python. Standard library only | P |
| `wireskein.mcp` | `wireskein mcp`'s server (§7.2): `main`, `serve`, `Server`, `TOOLS`, `PROMPTS`, `RESOURCE_TEMPLATES`. Standard library only | P |

## 6. Where the two command lines differ

What `wireskein-rs` does not have yet, and where its text is shorter. The conventions of §3 (exit codes, stdout and stderr, `-` for stdout) are the same in both.

| Where | `wireskein` | `wireskein-rs` |
| --- | --- | --- |
| `gui` | The viewer | Exit 2: "gui is not in the Rust command line yet: use `wireskein gui`" |
| `--definitions DIR` with declared protocols (`protocols/*.toml`) or marker dialects (`markers/*.toml`) | Read | Exit 2 ("read by Python's wireskein only"); only `devices/` is read |
| `capture` sources | `oep:` (through the Rust client where it can, else oep-client-python: a broker, `tcp://HOST` without a port, ...), `sigrok:`, `demo:` | `oep:` (USB bulk, HID, CDC, TCP, DNS-SD, a serial port) and `demo:`; the others refused with a pointer to `wireskein capture` |
| A usage error's first line | argparse's full usage | `usage: wireskein-rs CMD ... (see wireskein-rs --help)` (the error line has the same form) |
| `CMD -h` | Each option with what it means | The options it takes, and a pointer to `wireskein CMD -h` and this document |
| The engine | Rust's by default; Python's with `WIRESKEIN_ENGINE=python` or `WIRESKEIN_RUST` | Rust's always |

## 7. The apps

| App | What it is | Status |
| --- | --- | --- |
| `wireskein-gui [FILE \| RUN_DIR]` | The desktop app (crates/wireskein-gui, egui), in each release's app archive beside `wireskein-rs`. Opens a recording (`.wireskein`, `.sr`, `.vcd`) or a test run. `--part K`, `--lang en\|ja`, `--light` / `--dark`, `--version`, `-h` | S (the command, FILE, `--part`, `--lang`, `--version`); P (the screens, the rest) |
| | Its bench and development options: `--synth N`, `--lines L`, `--bench FILE`, `--shot FILE`, `--size WxH`, `--backend`, `--present`, `--latency`, `--layout`, `--no-config` | P (for measuring; their report lines may change) |
| | The automation API (§7.1): `--listen` (or File → "Serve the local API", kept in gui.json), `--port N`, `--listen-file PATH` | P |
| | Its settings: `gui.json` in the OS's configuration directory (`$XDG_CONFIG_HOME/wireskein/` or `~/.config/wireskein/`, `%APPDATA%\wireskein\`, `~/Library/Application Support/wireskein/`): language, theme, recent files, layouts, keys, the capture panel's presets and its last form (the presets also exported to and imported from a file of their own, `{"wireskein_presets": 1, "presets": [{"name", "settings"}]}`, for another machine; one of the same name replaced on import), the definitions directories its analysis reads (their `devices/`; `WIRESKEIN_DEFINITIONS` when none are set; declared protocols and marker dialects are Python's only, as in §6, and the settings panel says so), where the main window and the last window of tabs were and how large (the main window opens there unless `--size` is given) | P |
| The web app | `wireskein-web-VERSION.zip` of a release (`web/`, served by its `tools/serve.mjs` or any static server), and in the wheel, served by `wireskein gui` (§2). Opens files dropped or chosen in the browser; `?file=URL` opens one by URL, `&ref=URL` a second beside it (compared), `&name=` names its tab (a tab opened in a new window: its ⧉ button or the command "Open the tab in a new window", for a recording opened by URL). No capture. From a static host a save is a download and there are no test runs (they read folders). The analysis settings take a definitions directory or device packs chosen in the browser (their `devices/` packs read as the desktop reads a directory's; kept in the browser's storage). Scripts in the page: `window.wireskein` (§7.1) | P (the URL parameters: `?file=` S; `&ref=`, `?run=`, `&name=` P; `&bench=`, `&report=`, `&synth=`, `&gpu=` for measuring) |
| | Served by `wireskein gui` (the page's answers carry `X-WireSkein-Gui`): a save writes the recording back to the file it was fetched from (markers, notes, `view/layout.json`; the server writes it atomically, `PUT /api/file`), the question about an unsaved recording saves there too; only while the file is as it was fetched (the server gives an ETag with it and the app sends it back as `If-Match`): when another tool changed it since, nothing is written (412) and the app asks: overwrite anyway (`If-Match: *`), save as a download, or cancel (the desktop app asks the same, from the file's size and modification time when it opened it); `?run=DIR` opens a run: run.json's captures (`GET /api/run`), the verification and sections the server makes with `wireskein verify`'s engine (`GET /api/run/report`), the bands, OK / NG and the run panel. The server API is the app's own (`wireskein.gui`), not for other programs | P |

Both are frontends of one core (crates/wireskein-view): what they show and the commands they take are the same. The desktop app hands its widgets to the system's screen reader (AccessKit: AT-SPI on Linux, UI Automation on Windows, NSAccessibility on macOS): each panel by its name as a tab and every control of every panel by name (a list or a box by the label beside it: the tools' panels' too). The web app is the browser's page. A recording with a test run's verdicts in it (`verify/verdicts.json`, by `wireskein verify --mark`, [file format](wireskein-format.md) §5.8) shows them with no run open: as the run's bands on the time axis, and in the run panel as a table of its sections' checks (status, time, length, section, check, why; a click shows the section, its part opened first; *NG only* narrows it, as it does a run's results; a click on a column's head sorts by it, again descending, again in the file's order, both tables). Both open a CSV of lines (§2, `convert`'s form), and *CSV: a row every* in the channels panel makes *Save the lines as CSV* write a row at each such interval instead of where a line changes (as `convert --every`). Its values are `convert`'s to the bit: the recording's analog samples in f64 as shown (the samples kept as the file has them besides those shown, when f32 cannot hold them), and the math lines worked out again from them in f64 by the same code (the lines drawn are f32); for a recording of one part over its whole length, under the time base of the recording, the two files are the same. The measurements table times an analog line's rise and fall between two levels: shares of its range in the stretch measured (10 % and 90 % by default), shares of its vertical scale as its lane shows it (*% of the scale shown*: the range set, else its data's least and most), or values; those of every line, or an analog line's own (*Levels of*: the line; or typed in the line's *Levels* row of the table: `10..90%` of the range, `10..90% view` of the scale shown, `0.2..0.8` values, empty for every line's). With a run open on a recording that keeps verdicts of its own, the run panel shows them beside the run's, by section and check, those that differ first (*Beside the recording's verdicts*); a click on a row shows its section (the run's on this recording, else the recording's verdict). The measurements' quantities shown, pass / fail limits and levels are kept in the recording too (`view/measures.json`, [file format](wireskein-format.md) §5.7). A recording opened beside the main one (compared) shows an analog line as the main one's line of the same name is shown: its probe, offset, unit and vertical scale. An analog line's *Threshold* in the channels panel makes a digital line of it (`NAME_d`): one value, or `LO..HI` with hysteresis (high above HI, low below LO), in the unit it is shown in; analysis, the pattern search, the measurements and CSV read it as any line, a range written as a recording leaves it out. The lines picked in the channels panel move up or down a place together (▲ ▼ beside *Picked*). A row of the channels panel is dragged by its handle (↕) and dropped on another row: before it on its upper half, after it on its lower; a picked line takes all the picked lines with it, their order kept. The names beside the waves are dragged the same way (before the row let go on, its upper half, or after it, its lower; a picked line takes the picked lines with it), and Ctrl+click (⌘+click) on a name picks the line or lets it go, its name then in the accent colour: the lines picked are the same in the channels panel and beside the waves (`Command::PickChannels`, `Session::picked`, `rows_dropped`). A callout is a box of text over the waves with an arrow to a time on a line (Shift+M, *Add a callout here* in the waveform's menu or *Add a callout* in the markers panel: at the pointer, on the line under it), or to a range of it (*Add a callout over the selection* in the waveform's menu and the palette's `callout.add_range`, *Add one over the selection* in the markers panel: a band on the line, its ends marked, the arrow at its middle): a drag on its box moves the box, on its arrow's tip points it at another time and line (the box stays; a range keeps its length); a double click on its box changes its text there (Ctrl+Enter or a click elsewhere keeps it, Escape lets it go); the markers panel lists them (its colour to choose, the time or range to jump to, the line, ⟷ to point it at the selection, ↓ back at one time, the text to change, × to remove). They are kept with the markers (`view/callouts.json`, [file format](wireskein-format.md) §5.10; a change is unsaved as a marker's is) and cut with a range as markers' points. When the file of the recording open changes on its disk after it was read (another tool wrote it; the web app: the file on the server of `wireskein gui`, by its ETag), a bar says so: *Reload* (what is unsaved asked about first; the part and the view kept), *Keep this one* (not told again until it changes again), and *Read again when it changes*, which reads each change at once from then on (`file.auto_reload` in the palette and the desktop app's File menu; kept in the desktop app's settings and the web app's browser). A change read by itself with markers unsaved asks first; cancelled, it is not asked again for that change (the bar stays). *Math line* below the channels makes an analog line of others (`M1`, ... or a name typed): an expression of the analog lines by name, numbers, `+ - * /` and brackets on their values as shown (`P - N` a differential pair, `A0 * A1` a power, `A0 * 2.5 + 0.1`), its unit from theirs; its row in the panel shows the expression to change (empty: let go). The functions an expression may call, on the samples of the line it names first (`dt` seconds apart): `abs(x)`; `sqrt(x)` (not a number below 0; unit `√U`); `integ(x)` the running integral from the first sample by trapezoids (0 there, then the one before plus `(x[i-1] + x[i]) / 2 * dt`; a step with a value that is not a number adds nothing; unit `U·s`: a current's charge, a power's energy); `deriv(x)` the slope (`(x[i+1] - x[i-1]) / (2 * dt)`, one-sided at the two ends, not a number for one sample; unit `U/s`); `avg(x, W)` the mean of the last W seconds' samples, this one in (`max(1, floor(W / dt + 0.5))` samples, fewer at the start; from running sums, a value that is not a number making every window it is in not a number). They take any expression (`integ(abs(I))`, `avg(P - N, 1e-3)`). Every step is in 64-bit floats in the order written here, the same in the apps (stored as 32-bit to draw) and in `convert OUT.csv` of both command lines (each value written as Python's `repr` of the 64-bit one, `nan` not a number), so the two write the same text; a line on other times is read between its samples at the first line's (its times in ticks: the first sample's `t0_ticks` and the ticks between two `tick_hz / rate_hz`, each a 64-bit division of the two whole numbers). It is drawn, measured and written to CSV as any analog line, and a threshold can make a digital line of it. A view's channel layout is kept in the recording (`view/layout.json`, [file format](wireskein-format.md) §5.5, the derived lines with it), and so are the hints the analysis was steered with (`view/hints.json`, §5.6; as `--hint` takes them, [analysis format](analysis-format.md) §4.1). *Analyze the selection only* (the analysis panel, the waveform's menu, the palette) reads that range of the part alone (the lines' changes outside it left out, their levels held), again on *Analyze again*, until *Analyze all of the part*; the range is kept with the recording when its markers are saved (`view/analysis.json`, [file format](wireskein-format.md) §5.9) and read again when the part is opened. From either, the analysis of the part shown can be exported as `wireskein analyze --mode all` writes it, and its annotation rows kept in the file as `wireskein annotate --save` writes them.

### 7.1 The desktop app's automation API (P)

Another program or an AI agent on the same computer reads what the desktop app shows and drives it with the core's own commands, over HTTP on 127.0.0.1. It is provisional: its paths and answers may change before or after 1.0 (`api` in the answers says which version is served).

**Turning it on.** `wireskein-gui --listen` (`--port N`: the port; any free one by default), or File → "Serve the local API" (kept on in gui.json). Each start makes a new token and writes `{"app", "api", "url", "port", "token", "pid"}` to `gui-remote.json` beside gui.json (`--listen-file PATH`, or `WIRESKEIN_GUI_REMOTE`, for another place), a file only the user can read; the file is taken away when the app stops serving. The status line says where it serves.

**What is let in.** The socket listens on 127.0.0.1 only. A request needs the token (`Authorization: Bearer TOKEN`, or `X-WireSkein-Token: TOKEN`), a `Host` of `127.0.0.1:PORT` or `localhost:PORT`, and neither `Origin` nor a `Sec-Fetch-Site` other than `none`: a page in a browser is refused (the API answers no CORS), so that another web site cannot reach it, through a name of its own or otherwise. Bodies up to 64 MiB. Answers are JSON; an error is `{"ok": false, "error": MESSAGE}` with 400 (a request not understood), 401 (no token), 403 (a Host, an Origin), 404, 422 (a command refused by the core: what was done before it in `done`).

**The tabs.** Every path below takes `?tab=I` (an index of `GET /api/tabs`; the tab in front by default).

| Request | Answer |
| --- | --- |
| `GET /api/info` | `{"app", "wireskein", "api", "tabs", "front", "lang"}` |
| `GET /api/tabs` | each tab: `index`, `key`, `title`, `name`, `recording`, `file`, `front`, `busy`, `unsaved`, `window` (in a window of tabs of its own), `window_id` (that window's key; several tabs can share one) |
| `POST /api/tab` | `{"new": true}`, `{"switch": I}` (a tab in a window of its own comes back into the main one), `{"close": I}` (something unsaved: the app's question waits in that tab), `{"rename": I, "name": S}`, `{"move": I, "to": J}`, `{"detach": I}` (in a window of its own; the one in front: another comes to the front, a new empty one when none is left), `{"detach": I, "window": W}` (into window `W`, a `window_id`, shown there), `{"attach": I}` (back into the main window); the tabs |
| `POST /api/open` | `{"path": FILE, "wait": true}`: a recording or a run opened as the app opens one (a tab of its own unless the one in front is empty); with `wait`, answered once it is read and analysed |
| `GET /api/state` | the recording (`title`, `file`, `part`, `parts`, `ticks`, `tick_hz`, `seconds`, `lines`, `analog`), the time base, the view (`focused` and every view's `from` / `to`, `text` as the span field writes it), the cursors (`a`, `b`, `delta_s`), the selection, the markers, the item chosen, the search's and the pattern's hits, the measurements' setup and failures, the analysis, the hints, the lists, the jobs, `busy`, `unsaved`, a question waiting (`confirm`), the last error |
| `GET /api/claims` | the analysis's claims: `index`, `title`, `protocol`, `verdict`, `score`, `roles`, `bus`, `params`, `hidden`, `confidence`, `layers` (`index`, `name`, `rows`, `columns`); `relations` |
| `GET /api/rows?claim=C&layer=L&t0=&t1=&first=&count=` | a layer's rows over ticks [t0, t1) (or `from` / `to` as times on the time base: `1ms`), `first` and `count` (1000 by default, 100 000 at most) of them: `row`, `t0`, `t1`, `s0`, `s1`, `label`, `status`, `text`, `fields`; `total` |
| `GET /api/rows?list=ID&first=&count=` | a results list's rows as it shows them (filtered and sorted): `columns`, `rows` (`cells`, `status`, `hit`, `selected`), `total` |
| `GET /api/measure?scope=view\|selection\|whole` (or `t0` / `t1`, `from` / `to`; `lines=A,B`) | the measurements of a range worked out at once, in SI units (seconds, hertz, shares 0 to 1, the channel's unit): each line's `values` by quantity (`period` etc. with `n`, `min`, `mean`, `max`, `sd`), the limits set checked (`checks`) and their failures (`fails`, each with its ticks) |
| `GET /api/periods`, `GET /api/delays?first=&count=`, `GET /api/pattern` | what those panels show: every period's statistics and histogram, the delays (with their rows as `[from, to]` ticks), the pattern, its stages and hits |
| `GET /api/commands` | the catalogue: `id`, `en`, `ja`, `keys` |
| `GET /api/export?table=measures\|limit_fails\|periods\|delays\|pattern\|terminal&format=csv\|json` (`term=ID` for a terminal) | a tool's table as text: `name`, `mime`, `text` (the command `ExportTool` gives the same); CSV columns: the measurements' `line`, `kind`, `quantity`, `unit`, `value`, `n`, `min`, `mean`, `max`, `sd`, `limit_min`, `limit_max`, `checked`, `failed`, `verdict`; the others their times in seconds on the time base (`_s`) beside the ticks |
| `GET /api/screenshot?view=ID&t0=&t1=&width=&height=&scale=` | a waveform view drawn as PNG (`image/png`): the focused view as shown unless `view`, a range (`t0` / `t1` ticks or `from` / `to` times), a size in points (`width` / `height`; as drawn now, else 1200 × 600) or pixels a point (`scale`, 0.5–4; the window's) is given. The app draws it on its own (egui on the CPU), from the tab's own state, so it works while the window is hidden or minimised, and for a tab behind or in a window of its own; the user's views stay as they are. 409 with no recording open |
| `GET /api/events?since=N&kinds=a,b&timeout=S` | what changed, waited for (a long poll, 30 s by default, 300 at most): `{"events": [...], "next": N}` (ask from `next` again; without `since`, from now). Each event: `id`, `time` (Unix seconds), `kind`, `tab` / `key` for a tab's, and its own fields: `opened` (`recording`, `file`, `ticks`, `tick_hz`, `part`), `closed`, `analysis` (`claims`, `origin`, `error`), `jobs` (each job's `progress`, at most every 0.25 s), `jobs_done`, `capture` (`state`, `fraction`, `elapsed_s`, `bytes`, `losses`, at most every 0.25 s), `capture_end` (`state` done / failed, `lost`, `error`, `saved`), `marker` (`id`, `name`, `at`, `end`), `marker_removed`, `view` (the focused view moved: `view`, `from`, `to`, `text`; at most every 0.25 s, its last place once still), `confirm` (a question waits: `reason`, `title`), `error`, `tabs` (added, closed, moved, put in a window, the one in front: `front`, `tabs`). The last 2000 are kept. With `Accept: text/event-stream` (or `?stream=1`): server-sent events instead (`id`, `event` = the kind, `data` = the JSON; `Last-Event-ID` resumes; a comment every 15 s), until the client goes or the app stops serving |
| `GET /api/buses` | the buses whose value a pattern or a limit can read: `source` (`{"Parallel": NAME}` a bus of the channels, `{"Words": {"claim", "layer", "field"}}` an analysis's layer's values), `label` |
| `POST /api/command` | a command as the core's JSON (`"ZoomIn"`, `{"ShowRange": {"t0": 0, "t1": 1000}}`), a list of them (applied in turn), or `{"command": C, "wait": true, "timeout": SECONDS, "save_to": PATH}`. The answer: `{"ok": true, "outcomes": [...]}`, each `{"kind": "none"}`, `{"kind": "text", "name", "mime", "text"}` (an export), `{"kind": "file", "name", "mime", "size"}` (a recording with its markers) or `{"kind": "ui", "action"}` (done by the app: a panel brought forward); `save_to` writes a text or a file there. With `wait`, answered once the tab's jobs are done (600 s at most), with what they made (`deliveries`: an exported analysis's text) |

The commands are those the app's own buttons and keys give (crates/wireskein-view `Command`, serde's JSON: a variant without fields as its name, one with fields as `{"Name": {...}}`, one with a value as `{"Name": value}`). Some: `{"OpenPath": {"path": "a.wireskein", "part": 0}}`, `{"ViewTimeText": "1ms..2ms"}`, `{"AddMarker": {"t": 1500, "name": "here"}}`, `{"SetCursor": {"which": "A", "t": 1000}}`, `{"SelectRange": {"t0": 0, "t1": 5000}}`, `{"Analyze": {"hints": {"reject": [{"protocol": "spi", "lines": ["D0", "D1"]}]}}}`, `{"Search": "nack"}`, `{"Measure": {"LimitText": {"line": "clk", "quantity": "period", "min": "", "max": "21us"}}}`, `{"Delays": {"From": {"line": "data", "edge": "Any"}}}`, `{"Pattern": {"BusText": {"stage": null, "source": {"Parallel": "AB"}, "text": "0x10..0x1f"}}}` (a bus's value asked of the pattern: equal `0x50`, not `!=5`, inside `0x10..0x1f`, outside `!16..31`), `{"Measure": {"Bus": {"source": {"Words": {"claim": 0, "layer": 1, "field": null}}, "on": true}}}` (a bus's value a row of the measurements, its quantity `value` limited as any other), `{"ExportTool": {"table": "Measures", "format": "Csv"}}` (`LimitFails`, `Periods`, `Delays`, `PatternHits`, `{"Terminal": ID}`), `{"SetBands": {"kind": "Pattern", "on": false}}` (the bands drawn under the ruler: `Limits`, `Pattern`, `Delays`; the state's `bands`), `"ExportAnalysis"`, `"SaveMarkers"`, `{"Unsaved": "Discard"}` (the answer to a question waiting).

```sh
F=~/.config/wireskein/gui-remote.json          # %APPDATA%\wireskein\ on Windows
URL=$(jq -r .url "$F"); TOKEN=$(jq -r .token "$F")
curl -s -H "Authorization: Bearer $TOKEN" "$URL/api/state" | jq .view
curl -s -H "Authorization: Bearer $TOKEN" -d '{"ShowRange": {"t0": 0, "t1": 100000}}' "$URL/api/command"
curl -s -H "Authorization: Bearer $TOKEN" -d '{"command": {"Analyze": {"hints": {}}}, "wait": true}' "$URL/api/command"
curl -s -H "Authorization: Bearer $TOKEN" "$URL/api/rows?claim=0&layer=1&from=1ms&to=2ms" | jq '.rows[].text'
curl -s -H "Authorization: Bearer $TOKEN" "$URL/api/measure?scope=whole&lines=clk" | jq '.lines[0].values.period'
curl -s -H "Authorization: Bearer $TOKEN" -d '{"command": "ExportAnalysis", "wait": true, "save_to": "/tmp/a.json"}' "$URL/api/command"
curl -s -H "Authorization: Bearer $TOKEN" "$URL/api/screenshot?from=1ms&to=2ms&width=1200&height=500" -o view.png
curl -sN -H "Authorization: Bearer $TOKEN" -H "Accept: text/event-stream" "$URL/api/events"
```

From Python (standard library only): `wireskein.gui_remote`.

```python
from wireskein.gui_remote import connect
app = connect()                      # the token file's URL and token
app.command({"ShowRange": {"t0": 0, "t1": 100000}})
print(app.state()["cursors"])
app.command({"Analyze": {"hints": {}}}, wait=True)
for c in app.claims()["claims"]:
    print(c["title"], c["verdict"])
print(app.measure(scope="whole", lines=["clk"])["lines"][0]["values"]["frequency"])
open("view.png", "wb").write(app.screenshot(start="1ms", end="2ms", width=1200, height=500))
for e in app.watch(kinds=["analysis", "capture_end"]):     # long polls, for ever (until=S: that long)
    print(e["kind"], e["tab"])
```

**The web app** cannot serve (a page in a browser), but gives scripts in the page the same API as `window.wireskein` (provisional, `api` 1): a browser's console, a test driver (Puppeteer, Playwright) or an extension reaches it there. The requests about a session are answered by the core in the tab's worker, so their answers are the desktop's (`/api/state`, `/api/claims`, `/api/rows`, `/api/measure`, `/api/periods`, `/api/delays`, `/api/pattern`, `/api/commands`, `/api/export`, `/api/buses`, `POST /api/command` with `wait`; no `save_to`: a page has no paths); the screen answers `/api/info` (`app` `wireskein-web`), `/api/tabs` (`key` and `window` aside, as above), `POST /api/tab` (`new`, `switch`, `close`, `rename`, `move`, `detach`: a recording opened by URL in a new window), `POST /api/open` (`{"url": URL}`: fetched), `/api/screenshot` (the same parameters; the core draws a view of its own and the page paints it on a 2D canvas: no GPU, a tab behind or a hidden page too; the body a PNG `Blob`) and `/api/events` (the same kinds, `tabs` the screen's; kept 2000; no SSE: `on` in its place). `request(method, path, {query, body, tab})` answers `{status, body}`; besides it `info()`, `tabs()`, `state(tab)`, `claims(tab)`, `rows(query, tab)`, `measure(query, tab)`, `commands()`, `command(c, {wait, timeout, tab})`, `open(url | File)`, `screenshot({tab, view, t0, t1, from, to, width, height, scale})`, `saveScreenshot(ask, name)` (a download), `events({since, kinds, timeout})` and `on(kind | "*", f)` (returns its stop) give the body, or throw the error. Every event is also dispatched on `window` as a `wireskein-event` (`detail`: the event). The panel's "Save as PNG" draws the same way. `wireskein gui`'s server API is the web app's own (above), not this.

```js
const st = await wireskein.state();
await wireskein.command({ Analyze: { hints: {} } }, { wait: true });
wireskein.on('marker', (e) => console.log(e.name, e.at.label));
const png = await wireskein.screenshot({ from: '1ms', to: '2ms', width: 1200, height: 500 });
```

### 7.2 The MCP server (P)

`wireskein mcp` is a server of the Model Context Protocol on stdio (JSON-RPC 2.0, a message a line; standard library only): an AI agent's client (Claude Code, Claude Desktop, an IDE) starts it and calls its tools. The `gui_` tools talk to the desktop app over §7.1's API, through the token file (`--file PATH`; by default `gui-remote.json` beside gui.json, or `WIRESKEIN_GUI_REMOTE`), connected at the first such call: start the app with `wireskein-gui --listen` (or File → "Serve the local API") first; without it they answer an error that says so. `analyze_file` and `decode_file` work without the app: they run `wireskein analyze` / `wireskein decode` and give their documents (`wireskein-analysis/1`), summarised by default. It is provisional: the tools, their inputs and answers may change.

`wireskein mcp [--file PATH] [--timeout S]` (`--timeout`: seconds a request to the app may take, 30 by default; a command that waits has its own). `python -m wireskein.mcp` is the same without the command line's other imports. Answers go to stdout only, messages to stderr.

| Tool | What it does |
| --- | --- |
| `gui_tabs` | The app's tabs (index, title, recording, file, front, busy, unsaved) and the app |
| `gui_open` | A recording or a run opened as the app opens one (`path`, `wait`) |
| `gui_tab` | A tab new, brought forward, closed, renamed, moved, put in a window of its own or back (`action`: `new`, `switch`, `close`, `rename`, `move`, `detach`, `attach`; `index`, `name`, `to`) |
| `gui_state` | What the tab shows: the recording, the view, the cursors, the selection, the markers, ... (`fields` picks keys) |
| `gui_claims` | The analysis's claims with their layers |
| `gui_rows` | A claim's layer's rows in a range (`claim`, `layer`, `t0` / `t1` ticks or `from` / `to` times, `first`, `count`), or a results list's (`list_id`) |
| `gui_measure` | The measurements of a range (`scope`, or `t0` / `t1`, `from` / `to`; `lines`), with the limits checked |
| `gui_set_limit` | A pass / fail limit typed in its unit (`line`, `quantity`, `min`, `max`; both empty: none), then the line measured |
| `gui_periods`, `gui_delays`, `gui_pattern` | Every period, the delay between two lines, the pattern search: their commands applied first (`setup`; `run` searches), then what the panel shows |
| `gui_command` | Any core command as JSON, or a list (`command`, `wait`, `timeout`, `save_to`) |
| `gui_commands` | The catalogue of commands (`query` filters) |
| `gui_screenshot` | A waveform view as an image (MCP image content, PNG): as shown, or `view`, `t0` / `t1` or `from` / `to`, `width` / `height`, `scale`; `save_to` writes it too. Works while the app's window is hidden or minimised |
| `gui_wait_event` | The app's events (§7.1's `/api/events`), waited for up to `timeout` seconds (`kinds`, `since`): `events`, `next`, `timeout` |
| `gui_analyze` | The part analysed again with hints (`hints`, as `--hint` takes them), waited for; the claims |
| `gui_marker` | A marker at a tick or a time, a span with `t1` / `end`; `name`, `note`, `save` |
| `gui_note` | A note appended to the recording's log |
| `gui_export` | A table as CSV or JSON (`what`: `measures`, `limit_fails`, `periods`, `delays`, `pattern`, `terminal` with `term`, `list` with `list_id`; or `analysis`); its text, or `save_to` |
| `analyze_file` | `wireskein analyze` on a file, without the app (`path`, `hints`, `mode`, `part`, `window`, `pins`, `depth`; `detail` `summary` / `full`, `max_items`, `out`) |
| `decode_file` | `wireskein decode` on a file with a spec (`path`, `spec`; as above) |

Every `gui_` tool but `gui_tabs`, `gui_open`, `gui_tab`, `gui_commands` and `gui_wait_event` takes `tab` (an index of `gui_tabs`; the tab in front by default). Times are ticks of the part, or times typed from the part's start (`"1.5ms"`).

The server declares the `logging` capability: a client that sets its level to `info` or below (`logging/setLevel`) gets the app's events as `notifications/message` (`logger` `wireskein.events`, `data` the event) as they come, from a thread of the server's own; a level above `info` stops them. A client that does not uses `gui_wait_event`.

It also declares `resources` (with `subscribe` and `listChanged`), `completions` and `prompts` (with `listChanged`, as `tools`). The resources are what an agent's client may read or attach without a tool call:

| Resource | What it holds |
| --- | --- |
| `wireskein://app/tabs` | The app's tabs and the app, as `gui_tabs` (JSON) |
| `wireskein://app/tab/{tab}/state`, `.../claims` | A tab's state and claims, as `gui_state` / `gui_claims` (JSON) |
| `wireskein://app/tab/{tab}/screenshot` | A tab's waveform as shown (PNG, a `blob`) |
| `wireskein://file/survey{?path}` | A file read once without the app: how each line moves (`wireskein survey --json`, 20 bins, shortened) |
| `wireskein://file/analysis{?path,mode}` | A file analysed without the app (`mode` `final` or `all`), as `analyze_file`'s summary; kept while the file's size and modification time stay |

`resources/list` gives `wireskein://app/tabs` and, while the app answers (in 3 s), each tab's three and the survey and analysis of each tab's file; `resources/templates/list` gives the five as URI templates (RFC 6570; `path` percent-encoded, absolute or relative to the server's working directory). A URI it does not know is error -32002 (`data.uri`); one it could not read (no app, no such file, the analysis failed) -32603 with the reason.

A client may subscribe to any of the resources (`resources/subscribe` / `resources/unsubscribe` with `uri`; one it does not know: -32002). A tab's resources and the tabs are told changed by the app's events (§7.1, followed from a thread of the server's own while something needs them) as `notifications/resources/updated` (`params.uri`): a tab's `state` on opened / closed / a marker added or taken away / the view moved / a capture's end, its `claims` on an analysis too, its `screenshot` on all of those, `wireskein://app/tabs` on a tab opened, closed or moved; a file's survey and analysis when the file changes on the disk (its time and size looked at every 2 s). Once the client has sent `notifications/initialized`, `notifications/resources/list_changed` tells that the list changed (a tab opened, closed or moved). The tools and prompts are listed by whether the app answers (`tools` and `prompts` declared with `listChanged`): the app's tools (`gui_*`) and the prompts that use them (`find_pattern`, `check_timing`) while it does, `analyze_file`, `decode_file` and `analyze_recording` always; `notifications/tools/list_changed` and `notifications/prompts/list_changed` tell when the app starts or stops answering (followed as the events are, asked again every 5 s while it does not). A tool not listed is called all the same (a `gui_*` one says to start the app). `completion/complete` completes the templates' and prompts' arguments as typed so far: `tab` (the app's tabs' indices), `path` (the tabs' files, then the directories and recordings, `.wireskein` / `.sr` / `.vcd`, on the disk), `mode` (`final`, `all`), a prompt's `quantity` and `lines` (the front tab's lines); 100 at most (`total`, `hasMore`); a template or prompt it does not know, or no `argument.name`: -32602.

The prompts (`prompts/list`, `prompts/get`; their arguments are strings) are a user message that walks an agent through a task with the tools above: `analyze_recording` (`path` or `tab`, `focus`: find the buses, read the traffic, look for what is wrong, mark the findings), `find_pattern` (`description`, required; `lines`, `path`, `tab`: levels and edges with `gui_pattern`, a decoded value in the rows, a timing; mark the hits) and `check_timing` (`line`, required; `quantity`, `min`, `max`, `path`, `tab`: measure, set the limit, read and mark the fails). A prompt it does not know, or a required argument left out: -32602.

Registering it in a client, e.g. a `mcpServers` configuration (Claude Desktop's `claude_desktop_config.json`, a project's `.mcp.json`):

```json
{"mcpServers": {"wireskein": {"command": "wireskein", "args": ["mcp"]}}}
```

or in Claude Code: `claude mcp add wireskein -- wireskein mcp`. Where `wireskein` is in a virtual environment, give its full path as `command`, or `python` with `["-m", "wireskein", "mcp"]`.
