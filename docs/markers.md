# Markers

[日本語](markers.ja.md)

Markers divide a long run or a test run into segments by experimental context (which test, which step). Segmenting is done in `src/wireskein/_engine/markers.py`, and the syntax definitions (dialects) are in `src/wireskein/decl/markers/*.toml`.

## 1. Heading style (default dialect `heading`)

```text
# test_pwm                 ← level 1: test
## duty=64                 ← level 2: step (one condition)
PWM 64                     ← non-marker line: event
PWM duty=64
##                         ← same level with no name: closes the step
## duty=128
...
#                          ← closes the test
```

| Rule | Contents |
| --- | --- |
| Level | The number of `#` at the start of the line. No depth limit (three levels — test, step, phase — is the guideline) |
| Closing | Closed by the next heading at the same or a higher level. A heading with no name (just `##`) only closes and does not create a new segment |
| Segment path | Heading names joined with `/` (e.g. `test_pwm/duty=64`) |
| Same name | When names collide under the same parent, the first keeps the name as is, and from the second on numbers are appended: `duty=64[1]`, `duty=64[2]`. The original string is kept |
| Parent and child | Selecting a parent segment covers the whole range including its children. Child headings appear as events inside the parent |
| Broken structure | A skipped level (`###` after `#`) and a close with no matching heading are recorded as "problems". They are not silently fixed. A segment still open when the run ends is closed at the end of the run |

Reasons:

- **The heading style was chosen because** it is human-readable, the segment tree is determined just by counting levels, and it can be written with the same intuition as Markdown.
- **Numbering starts from the second occurrence so that** adding a segment with the same name later does not change the paths of earlier segments (or the expectations attached to them).
- **Broken structure is reported as a problem because** when the structure breaks, a capture may be checked against another step's expectations. In verification (`wireskein verify`) it is NG (`markers`).

## 2. Non-marker lines are events

Lines that do not match the marker syntax (commands, responses, parameters) are kept inside the segment as timestamped events. This shows, per segment, "which command was sent where". Events are mainly for the GUI and are not included in CLI output by default (`wireskein analyze --events`, `wireskein segments --events`, `wireskein verify --json ... --log`).

## 3. Where markers go

### 3.1 PC-side log (test run)

`wireskein.runlog.Recorder` writes headings to the PC-side log (`run.json`). A capture is assigned to the segment that was open when it was taken ([Run format](run-format.md) §2.2).

In short tests where commands are sent over a debug line or another path and each step's capture is a single short shot, there is no place in the waveform to put markers. So the markers are kept on the PC side, in a form where **the DUT firmware does not need to change**.

When one long capture runs through several sections (the host changes the condition in each), the headings are put on the probe's clock too (`Recorder.use_clock`), and each section is cut out of the capture ([Run format](run-format.md) §2.4).

### 3.2 In the waveform (sent over UART)

In long runs, the DUT or a test tool sends marker lines over UART, and `wireskein segments` or `wireskein analyze --segment PATH` divides the run into segments.

- A segment runs from the moment the marker line finishes transmitting to the moment the closing line starts transmitting. The marker traffic itself is not part of the segment.
- When markers are sent over the same UART as commands, the DUT's command handling needs these rules:
  - Lines starting with `#` are discarded as comments, with no response and no echo.
  - Command lines do not start with `#`.

### 3.3 On the probe's clock (not sent)

Code running on the probe (checking a library, for instance) can keep marker lines with times on the probe's clock instead of sending them over a UART: nothing is delayed and no pin is needed. A capture's start is on the same clock, so each line is placed in the waveform (as precisely as the capture's `start_uncertainty_ns`). The rules for recording and verifying are in [Run format](run-format.md) §2.4.

## 4. Other dialects

Existing run syntaxes are read by adding a TOML dialect to `decl/markers/`. Besides `heading` (the action of the default dialect, §1), there are four line kinds.

| Kind | Meaning |
| --- | --- |
| `begin` | Opens a segment at that level (closes segments at the same or a deeper level) |
| `end` | Closes the nearest segment at the same level (matching name or number). A segment closed without an `end` is recorded as a problem |
| `point` | A segment that lasts until the next `point` at the same level, or the end of the parent |
| `attr` | Attaches a key and value to the innermost segment (as JSON if it parses as JSON) |

Example: a run that wraps each case in `CASE_BEGIN` / `CASE_END`, marks its steps with `PHASE` and its results with `RESULT`, as a TOML file in `decl/markers/`:

```toml
format = "wireskein-marker-dialect/1"

[dialect]
name = "cases"
levels = ["case", "phase"]

[[marker]]                       # CASE_BEGIN name ... CASE_END name encloses a case
pattern = '^CASE_BEGIN (?P<name>.+)$'
action = "begin"
level = "case"

[[marker]]
pattern = '^CASE_END (?P<name>.+)$'
action = "end"
level = "case"

[[marker]]                       # PHASE name: a section until the next PHASE or the case's end
pattern = '^PHASE (?P<name>\S+)'
action = "point"
level = "phase"

[[marker]]                       # RESULT: attributes of the innermost open segment
pattern = '^RESULT (?P<value>.+)$'
action = "attr"
key = "result"
```

## 5. In the apps

Both apps read the marker lines of a recording's UART buses with the marker dialects in use: a definitions directory's `markers/` chosen in the analysis settings, and those written in the app (*Written here*, a template from §4's example). As `wireskein --definitions DIR segments FILE` does, the stream is the UART bus and the dialect (WireSkein's `heading` among them) whose lines match the most, and its segments become layers of that bus, one a level (`my.cases case`, `heading 2`): each segment from the end of its marker line to the start of the one that closes it, its path as its text, its attributes after it, a problem in warn. Each dialect's row says which bus its segments are on, or the dialect the marker lines here are read with. Nothing is done while no dialect of yours is in use and no marker stream is chosen, and the segments are not in the analysis or the annotations the app writes out.

The analysis settings' *Marker segments* do what the command line's options do: the marker stream's line and dialect chosen (`--markers '{"pin", "dialect"}'`; each left to be found; once one is chosen WireSkein's headings are read even with no dialect of yours), the segments listed (indented by depth, a problem in warn), *Analyze* on one of them (`analyze --segment PATH`: the buses found over the whole part, their items only those within the segment, the segment shown), *Back to all of the part*, and *Write the segments out…* (`segments --results --events`, `NAME.segments.json`). The stream chosen and the segment analysed belong to the recording open (another starts without them) and are not kept in it. A dialect's name is its owner's and its own (`owner.name`), its patterns are Rust's `regex` (no look-around or back-references).
