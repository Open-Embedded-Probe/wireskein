# Design decisions and reasons

[日本語](design.ja.md)

This document collects the decisions made for the implementation, with their reasons. The rules for the file format and the run format are in [File format](wireskein-format.md) and [Run format](run-format.md).

## 1. Versions and compatibility

- **Until version 1, incompatible changes are allowed. Backward compatibility is not considered.** There is no path for reading files in old formats, and no aliases for old names. Every format is number 1 until the first release, also through incompatible changes; from then on an incompatible change raises it. Unknown numbers are rejected with a clear error.
  - Reason: so that mistakes in the formats and the API can be fixed now, before version 1. Silently reading an old format would misinterpret keys whose meaning has changed.

## 2. Implementation language and location

- **The file format, the run format and the analysis format are language-independent specifications.** Other implementations may read and write them as long as they are compatible.
- **The core is Rust, in this repository (`crates/`), built into the Python package's wheels** (`wireskein._core`; abi3 for CPython 3.11 and later, built for Linux x86_64 and aarch64, macOS arm64 (Intel Macs are not supported) and Windows x86_64, elsewhere from the sdist with a Rust toolchain). The analysis is the Rust engine's by default; the Python engine stays to compare the two and as a way out (`WIRESKEIN_ENGINE=python`, `wireskein/_engines.py`).
  - Reason: one core serves the app, the web (wasm) and Python (PyO3); one repository and one version keep the implementations and the specifications from drifting apart. The Rust engine has to read as well as the Python one or better on the bench, not the same byte for byte.
  - Python keeps the public API (`capture`, `runlog`, `verify`, `decode`, `sources`) and its output formats. Run logging and saving (`wireskein.runlog`, `wireskein.capture`) work with the standard library only, so that test scripts can import them as they are.
  - TOML expressions are not defined as "Python eval" (they are a restricted syntax, §3.2), so every implementation reads the same definitions.
- **numba is not used.** Tried on the Python engine (2026-11-18): rewriting the hot loops into numpy array operations gave most of the speed (a long RVSWD analysis 13–28 % faster); numba added about 4 % more, against about 190 MB of dependencies, a compile on the first call, an upper bound on numpy, no macOS x86_64 wheel, and a second way of writing the kernels where it helps most.

## 3. Decoding (`wireskein analyze`)

### 3.1 Stage structure

An unknown run is read through the following stages (`src/wireskein/_engine/staged.py`).

```text
Edges
 └ Common survey: idle, bit time, character length, local clock period, bursts, pin-to-pin correlation, CS-like boundaries
    └ Pin classification (static pins excluded) → pin groups (clock + highly correlated pins + select line / single pin)
       ├ Synchronous: SyncBits → Frames (CS / START・STOP / gaps) → Words → I²C, SPI, RVSWD, SWD, unknown synchronous serial
       ├ Asynchronous: RateBlocks (blocks per bit time) → Chars (with breaks) → UART, LIN, DMX512
       │    └ Timestamped bytes → lines, NMEA, Modbus RTU, markers / TX・RX pairs → SCPI
       ├ Pulse: PulseSymbols → SWIO
       └ The lone line itself (pulse widths): RGB LED (WS2812 and its kind), 1-Wire, IR (NEC, experimental)
                    RVSWD・SWIO → DMI → RISC-V Debug Module
```

Decisions and reasons:

- **Frequency, bit count and pin correlation are estimated in the common survey, not in the protocol analyzers.** Each analyzer does not repeat the same estimation; analyzers do not touch edges and receive typed streams (SyncBits, Chars, etc.). Adding a protocol only requires writing how to delimit and how to interpret.
- **Protocols of one line told by pulse widths read the line itself** (`_engine/pulsecode.py`, `analyzers/pulse.py`): how widths are split (a bit's 0 and 1, resets, a carrier's bursts) differs per protocol, so it is no shared stage. Lines the survey calls clocks (an LED chain, a carrier) are read too.
- **A stage is split out when it reduces later processing or has two or more users.** A stage that does neither is merged. For example, RateBlocks → Chars is kept separate because UART, LIN and DMX512 share it.
- **What a stage cannot decide is passed down as sibling candidates.** The sampling edge, the glitch-filter width, the frame-delimiting threshold and similar choices are not fixed to one option; views for both are built, and the score from the plugin checks selects one. Fixing one choice in an early stage can lose the correct answer.
- **Clocked protocols are not split on rate changes. UART is.** Protocols that sample bits on clock edges do not depend on frequency, so a rate change is only kept as an annotation. UART has no clock, so it is split into blocks per bit time before reading (for example, writes that raise the rate midway).
- **Timing estimation does not depend on frequency.** Clock-likeness, burst boundaries and phase between pins are measured as ratios to the neighboring intervals, not to a period of the whole run.
- **A pair of lines is measured twice and the better kept: on the lines as they are, and on the clock's gated view** (every line's changes closer than a quarter of the clock's period merged, `survey.gated_view`). The gate takes a noise's scatter (spikes, bounces) out of a data line's phase to its clock; the lines as they are keep a clock's real short pulses (an I2C clock a slow rise clipped short, a clock running four times as fast in some frames), which the gate would merge. The lines themselves are never rewritten for it.
  - Why: on the bench (2026-11-18, the suites of generated and real data) wrong confirmations fell from 110 to 49 and buses read rose from 4950 to 5050; the gate alone took them to 54 but read fewer slow-rising I2C buses and clocks changing rate.
- **Some stages can be swapped** (`_engine/methods.py`: preclean, pin classes, pair relation, a framed protocol's score, the verdict). By default they are the engine's own; within a `methods.use({...})` block another function takes a step's place (`contextvars`, no monkey-patching). The algorithm bench (`bench/`) measures the whole analysis with one trial step put in against the same analysis as it is. Not a public interface.
  - Why: whether an algorithm that wins on its stage's metric improves the whole analysis (which protocol, confirmed or not) is known only by measuring it inside the engine, before it is taken into the product.

### 3.2 How protocols are written

- **Protocols that are closed within one frame are written declaratively in TOML** (`src/wireskein/decl/*.toml`: I²C, SPI, RVSWD, SWD, CAN; the engine's own, not an extension point: [protocols](protocols.md) §5). Word width, bit order, field extraction, fixed values, length rules, repeated words, parity, CRC, bit stuffing and conditional fields can all be written. The same protocol is not also written in Python and kept twice.
  - Reason: definitions cover most common patterns without code, validation is mechanical, and other implementations can use the same definitions.
  - Expressions are limited to integer arithmetic, comparison, logic, the ternary operator and min/max. Loops and variables spanning frames are not included.
  - Searches that a definition cannot express (such as cutting RVSWD at its START and STOP, a STOP told by the clock held high longer than usual) are core processing called by name (`frame.reframe = "rvswd_stop"`). Exceptions are confined to the core and are not brought into definitions.
  - Scoring is shared in the interpreter; a definition selects evidence items with `[score]`. For example, SPI uses `count_frames`: each frame that matches the rules counts as one piece of evidence, and the probability that all k match by chance (for `8n`, (1/8)^k) is subtracted. This prevents a hypothesis in which a whole other bus fits into one CS window from tying with the true delimiting. I²C counts its transactions instead (`count = "binomial"`): of n transactions k fit the length rule; the fit above the rule's own chance times one minus the chance of k or more fitting by luck (a binomial tail), the ACK no check (a NACK is I²C as much as an ACK), times core terms named in `terms`: START / STOP clear of SCL's changes, the bus free between a STOP and the next START, no SCL over UM10204's fastest. A bus scan (addresses no one answers) and a capture of a few transactions are then confirmed by what they show.
- **Anything with state or syntax spanning frames is written in Python.** For example, the RISC-V Debug Module (abstract commands on top of DMI, and the program buffer run on what the wire shows) and SCPI.
- **A vendor's transport and the standard above it are kept apart.** RVSWD and SWIO are WCH's; the DMI accesses they carry and the Debug Module above are RISC-V's (`_engine/riscv_dm.py`), read the same whatever carries them.
- Embedded scripting languages (JS, Lua, WASM, etc.) are not adopted. TOML and Python are enough, and this avoids the cost of learning a third language.
- **What a user adds is tables (a definitions directory) and data in and out through the documented formats; there is no way in for code** ([Analyses of your own](extending.md)).
  - Reason: a table works the same in Rust, on the web and in Python. The ways in for code (`register_*`, entry points, `--plugin`) were used by no repository outside this one, and were taken out on 2026-11-24.

### 3.3 Verdicts

- **Confirmed / likely / ambiguous** (`confirmed` / `likely` / `ambiguous`) is decided by the score and the difference from second place (the margin). It is not decided by the top score alone.
  - The margin is measured against the best explanation that forbids hypotheses equivalent to the claim. Comparing only within the same set of lines makes the margin 0 for hypotheses that differ only in the presence of CS or in bit order.
- **Avoiding false confirmation is the top priority.** Holding back when a correct answer exists is more acceptable than a false confirmation.
  - The thresholds (confirmed at 0.85 with a margin of 0.15) were checked by calibration on the bench (2026-11-16, 2804 cases): the wrong confirmations were incomplete claims at high scores (a CS missed, a baud rate a few percent off), not a protocol mistaken, so raising the thresholds hardly helped, and lowering them confirmed wrong claims on the held-out real captures. What is fixed is the claim's content, not the threshold.
- **A claim whose contents were not read is not confirmed.** A reader that cuts frames before reading them (RVSWD:
  the clock's bursts between idles; I2C: START to STOP; UART: a character from its start bit; SPI: a select's windows,
  or the clock's bursts without one, a window the capture cuts left out) tells how many it cut, how many it read
  (fitting the protocol's frame: its length, a character's stop bit, SPI's whole bytes) and, where it measures them, the
  share of the bits in them its reading explains (`reading.framed`, `fit`, `bit_coverage`; I2C's: the share of SCL's
  clock pulses inside its frames: the clocks of a stretch where the capture lost the start and stop conditions - a
  probe's glitch filter locked - are in no frame and lower it, even when every frame it did cut fits); a reading of RISC-V DMI
  accesses (RVSWD, SWIO) tells too how many of the debugger's memory runs it checked and how many do not hold together
  (`dm_checked`, `dm_broken`: an Access Memory command with postincrement moves data1 on by its size each time it
  runs, and where the debugger writes or reads data1 again, the address must be where the accesses read leave it);
  a reading whose upper readings check its contents tells how many checks they made and how many failed
  (`upper_checked`, `upper_broken`: SD on SPI's CRC7 on the commands the card checks and CRC16 on its data blocks, a
  device pack's commands its table does not name and its CRCs - a bus's words that carry no check of their own, SPI's,
  are read wrong where the framing holds, a bit flipped by a bounce at the clock's edge).
  Under 95 % of any, the claim is at most likely, whatever its score. The lines can still score as the protocol while
  a clock lost between samples drops frames and misreads others past the frame's checks (a CH32L103 taken at 6.25
  MS/s: 48-91 % of its frames read, 6-80 % of its accesses right, confirmed before); what the capture shows of itself
  (noise, samples a bit) did not tell these apart, the bus's own count did. Frames are not alike: one unread burst
  carries 15 words of memory, one status read one word, so a few bursts lost leave the frames read at 98 % and a
  memory read 80 % whole; the Debug Module's own bookkeeping counts what the frames do not.
- **The amount of evidence is included in the score.** For each check, the "probability of passing by chance" is estimated and counted as its information content. This keeps a run with only a few frames from mistaking a chance match for confirmation.
- **Upper-layer support is returned to the lower layer, but absence of support is not penalized.** This lets raw binary with no upper layer still be confirmed.
  - The upper stage (text lines, NMEA, Modbus RTU, SCPI on a UART pair, device packs, devices on I²C, SD on SPI, the RISC-V Debug Module, protocols of your own) runs after the engine has chosen its claims, on each claim as the analysis exports it (its bytes, transactions, transfers, DMI accesses), whichever engine read it (`wireskein/_upper.py`). A check that holds raises the claim's score by one formula (s + 0.5 (1 − s) · support · s), its margin as much, and the verdict is made again by the engine's rule.
  - Why apart from the engine: the readings above a bus outlive a change of the engine that finds the bus: each engine (Python's, the Rust core's, which has the same stage of its own, the bench's trial engines) chooses its claims, and the same readings are raised on them. Measured before the move (2026-11-23): choosing the claims without the upper stage's support and raising them after reads the same buses with the same verdicts (534 buses on the bench); the support mostly takes a claim from likely to confirmed.
- **An "unknown synchronous serial" is based only on what known rules cannot explain.** Hypotheses for known protocols are placed first, and an unknown hypothesis whose pins overlap them does not win over them.

### 3.4 How far to claim

- **Upper-layer interpretations are layered on top of lower-layer results without replacing them.** If the upper layer is wrong, the lower layer stays correct.
- **Automatic promotion goes only up to stages with evidence that can be cross-checked** (checksums, CRC, request/response matching, standard identifiers).
- **A device model is claimed only when there is identification evidence.** An "address-only match" without a matching identifier value or CRC is not claimed, only listed as candidates. Many models share I²C addresses. Models with the same command table that evidence cannot distinguish are combined into one claim (e.g. `SHT30 | SHT31`).
- Device definitions are written in types that follow how datasheets describe devices: command tables, register tables, message frames ([`decl/devices/`](../src/wireskein/decl/devices/README.md)).

### 3.5 Output and hints

- **Output is chosen to fit the next step.** `--mode final` (the top interpretation per claim; for CLI, scripts and AI), `all` (all stages with sample positions; for GUI annotations), `select` (select stages and items by path). Depth is `--depth transport|frames|protocol|device`.
  - Intermediate stages are kept as references to the typed streams the engine passed to plugins, so plugin authors need to do nothing.
- **Times are output as sample (tick) numbers.** Later steps can convert to seconds without reading the original run, and the GUI can go back to the original waveform.
- **Hints (protocol; per-pin protocol, role and baud rate; pins to exclude; choice of device definitions) only narrow the range tried.** Hints alone do not decide a conclusion; plugin checks run as usual.

## 4. Verification (`wireskein verify`)

- **Verification is not estimation.** The test passes pins, roles and expectations; decoding uses the given roles and the results are compared. Because it does not rely on automatic detection, results are stable, and even a single short transfer (weak as evidence for discovery) can be verified.
- **What could not be checked (`unchecked`) fails by default.** Most such cases are mistakes in the test or missing wiring or capture. What was requested as measured only (`measured`) does not fail.
- **Each tolerance's name shows whether it is relative or absolute** ([Run format](run-format.md) §2.3).
- **UART baud rate is measured independently of the expectation.** The bit width is found by least squares from the intervals between same-direction edges within one character; the expected value is used only to choose among candidates. Measuring in a window cut by the expectation would shift the measured value whenever the expectation is off.
- **Disturbances in the capture's time base are not hidden.** When the probe reports a delay (`time_base_slipped`), or when edges are off the grid only in the error characters, the judgment is not changed, but this is attached to the NG reason. This distinguishes receiver errors from stalls of a software-paced sampler.
- **One disturbance counts as one item.** In UART, after a framing error, re-reading waits for one character's worth of idle.
- **For lines kept as changes (`events` with `step` 2 or more), answer only what the quanta settle.** Levels, whether the line moved and how many times are answered exactly; what needs the position inside a quantum is unchecked where that quantum holds two or more changes.

## 5. Files and time

The rules of the file format and the reason for each are in [File format](wireskein-format.md) §1. Key points:

- WireSkein has its own format (`.wireskein`) and keeps each channel at its own rate, with only the samples actually taken.
- ADC values are stored raw; conversion to voltage and correction are chosen at analysis time.
- Times returned by the probe are recorded as estimates, and alignment computed by analysis goes into a separate attachment.

### 5.1 Parallel-output ADC

For connecting a high-speed parallel-output ADC to the probe's digital inputs, **the probe does not know about the ADC; converting bits back to values is done on the analysis side.**

- If the probe only captures the data pins and CLK as an ordinary logic analyzer, the same board and the same conversion work with both OEP and sigrok.
- Board knowledge (pin order, code format, pipeline delay, input range) comes with the board; putting it in the probe would mean changing the probe every time the board changes.
- Converting to values on the probe does not reduce bandwidth, and with the raw bits, mistakes in the code format or delay can be fixed at analysis time.
- The converted values are held with the `analog` encoding ([file format](wireskein-format.md) §4.6). The board description goes in that channel's `acquisition`.
- WireSkein has no conversion from the bits to values.

## 6. The app's screen

The desktop app and the web app are laid out the same. How to use them is in the [tutorial](tutorial.md); the reasons are here.

- **A ribbon above, the waveform in the middle, lists below; no panes at the sides.** Height is mostly to spare (all eight channels are seldom in use), and width is the waveform's span of time. A bar on the left with one side beside it, panes on both sides, a band wholly following what is chosen, everything put below, and tabs by the stages of the work were tried as mock-ups and left out (panes on both sides show the same thing twice; a band that follows the choice hides the capture settings and has no way in before the first capture; everything below shows less at once; stages make one go back and forth for work that crosses them).
- **The ribbon's tabs are Capture, Channels, Analysis, Tools and View.** A band reads left to right in the order of the work, in groups with captions (Capture: device → lines → how → trigger → capture). What does not fit in the band (the grid of lines, correcting a role, analog) opens downward from its group. In a window too narrow for a band, its groups fold to a button each, in the order of what is used least: every group has a number for how long it stays (the core's `ribbon::keep_of`), the lowest fold first and those of the same number from the right, so what a tab is for (Capture itself, what is chosen, the zoom, how the values read) stays to the end and what is set once in a while (the bands over the wave, what the screen has, its arrangement) gives way first. The band folds to its tabs' row. A tab pressed while it is folded unfolds it at that tab, and what is under it moves down: the band is never laid over the waveform (a band that goes away again at the next press elsewhere hid the waveform it was opened to work on). With the band open, the name of the tab shown pressed again folds it, and another tab is switched to; *Fold the band* at the row's end does the same as ever (the core's `ScreenCmd::Press`). "Capture" and the capture's summary are on the top line too, in reach with the band folded or on another tab.
- **Everything about one thing in one place that is easy to find.** Several ways in to the same setting are fine (the trigger mark on a lane's label and the ribbon; the summary on the top line and the Capture tab), with one thing edited behind them. Where gathering would put it somewhere hard to find, it is not gathered. Nor is the place to work made small or hidden to widen the waveform: the whole is balanced.
- **A channel is entered by its lane's label**: its name, the role found, a warning (only when there is one, in words), a grip to reorder and the eye that hides it (a thin lane: below), always there; the line's trigger mark where one is set (↑ ↓ H L, in the alert colour, said in words under the pointer). A line with no trigger has no sign of it on its label: a sign nobody explains is not put on every lane. The place a press sets one at shows under the pointer only, and the trigger is also set from the Channels tab, the Channels table below and the Capture tab. The settings of the channels chosen (name, colour, shown, height, order and group, the role and its correction, used in the capture, threshold, trigger, short pulses hidden, analog, the tools for it) are on the ribbon's Channels tab, laid out the same for one or several. Choosing a lane marks the tab and does not switch to it. Inverting a line is not a channel's setting: polarity belongs to the settings of a protocol's decoding. The threshold and the trigger are the one each that the capture's settings hold for the device, shown at the line.
- **The lists below are Results, Channels, Buses and Text, and the tools opened.** The channels' table has every field of every channel as a column, and is where several rows are chosen and changed at once (it is wide enough for the columns, and the choice shows as ticks). There is one row over the table (the field that narrows it, the count, how several are ticked) and its head is one row: what a run of columns is about ("Look and role", "Capture") is written small before the name of its first column. The rows have the room: three or more show at 1366×768. A column's name pressed puts the table in its order, again the other way, a third time back in the lanes' order. The field narrows the rows to those with its words in a name, a role or a group. Order and words are the table's alone (the core's `ChanView`, the commands `SortChannels` / `FilterChannels`): the lanes' order, the ticks and "the next channel" stay as they are, and nothing of it is kept in a file. A table's row and the waveform lead to each other. The height can be changed, and the lists fold.
- **One line of results above the waveform**: what was found in a line, the buses, problems (only when there are any), "Add a bus", "Analyze again", and the recording's length, rate and lines. Quiet when all is well, so that a problem stands out. While capturing, the time, the rate, what was taken, the backlog and "Stop" are here.
- **A channel hidden is a thin lane, not a lane gone.** The eye on a label makes the lane one line of text high: its name stays, the waveform is a hairline, the layers read on that line fold with it, and the eye, drawn closed, brings it back with one press where it was hidden. A lane that vanished had to be found again in a table or on a tab, by someone who no longer saw it. *Shown* in the Channels table and on the Channels tab, `EditChannels`' `Shown` and the file's `hidden` all mean this one thing. The thin lane keeps its height at any scale of the lanes (the core's `Lane::thin`, `layout::THIN_H`), and is reordered, picked and given a trigger as any lane. For a recording of very many channels the View tab's *Hidden lanes* group leaves the thin lanes out altogether (`OmitHidden`, off at first); then the line of results says how many are left out, with *Show them all* and *Show them thin* beside it: lanes are never gone without a word.
- **More lanes than the view holds are said.** At the top and the foot of the labels' column, "▲ N more" and "▼ N more" (the core counts: `Session::lanes_more`; a lane cut by less than its half is seen), each scrolling a view's height when pressed, and a thin bar at the view's right edge shows where the view is among all its lanes. Nothing in the picture of a waveform says that it goes on below, so words do. The tables below scroll with a bar of their own that stays in sight while there is more.
- **What the results list shows is chosen in steps.** The buses are a row of chips (the words and the order of the line of results' chips: the count, and ⚠ where there is something to look at), the layers of the bus chosen a row of buttons (each with its rows' count: "transactions 8", "START/STOP 12"; two to five), and a switch between confirmed and candidates is there only when the analysis has both. There was one drop-down of every bus × layer: hard to choose from when there are many, and what was chosen hard to see. The bus and the layer chosen are always in sight as the chip and the button pressed in, and are held in words too (`ListPick::said`: "SPI 50 kHz · 4 transfers — words MOSI"). Chips that find no room go under "N more" from the right (the one chosen stays; the core's `listpick::fit_chips` says which fit); pressed, it lists every bus, narrowed by words of its name or its lines. Another bus pressed shows its layer of the name shown now when it has one, else its first. A chip of the line of results chooses the same bus. The model is the core's `Session::list_pick` (each thing to press carries its `ListShow` command); the desktop and the web draw the same one. The layer also moves by the commands *Results list: the bus's next layer* and *previous layer* (`list.layer_next`, `list.layer_prev`; no key by default), and by Left and Right on the layers' buttons in the web app. The tables of the lists below keep their scroll bar in sight when there is more (not a bar that shows only under the pointer).
- **No width is fixed to a text.** A translation half as long again must not break the screen: a group that does not fit folds to a button with its caption and value, opening when pressed. On a phone every group is one, opening a sheet from below. A row of tabs that does not fit (the ribbon's, the lists' below) scrolls sideways and says so: the edge with more tabs past it fades, so a tab cut there reads as one of more to come and not as the row's end, and the tab chosen is brought into view. What is past an edge is measured, not assumed from the texts.
- **With a device connected, one press from the start captures.** The Capture tab is open at the start, with a large "Capture", opening a file, the demo and the recent files in the middle.
- **"Results", not "pass or fail".** What is always wanted is what the analysis found. A line says what to look at first; a verdict stands at the top only where something judges the recording (conditions, a test run).
- **The arrangement is fixed at first, and free once unlocked.** A good default and an easy way back come before free placement.
- **Settings seldom changed are on a settings screen; what changes from capture to capture is where it is used.** The rate, the trigger and a measurement's limits are not on the settings screen. Those changed most are on the bar at the top too, both showing the same settings.
- **Choosing the channels and capturing is enough to begin.** The names stay the device's own; buses, names and pass conditions are optional. What is given is said in a line even while folded, so that an earlier setting never acts unnoticed. A role found is written after the name.
- **The app decides the mode, the rate and the length from the device.** Their limits depend on the device, the channels, the mode and the trigger, so there is no fixed value. A length means nothing for a stream and is set by the memory in a one-shot, so they are not chosen separately. "Automatic" stays within half of the fastest (a device that sends as it captures easily loses data near its limit). Every choice comes with what it comes to on that device.

### 6.1 Ranges and markers

A long capture taken without a trigger and read afterwards has long quiet stretches before and after what matters. There is one way to tidy up for each thing a user wants, and none of them **changes the original recording silently**. The steps are in the [tutorial](tutorial.md) §6.5; what was decided and why is here.

| What is wanted | Start here | Where the result shows | The original recording |
| --- | --- | --- | --- |
| A. Tidy away the quiet before and after, look at what matters | *Narrow to the active part* on the line of results (when it is not offered: select a range, then *Narrow* in the *View* tab's *Range* group, `Alt+R`) | The waveform, the overview, the lists and the analysis are of that range only. The line of results says "Showing 12.3 s – 12.9 s of 40 s" with *Show the whole recording* | As it is. The range goes into the recording at a save |
| B. Mark a place to come back to | `M` over the waveform (`Alt+M` with a range selected: a span marker) | The marks on the waveform and the overview, the *Markers* table among the lists below (name, time, length, note) | Markers are added, nothing else |
| C. Measure or analyze one stretch only | Select a range, then *Analyze the selection only* in the *Analysis* tab (also from a row of the markers' table) | The line of results says "Analyzed 12.3 s – 12.5 s only" with *Analyze all* | As it is |
| D. Hand over or keep only what matters | Select a range, then *Range* → *Save as…* | A new file | As it is (the recording open does not change either) |
| E. Look into a part beside the original | Select a range, then *Range* → *Open in a new tab* | A new tab (a recording of that range alone) | As it is (its tab stays) |
| F. Throw away what is not needed | Select a range, then *Range* → *Keep only the selection* | The recording open becomes that range | The file does not change. *Undo* (`Ctrl+Z`) brings it back, and a save asks for a name |
| G. Split a long recording into its scenes | *Save a file per marker…* in the markers' table | A file per marker (named after the marker) | As it is |

- **Narrowing (A) changes nothing of the recording: only what is looked at becomes one continuous stretch.** Scrolling and zooming, the overview, the tools' "whole" and the analysis are of that range (the analysis reads it as *Analyze the selection only* does: a frame cut by an end is not counted). Times stay as they are; *Start of the range* as the time base (the *View* tab) shows the range's start as 0 (a matter of display). A range to narrow to comes from the selection, a span marker, the stretch between two markers, what the view shows, or the active part.
- **That the view is narrowed is always said in words.** The worst that can happen is reading "this is all the recording has" without noticing that part of it is out of sight. The line of results gives the whole length and the range, with *Show the whole recording* beside it. An analysis of a range only and markers hidden are said on the same line, with their count and the way back.
- **Offered, never done by itself (A).** After a capture or a file is opened, when the time before the first change and after the last is half of the recording or more, the line of results offers *Narrow to the active part*. With less than half, narrowing would not even double the zoom, so there is little to tidy. The range is the active part with 5 % of its length added on each side (so the first and last changes do not sit on the border). A recording with no change at all, or of analog lines only, gets no offer.
- **No operation takes a middle out and closes the gap.** Times would shift, and a measurement or a frame across the cut would be false. "A stretch left out of the analysis" is not offered for the same reason. What is kept is always one continuous stretch.
- **Cutting in place (F) only in a form that can be undone and never makes the file smaller.** The cut is a new recording held in memory (its name ends in "[cut]"); the recording before stays in the edits' journal, so `Ctrl+Z` brings it back (and *Redo* cuts again). It is saved as a capture is, asking where, so the original file is not written over. A file's markers not yet saved are asked about before the cut; a recording held in memory (a capture not yet saved, an earlier cut) is cut without a question, since undoing brings it back with all it had. *Keep only the selection*, *Delete before*, *Delete after* and *Keep only what the view shows* work the same way.
- **A cut that cannot be made says why before it is pressed.** A made-up recording (for measuring: its lines' changes made on the fly, none held in memory) has its ranges saved, opened in a tab and cut in place like any other (the changes of the range are made into a recording). A range of too many changes (about 8 million in all) cannot be one: the items of the ribbon's Range group are then not enabled and say why in words (the core's `Session::cut_refused`, an item's `why`), and are not pressed for an error.
- **Markers are points and spans, nothing else: no separate kind for a divider.** A point marker reads as the stretch "up to the next marker (or the recording's end)" (the table's *Length* is that). A span marker and the selection turn into each other (marker → selection: *Select* in the table; selection → marker: `Alt+M`). The stretch between two markers: choose the first, then press *Select* on the second with Shift. While a range is dragged, its ends snap to a marker nearby.
- **Markers are hidden without being removed.** All of them (`Alt+H`), or by a row of the table. A hidden marker is not drawn on the waveform or the overview and *Next marker* passes it, but it stays in the table and the line of results gives the count. Both go into the recording at a save, so the next one who opens the file sees it the same way: a row's hiding with the marker (its `hidden`), hiding them all with the layout (`view/layout.json`'s `markers_hidden`). Either one changed is something to save, as an edit of a marker is.
- **What a row of the markers' table does**, in the order of use: go there, select, narrow, analyze this range, save as, open in a new tab, hide, remove. The ribbon's *Range* group has the same order (*Narrow*, *Show the whole recording*, *Save as…*, *Open in a new tab*, *Keep only the selection*).

## 7. Evaluation

- Estimation correctness is measured on the corpus with ground truth (`eval/corpus/`). Channel names are replaced with `D0…Dn` and their order shuffled, and the ground truth (`<id>.truth.json`) is kept where the estimator cannot see it.
- Seeds used for tuning and seeds not used, and noise conditions (glitches, mid-stream start, low sampling rate, jitter, rate changes), are measured separately to check for overfitting and weakness to noise.
- The evaluation scripts are in [`eval/`](../eval/README.md). They read only what analyze exports (`wireskein.decode`), so they measure what a user gets.
