# WireSkein for AI agents

[日本語](ai-guide.ja.md)

This guide is for an AI agent that uses WireSkein as a tool (a coding agent such as Claude Code, or any MCP client), and for the person who sets it up. Read it first: it says which way in to take, how to keep each answer small, which steps to follow for the usual tasks, and how to read what comes back without guessing. The people's guide to the command line and CI is [guide-advanced](guide-advanced.md); the contracts are [interface](interface.md), [analysis format](analysis-format.md) and [run format](run-format.md).

> **Status.** Provisional, as the interfaces it uses ([interface](interface.md) marks each S or P).

The sizes below were measured with the demo device (no hardware: UART, I2C and SPI on eight lines), recorded so:

```sh
wireskein capture --source 'demo:buses?lines=8' \
  --channels TX=D0,SCL=D1,SDA=D2,SCLK=D3,MOSI=D4,MISO=D5,CS=D6,RX=D7 --rate 10M --samples 1M -o buses.wireskein
```

`buses.wireskein` is 0.1 s; `buses1s.wireskein` the same at `--samples 10M` (1 s). Tokens are about a quarter of the bytes for text and JSON of this kind (more for JSON dense with numbers); read the bytes as the measure and the tokens as rough.

## 1. Which way in

| Way | When | What it costs |
| --- | --- | --- |
| The MCP server, `wireskein mcp` (or `wireskein-rs mcp`, without Python) | An agent with an MCP client. Files without the app (`summarize_file`, `analyze_file`, `decode_file`, `read_items`, `survey_file`, `verify_run`, `measure_file`) and recording (`list_devices`, `capture`); the desktop app's tab with it (`gui_*`) | The least: every answer is summarised and capped by default (`max_items`, `max_chars`) |
| The command line, `wireskein` / `wireskein-rs` | An agent with a shell, CI, scripts | Small when the output is narrowed (§2); a whole `--mode all` document is large. Exit codes and stderr's one-line summaries cost almost nothing |
| The desktop app's local API (`wireskein-gui --listen`, [interface](interface.md) §7.1) | A person is looking at the same recording, or the agent needs the app's tools (measurements, the pattern search, markers a person sees) | The state and the rows are paged; a screenshot costs the most |

Use the MCP server when the client has one; the command line otherwise. Use the desktop app only for what needs it: a person watching, the measurements table, the pattern search, markers to show.

### 1.1 Registering the MCP server

Claude Code:

```sh
claude mcp add wireskein -- wireskein mcp
```

A project's `.mcp.json` (also Claude Desktop's `claude_desktop_config.json`):

```json
{"mcpServers": {"wireskein": {"command": "wireskein", "args": ["mcp"]}}}
```

Where `wireskein` is in a virtual environment, give its full path as `command`, or `python` with `["-m", "wireskein", "mcp"]`. Without Python, give the full path of `wireskein-rs`, which comes with the desktop app: the same server. The `gui_*` tools appear while the desktop app serves its API (start it with `wireskein-gui --listen`, or Settings → "Automation API"); the file tools are there always. The server also offers the prompts `analyze_recording`, and while the app answers `find_pattern` and `check_timing`, and the resources `wireskein://file/survey{?path}` and `wireskein://file/analysis{?path,mode}` ([interface](interface.md) §7.2).

## 2. Saving tokens

### 2.1 The summary first

Every task starts with the summary: what the recording is, the buses found, how well they read, and the verdict. It is the same summary the desktop app shows, in four places:

| Where | Form |
| --- | --- |
| `wireskein summary FILE\|RUN_DIR...` | A few lines of text; `--json` the document below. Takes `--part K`, `--window FROM TO`, `--hint`, `--pins A,B`, `--threshold NAME=V` (an analog channel read as logic at V), and for a run `--allow-unchecked`. Several are read one after another (with `--json` one a line; one that cannot be read is said, the others go on, exit 1) |
| MCP `summarize_file` | `path`, and `part`, `window`, `hints`; a run's directory too. Answers the document below |
| MCP `gui_summary`, `GET /api/summary` | The same for a tab of the desktop app (`tab`) |

```
buses.wireskein: 0.1 s at 10 MS/s, 8 channels, complete
spi   confirmed  clk=SCLK cs=CS miso=MISO mosi=MOSI with SPI NOR flash  20 transfers, 0 errors
i2c   confirmed  scl=SCL sda=SDA  40 transactions, 0 errors
uart  confirmed  data=TX 115150 baud  20 lines, 0 errors
uart  confirmed  data=RX 57598 baud  20 lines, 0 errors
quality: the rate is enough for every clock, no noise, no line stopped
```

```json
{"format": "wireskein-summary/1",
 "recording": {"file": "buses.wireskein", "seconds": 0.1, "rate_hz": 10000000, "parts": 1,
               "channels": ["TX", "SCL", "SDA", "SCLK", "MOSI", "MISO", "CS", "RX"],
               "complete": true, "lost": []},
 "buses": [{"claim": 1, "protocol": "i2c", "roles": {"scl": "SCL", "sda": "SDA"},
            "verdict": "confirmed", "score": 1.0, "params": {},
            "items": {"transactions": 40}, "errors": 0, "unread": 0, "restored": 0}],
 "quality": {"undersampled": [], "noisy": [], "stopped": []},
 "verdict": null}
```

- `recording`: its length, rate, parts and channels, and `complete` / `lost` (a loss, §4.3).
- `buses[]`: each bus found, in the order of the analysis's claims (`claim` is its index, for `read_items` and `gui_rows`): its verdict and score, its settings (`params`: a UART's baud, an SPI mode), how many items its final layer holds (`items`: the layer the reading ends on, a UART's `lines`; the same in the app), `errors` (items read whose checks did not hold: a NACK where none was asked for, a framing error, a CRC), `unread` (stretches no frame read), `restored` (frames read with a lost clock restored); where parts on it are known by what they said, `devices`: `[{"device": "BME280", "address": 118}]` (no `address` on SPI; behind a switch such as a TCA9548A `behind`, `{"channel": 3, "switch": 112}`; the text says them after `with`: `SHT30 0x44 ch 3`); where values were read, `measured`, the last of each: `[{"name": "temperature", "value": 25.9, "unit": "°C", "device": "SHT4x", "address": 68}]` (the text: `last temperature 25.9 °C`); only where a UART's rate is near a usual one but off it, `off_usual`: `{"baud": 115200, "percent": -6.0}` (2 to 7.5 %, negative: slower; it is read well here, at the rate measured, and wrong or not at all by a receiver set to the usual one: a clock that is not what the firmware thinks); and, only where somebody did not answer, `no_answer`: `{"addr": [72]}`, the I2C addresses that never acknowledged (up to 3; more are a scan of the bus and are not listed), or `{"frames": 21}`, a CAN's frames when none was acknowledged (its sender is alone on the bus, or not heard). An unanswered bus is not in `errors`: it was read as it was. And, only where the analysis found something worth a look on the bus, `findings`: an entry for each kind, `{"kind": "clock_stretch", "level": "note", "count": 1, "first": 0.000355, "lines": ["SCL"]}` (`level`: the worst of them; `first`: where the first is, in seconds; the kinds: [the analysis document](analysis-format.md) §4.2, whose `findings` has each one's place). The text says them after `worth a look:`. Read these before the items: they are where a fault most likely is.
- `other_lines`: what each line in no bus does (`{"line": "SDA", "does": "still", "level": 0}`; [the analysis document](analysis-format.md) §4.3). The text says it under `in no bus:` after the buses, or under `no bus found`. Where that is `no bus found: no line moves`, look at the wires, the ground, the supply and the pull-ups before the analysis. A line that is `fast` wants a higher rate.
- `quality`: `undersampled` (`bus`, `clock`, `rate_hz`, `least_rate_hz`, `best_rate_hz`), `noisy` (`bus`, `line`, `share` of glitches or ringing), `stopped` (`bus`, `line`, `tick`: a line silent while the bus went on, or one oscillating).
- `verdict`: for a run's directory, the counts (`ok`, `ng`, `unchecked`, `measured`, `notices`) and `failed`, each result that fails as `path`, `check`, `capture`, `reason`; null for a recording.

About 1.2 KB (1,207 bytes) for this recording, and it does not grow with the recording's length: a bus is a line, whatever it carried. Read it, decide what to look at, then ask for only that (§2.2).

Two more things cost nothing and come first:

- **The exit code.** 0 done; 1 failed (a run with a result that fails, a limit that fails, a recording that lost data: its results written all the same); 2 a usage error ([interface](interface.md) §3). Branch on it before reading anything.
- **stderr's line per bus.** `analyze` and `decode` say how each bus read on stderr, a line each (252 bytes for the four buses here), with its verdict, the rate it needs when the rate was short, and the noise ([capturing](capturing.md) §1). A recording that lost data says `INCOMPLETE` there first. With `--out FILE` the document goes to the file and only `N bytes -> FILE` and these lines come back.

### 2.2 Narrowing the output

Measured on the demo's recordings (bytes on stdout; the MCP rows: bytes of the answer's text, the recording given by a relative path):

| Command | 0.1 s | 1 s | ≈ tokens (0.1 s) |
| --- | ---: | ---: | ---: |
| `analyze --mode all` | 70,031 | 699,092 | 17,500 |
| `analyze` (`--mode final`, the default) | 11,006 | 93,295 | 2,800 |
| `analyze --depth frames` | 15,033 | 139,081 | 3,800 |
| `analyze --depth transport` | 1,843 | 1,871 | 460 |
| `analyze --pins SCL,SDA` | 7,068 | 66,293 | 1,800 |
| `analyze --select i2c.transactions` | 7,068 | 66,293 | 1,800 |
| `analyze --select uart.lines` | 1,376 | 6,423 | 350 |
| `analyze --window 0 0.005` (one 5 ms scene) | 2,462 | 2,491 | 600 |
| `analyze --pins SCL,SDA --window 0 0.005` | 916 | 921 | 230 |
| `analyze ... \| jq -c '[.parts[].claims[] \| {protocol,verdict,score,roles}]'` | 357 | 357 | 90 |
| `analyze` stderr | 252 | 261 | 60 |
| `survey` (text) | 826 | 827 | 210 |
| `survey --json` (1000 bins, the default) | 22,656 | 23,942 | 5,700 |
| `survey --json --bins 10 --top 1` | 3,229 | 3,395 | 800 |
| `states` (every line) | 57,717 | 579,726 | 14,000 |
| `states --pin SCL` | 2,298 | 22,999 | 570 |
| `info` | 1,843 | 1,874 | 460 |
| MCP `analyze_file` (summary, `max_items` 20) | 8,747 | 8,786 | 2,200 |
| MCP `analyze_file`, `max_items: 3` | 3,220 | 3,259 | 800 |
| MCP `analyze_file`, `max_items: 0` | 2,267 | 2,306 | 570 |
| MCP `analyze_file`, `detail: "full"` | 12,673 | 105,590 | 3,200 |

What each choice does:

- **`--mode final`** (the default) gives each bus's final reading (text lines, transactions, transfers); **`--mode all`** adds every lower layer (characters, bits, frames) and the engine's evidence: six to seven times larger. Ask for `all` only to see why a reading came out as it did, and then with `--select` and `--window`.
- **`--depth`** stops the reading at a layer: `transport` (the bus's settings and how it read, no items: the size of a summary), `frames`, `protocol` (the default), `device` (device packs matched on each bus besides: on the demo the SPI flash's JEDEC id, 13,915 bytes).
- **`--select PROTOCOL.LAYER`** (wildcards: `i2c.*`, `*.final`) gives only those layers, and only the buses they name.
- **`--pins A,B`** reads only those lines; **`--window FROM TO`** (seconds from the part's start) only that time; **`--part K`** one part; **`--segment PATH`** one marker segment ([markers](markers.md)). A window's output is as large as what the window holds, whatever the recording's length.
- **`--hint`** narrows what is tried (`--hint uart`: 1,781 bytes here), never what is claimed: a reading still stands on its evidence ([analysis format](analysis-format.md) §4.1).
- **`decode --spec`** when the wiring is known: exactly those buses, no search (10,322 bytes for the I2C bus alone here, with every item and how it fits).
- **`survey`** reads a recording of any length once, with no decoding: how each line moves. Its text is under a kilobyte at any length; ask for `--json` with `--bins 10 --top 1`, not the default 1000 bins.
- **`states --pin P`**, never `states` over every line of a long recording: it lists every stretch.
- MCP: `analyze_file` answers a summary unless `detail: "full"`; `max_items` caps the items shown a layer (20 by default; 0 gives the counts only). Its size does not grow with the recording. `detail: "full"` is cut at `max_chars` (200,000 characters by default): write the document with `out` and read parts of it instead.

### 2.3 Reading items, a page at a time

When the summary shows where to look, read those items only:

- MCP `read_items`: `path`, `claim` (the summary's index), `layer` (the layer's name: `transactions`, `lines`; without it the one the summary's `items` counts), `from` / `to` (times from the part's start, `"1.5ms"`), `first`, `count` (50 by default), `fields` (keys to keep, e.g. `["s", "addr", "bytes", "acks"]`). Answers `{"total", "first", "items": [...]}`.
- With the desktop app: `gui_rows` (`claim`, `layer`, `from` / `to`, `first`, `count`: 200 by default through MCP, 1000 through `/api/rows`, 100,000 at most).
- On the command line: a window and a layer, picked with jq:

```sh
wireskein analyze buses.wireskein --select i2c.transactions --window 0 0.005 \
  | jq -c '.parts[0].claims[0].result.transactions[] | {s, addr, rw, bytes, acks}'
```

Page through a long layer with `first` and `count`; never ask for a whole layer of thousands of items to read a few.

### 2.4 jq: only the keys needed

Write a long document to a file once (`--out a.json`), then ask it questions:

```sh
jq -c '.capture | {complete, lost}' a.json                                  # was anything lost?
jq -c '[.parts[].claims[] | {protocol, verdict, score, roles}]' a.json      # the buses (359 bytes here)
jq -c '[.parts[].claims[] | {protocol, reading}]' a.json                    # how each read
jq -c '[.parts[].claims[] | select(.undersampled) | {protocol, undersampled}]' a.json
jq -c '[.results[] | select(.status != "ok") | {path, check, capture, reason}]' report.json   # a run's failures
```

`verify --json -` writes the JSON after the text lines on stdout: give it a file (`--json report.json`) to read it with jq.

### 2.5 The desktop app

- `gui_state` with `fields` (`["recording", "view", "cursors"]`): the whole state carries the markers, lists, jobs and every view.
- `gui_claims` before `gui_rows`: the claim's index and its layers' row counts.
- `gui_measure` with `lines` and a `scope`, not every line.
- `gui_wait_event` (`kinds`) to wait for a capture or an analysis, not `gui_state` polled.
- `gui_screenshot` last, and small. An image costs tokens by its size (Claude: about width × height / 750, so 1200 × 600 ≈ 960 tokens, 600 × 300 ≈ 240) and tells less than the rows: a byte's value, a time to the nanosecond and an error's reason are in the rows. Take one to show a person, or to see the shape of an analog line or a glitch the rows already point at, over that range only (`from` / `to`), and `save_to` when only a person needs it.

## 3. The usual tasks

### 3.1 A recording you do not know

1. `wireskein summary FILE` (MCP `summarize_file`). Check `complete` first: a loss is a failure (§4.3).
2. Every bus expected is there, and confirmed? Go on to 4. One is missing or `ambiguous`: 3.
3. Narrow it: `--hint` with the protocol, its baud or mode (`{"pins": {"TX": {"protocol": "uart", "baud": 115200}}}`), or, when the wiring is known, `decode --spec` with exactly those roles. If `quality.undersampled` names the bus, the rate is short: say the rate it needs (`least_rate_hz`, `best_rate_hz`) and capture again (§3.3); hints do not fix that.
4. Read what it says: `read_items` (or `analyze --select ... --window ...`), a page at a time, where the summary points (`findings` first, then `errors`, `unread`).
5. Report the buses with their settings, what the traffic does, each finding with its time, and what was not read (§4.4). With the desktop app, mark each finding (`gui_marker`, named, `line` the channel it is on) so a person can jump to it; on the command line, `wireskein note FILE TEXT` keeps it with the recording.

A line that carries no bus (an enable, an interrupt, a PWM): `states FILE --pin P` (its levels and waves, one line each), or `survey`.

### 3.2 A test that failed

1. `wireskein verify RUN_DIR` (MCP `verify_run`): exit 0 means every check passed; stop there. With `--quiet` (`verify_run`'s default) only the results that are not OK come back, with the summary line: 641 bytes of 1,411 on the demo run of 17 results, 4 of them NG (`python examples/demo_run.py` makes it, no hardware).
2. For each NG: its `reason` and `measured` (`--json report.json`, then the jq of §2.4). The reason often says it all (`duty 0.6999 vs 0.7529`, `bus not released at the end (SCL=1, SDA=0)`).
3. Look at that section only: `wireskein states RUN_DIR --section 'PATH*' --pin P` (457 bytes for the demo run's `*eeprom*` section with `--pin SCL --pin SDA`, 3,590 over its eight lines), and the capture it names: `summary` or `decode --spec` over the section's capture, `--window` around the time the reason gives.
4. Check the notices before blaming the device: `under_rate` (the check saw a length under 5 samples: its answer is not sure, and the rate to capture at is given) and `capture` results (a capture that lost data, no capture for the section) say the test, not the device, may be at fault.
5. Report each NG: the check, what was expected and measured, where, and whether the capture was good enough to say so. `wireskein verify RUN_DIR --mark` writes the verdicts and notices into the captures, so a person sees them in the viewer.

### 3.3 From the capture

1. The device: `wireskein capture --list` lists those the drivers see (`SOURCE<TAB>LABEL`). Without hardware, `demo:buses`.
2. The rate: at least 5 samples in the shortest high or low of the fastest clock (10 a period), 10 to be sure (a table by bus: [capturing](capturing.md); the reasons, its §2). Name the channels (`--channels NAME=ID,...`): the names are what every later answer uses.
3. `wireskein capture ... -o FILE`. Exit 1 with `INCOMPLETE` on stderr: data was lost; the file keeps what was taken but the capture failed (§4.3). Say so; do not analyse it as if it were whole. Exit 0: its summary lines are on stdout.
4. Then §3.1 on the file. A `quality.undersampled` there: capture again at `least_rate_hz` at least, up to the device's limit.

Over MCP the same steps are `list_devices`, then `capture` (`source`, `path`, `channels`, `rate`, `samples` or `duration`). Its answer already holds the summary, so go on from §3.1's step 2; `complete` false is the failed capture of step 3. `together` takes other devices at the same time (a meter or a power profiler beside the logic analyzer), each into a file of its own on the same time ([capturing](capturing.md) §6). Record only from a device the user means you to use, and never replace a recording without being asked (`overwrite`).

## 4. Reading the results

### 4.1 How sure a bus is

| `verdict` | Meaning | Say |
| --- | --- | --- |
| `confirmed` | The evidence carries it: the frames fit, their checks hold | It as read |
| `likely` | Probably so, but the evidence is thinner (few frames, a check under 95 %, a close rival) | "probably", with what would make it sure |
| `ambiguous` | More than one reading fits about as well | The candidates, not one picked |
| `named` | Too little was sent to tell it by; read as an SPI (or a JTAG) because its lines are named so, or the hint says so | What was read, and that only the names or the hint say so |
| `unknown-sync` | A synchronous bus whose protocol is not told | That a clocked bus is there, not what it is |
| (`decode`) `fit.claimed: false` | The roles given decode, but analyze would not have claimed them | The decode, and that the lines alone did not show it |

`score` is evidence, not correctness: a short recording scores low however right it is. `margin` is the distance to the next reading.

### 4.2 How well it read

- **`unread`**, `unread_edges`: stretches no frame read. They are not data; never fill them in.
- **`undersampled`**: a clock too fast for the rate (its high or low under 3 samples). Frames a clock short are read only where one reading is left; the rest are unread. It gives `least_rate_hz` and `best_rate_hz`: say them.
- **`restored`**, `repaired`: frames read with a lost clock restored, with glitch clocks dropped. They are readings with a caveat: count them apart.
- **`under_rate`** (a check's notice): the length the check judged was under 5 samples, or inside the probe's glitch filter. An OK or NG there is not sure; the rate to capture at is given.
- **`noisy`**, `glitch_share`, `ringing_share`: over 1 % of a line's changes are glitches or ringing: wiring, a reflection, a far ground ([capturing](capturing.md) §3).
- **`stopped`**, `oscillating`: a line silent while the bus went on, or swinging fast: a loose line or a stuck input, not traffic.
- **Unread** (`Unread` in the app's status): what was not decoded at all.

### 4.3 Data lost

A recording that lost data (`complete: false`, `lost` in the file and in the summary; `INCOMPLETE` on stderr from `capture`, `analyze`, `decode`, `survey` and `summary`, with exit 1, and in `info`'s text) is a failed capture. What was taken is kept and still analysed, for reference: report the losses first, where they are (`after_part`), and that what follows covers only what was taken. A test run's capture that lost data is NG by itself (`check: "capture"`).

### 4.4 What was not read

Say it plainly: "SPI read 20 transfers; 3 stretches on MISO were not read (ticks ...); the rate is short for the 10 MHz clock (capture at 50 MS/s at least)". Do not guess a byte from the waveform, a protocol from a line's look, or a cause the evidence does not show. When asked to say more than was read, say what would read it: a higher rate, a hint, the wiring. A bus `decode_file` was given and did not read may have `reads_as`: what its lines do read as (SCL and SDA swapped, another baud). Correct the spec by it and say so.

## 5. What not to do

- Read a whole `--mode all` document, or `states` over every line, into the context: 66 KB for 0.1 s of the demo, 660 KB for a second. Summary first, then a window and a layer.
- Read samples or every edge to decode a bus yourself: WireSkein's reading carries its checks; yours does not.
- Look at waveforms as pictures, several of them, to find something: the rows and the summary say it in fewer tokens and exactly. One small screenshot to show a person.
- Poll `gui_state` in a loop: wait with `gui_wait_event`.
- Take `likely` as `confirmed`, `score` as correctness, or a bus missing from the claims as absent (it may be short, undersampled or noisy: the summary's `quality` says which).
- Go on past a loss as if the recording were whole, or past exit 1 without reading why.
- Write paths of your own machine into notes, markers or reports kept with a recording.

## 6. A cheat sheet for an agent's instructions

To paste into `CLAUDE.md`, `AGENTS.md` or a system prompt:

```markdown
## WireSkein (logic captures)
- Start with the summary: `wireskein summary FILE|RUN_DIR` (MCP: summarize_file). Check `complete` first: a loss
  (INCOMPLETE, exit 1) is a failed capture; report it before anything read from it.
- Exit codes: 0 ok, 1 failed (NG / unchecked, limit failed, data lost; results still written), 2 usage. Branch on them.
- analyze/decode print one line per bus on stderr: read those before any JSON. `--out FILE` keeps stdout small.
- Narrow, never dump: `--select proto.layer`, `--window FROM TO` (s), `--pins A,B`, `--part K`, `--depth transport`.
  `--mode all` (6x larger) only to see why, and narrowed. Known wiring: `decode --spec`.
- Items a page at a time: MCP read_items (claim, layer, from/to, first, count, fields) / gui_rows; CLI + jq -c.
- MCP analyze_file: summary by default; max_items 0..3 for counts; detail full only with `out` to a file.
- Tests: `wireskein verify RUN --quiet`; NG -> reason/measured (`--json r.json` + jq), then
  `states RUN --section 'PATH*'` and the section's capture with --window.
- Verdicts: confirmed = as read; likely = say "probably"; ambiguous = give the candidates. score is not correctness.
- unread = not data, never fill in. undersampled / under_rate = rate too low: give least_rate_hz/best_rate_hz.
  restored = read with a lost clock restored (count apart). noisy / stopped = wiring.
  off_usual = a UART 2-7.5 % off the rate meant (`params.baud` is the measured one): suspect the sender's clock.
  no_answer = nobody acknowledged (I2C addr, CAN frames): a part missing, unpowered, or its address or speed wrong.
- Desktop app: gui_state with fields, gui_wait_event (no polling), gui_screenshot last, small, one range.
- Never: whole documents into context, decoding samples yourself, many screenshots, guessing what was not read.
```
