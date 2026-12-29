# WireSkein

![WireSkein: open-source logic analyzer library](https://raw.githubusercontent.com/Open-Embedded-Probe/wireskein/main/docs/images/wireskein-top.jpg)

[日本語 README](https://github.com/Open-Embedded-Probe/wireskein/blob/main/README.ja.md)

WireSkein turns logic-analyzer captures into **tests and analysis** (MIT license). Instead of ending with someone looking at a waveform, it checks in code whether the wire did what it should, and hands what was on the wire to scripts and AI in a form they can read.

- **Checking recorded hardware test runs.** A test records what it sent, the captures, and what each step should look like on the wire (a 1 kHz square wave, an I2C write to 0x42, a UART at F_CPU / BRR, a 3.3 V ± 0.1 V supply). `wireskein verify` checks every capture against these expectations and reports OK / NG with measured values, as text, JSON and JUnit XML. From pytest, use [pytest-embedded-wireskein](https://github.com/Open-Embedded-Probe/pytest-embedded-wireskein).
- **Decoding unknown captures.** `wireskein analyze` finds which pins carry I2C, I3C, SPI (and a serial flash's dual and quad commands), UART (IrDA's and KNX's pulses too), RVSWD / SWIO, SWD, JTAG (and cJTAG), MDIO, I2S (and TDM), CAN (and CAN FD), LIN, DMX512, USB (low / full speed), USB Power Delivery, PS/2, Wiegand, SWIM (STM8), HDMI CEC, S/PDIF, DALI, DCC, SENT, SAE J1850 VPW, SD (SD mode's CMD line), RGB LED (WS2812), 1-Wire, DHT11 / DHT22, HX711 (load cells), Sensirion SHT1x humidity sensors, absolute encoders (SSI, BiSS C), digital calipers (24 bits, Digimatic), 93C46-type EEPROMs (Microwire), HD44780 (character displays), colour displays on eight data lines (8080), parallel buses (eight lines or more), DShot (motor drivers), Nintendo 64 and GameCube controllers, LED matrix panels (HUB75), the codes of 433 MHz remotes (OOK) or IR (NEC, experimental), and decodes them. Upper layers (NMEA, Modbus, MIDI, radio receivers' SBUS, iBUS and CRSF, the modules that join by a UART (tag readers, dust, CO2 and distance sensors, a GPS's own frames, servos, bootloaders), a car's diagnostics (OBD-II) on CAN, RDM on DMX512, known I2C / SPI devices, SD cards in SPI mode) are tried on top.
- **Lines that are no bus.** What they do is told too: a button that bounces, a rotary encoder, an ultrasonic distance sensor, servos and PWM, a stepper motor's phases or STEP / DIR, a brushless motor's Hall sensors, a half bridge and its dead time, a keypad, a seven-segment display lit digit by digit, a shift register's latch, an RS-485 driver's enable, flow control (RTS / CTS), a dimmer, the bits of a counter, a buzzer's tune, a PDM microphone, a radio clock. Each by its lines alone ([the list](https://github.com/Open-Embedded-Probe/wireskein/blob/main/docs/analysis-format.md#43-the-lines-in-no-bus-other_lines)).
- **Capturing, storing, viewing.** `wireskein capture` takes captures from a probe, stores them as `.wireskein`, and `wireskein gui` shows them in the browser.

[![A UART, an I2C and an SPI, each with what it says written under it](https://raw.githubusercontent.com/Open-Embedded-Probe/wireskein/main/docs/images/reading.svg)](https://open-embedded-probe.github.io/wireskein/)

**Try it now, with nothing to install**: open the [browser version](https://open-embedded-probe.github.io/wireskein/) and press *Try the demo* for the recording in this picture, or drop a `.wireskein`, `.sr`, `.vcd` or `.csv` of your own on it (the file stays in your browser). No protocol, pin or speed is set: they are found. What a fault looks like is in [sample waveforms, explained](https://open-embedded-probe.github.io/wireskein-samples/).

| Where to begin | For whom |
| --- | --- |
| [Your first logic analyzer](https://github.com/Open-Embedded-Probe/wireskein/blob/main/docs/tutorial.md) | You have never used one: once around with the demo, then choose a device and capture your own circuit |
| [Sample waveforms, explained](https://open-embedded-probe.github.io/wireskein-samples/) | Something does not work: a sensor that does not answer, garbled text |
| [Using the app](https://github.com/Open-Embedded-Probe/wireskein/blob/main/docs/app.md) | You want to look up something on the screen |
| [Advanced guide](https://github.com/Open-Embedded-Probe/wireskein/blob/main/docs/guide-advanced.md) | You want capture to verdict automated, on the command line and in CI |
| [WireSkein for AI agents](https://github.com/Open-Embedded-Probe/wireskein/blob/main/docs/ai-guide.md) | You want an AI to capture and analyze (MCP) |

Status: **beta**. Until version 1, breaking changes happen; see [Stability](#stability).

## Why WireSkein

A logic analyzer is essential in embedded work, but the usual tools are built around a person looking at a screen. That leaves these problems:

| The problem | How WireSkein solves it |
| --- | --- |
| **Captures are not tests.** You look at the waveform and decide it is probably right. There is no way to check a capture against expectations, get OK / NG, and run it in CI | The test states its expectations in code (`square`, `uart`, `i2c`, `voltage`, ...) and `wireskein verify` checks them with measured values. JUnit XML and a pytest plugin put it straight into CI |
| **Tied to the hardware.** The easiest apps expect their own analyzers; cheap analyzers and home-made probes do not fit, and licenses may not allow embedding or changes | Any source: sigrok `.sr` and VCD files are read as they are; capture directly from sigrok devices or from OEP probes built on boards such as the ESP32. MIT license |
| **Decimated or slow channels are padded with fake samples.** Existing formats have one rate for all channels, so a channel kept at a lower rate is filled with samples that were never taken | A `.wireskein` keeps each channel at its own rate and stores only the samples taken; the viewer shows the real samples and how uncertain each edge is |
| **Logic and analog live apart.** Separate recordings, separate tools, times lined up by hand | Logic and analog in one file; `wireskein align` finds the offset and time scale from the edges of a signal seen on both; analog channels take logic checks (`threshold=`) and voltage checks |
| **Too much data.** Having people or AI read every waveform and event is heavy, yet summarizing can drop what matters (a link that speeds up mid-capture can be taken for noise) | Structured output of just the layers needed (a command list, spans, or full detail), without hiding undecoded spans, the evidence for each candidate, or the capture quality |
| **Every use of the output needs glue code.** Re-parsing display strings, one conversion script per tool | Output is JSON with a stable structure; times are integer ticks that lead back to the capture |

### AI-friendly

- **CLI and JSON first.** Everything works without a screen: an AI agent can run a command, read the result and decide the next step.
- **Just what is needed.** `analyze --select` (layers), `--window` (time range) and `--segment` (a marker span) pass only the part a question needs, saving tokens.
- **The grounds for each answer.** Decoding candidates, how well they fit, where they do not, and undecoded spans come back, so an AI can tell what was read from what was not.
- **Checks come with measurements.** An NG gives its reason and the measured values (frequency, duty, baud error, voltage, ...), which points toward the cause.
- **Findings stay with the capture.** Notes, attachments, markers and decoding annotations go into the same file, so the next person, or the next AI, sees how it was investigated.

### Test-friendly

- **Expectations are code.** `wireskein.runlog` uses only the standard library, so it fits into any test script.
- **The test's structure is recorded.** Headings (`#` a test, `##` a step) build a tree of segments, and each capture belongs to one, so an NG names the step and the expectation.
- **Pins and roles are given.** Checks do not depend on automatic detection, so results are stable. How to choose capture windows and tolerances: [docs/capture-test-guide.md](docs/capture-test-guide.md).
- **Straight into CI.** JUnit XML, and with [pytest-embedded-wireskein](https://github.com/Open-Embedded-Probe/pytest-embedded-wireskein) each pytest test is recorded and checked. The captures of an NG stay as files to open in the viewer later.

### Sources: existing formats, and OEP probes

- **Existing formats work as they are.** sigrok / PulseView `.sr` and VCD (GTKWave, Saleae, DSView, simulators, ...) are recognized by their content, not their names, and can also be written. What an instrument saves is read too: an oscilloscope's CSV, Tektronix's `.isf`, LeCroy's `.trc`, Keysight's, RIGOL's and Siglent's `.bin`, Logic 2's binary export. sigrok devices capture directly with `wireskein capture --source sigrok:<driver>`.
- **[Open Embedded Probe (OEP)](https://github.com/Open-Embedded-Probe/oep-spec)** is an open protocol between a small board wired to the chip you develop on (the probe) and the software on your PC. One probe is a debugger (RVSWD / SWIO for WCH's CH32, SWD for ARM), a console to the target and a test fixture (GPIO, UART, SPI / I2C devices, logic and analog capture) at once. Firmware: [oep-probe-arduino](https://github.com/Open-Embedded-Probe/oep-probe-arduino); host side: [oep-client-python](https://github.com/Open-Embedded-Probe/oep-client-python).
  - With an **ESP32-P4** as the probe, logic capture runs **from 16 channels at 20 Msps up to 160 Msps on 2 channels** (40 Msps on 8). Each test picks the pins it captures, with no change to wiring or firmware.
  - A classic ESP32 and other boards work too, more slowly: a probe declares what it can do, and WireSkein uses that. With ADC channels, analog is captured alongside.

## Install

```sh
pip install wireskein              # or: uv add wireskein
```

Python 3.11 or newer. The only dependency is numpy. The wheel has WireSkein's engine in Rust built in (Linux x86_64 and arm64, macOS arm64, Windows x86_64); on other platforms pip builds it from the sdist, which needs Rust. `WIRESKEIN_ENGINE=python` runs the Python implementation instead.

The command-line tool in Rust alone, `wireskein-rs` (no Python), and the desktop app `wireskein-gui` are attached to each GitHub release for the same platforms: installers (`wireskein-VERSION-TARGET.msi`, `.dmg`, `.deb`, `.AppImage`, opening `.wireskein`, and offered for `.sr` and `.vcd` without taking them over) and a portable archive (`wireskein-VERSION-TARGET-portable`, its settings in the `wireskein-config` folder beside it). docs/app.md §1.

Capturing from an OEP probe works the same on Linux, macOS and Windows (in `wireskein-rs capture` and in the wheel): USB vendor bulk, the probe's USB serial port found by its unit id, a serial port by its name (`/dev/ttyACM0`, `/dev/cu.usbmodem...`, `COM3`), TCP and DNS-SD. The host times kept with a capture use the same clock as Python's `time.monotonic_ns()` on each system, so a test run's log and the capture line up. HID is read on Linux only. On macOS and Windows the system's HID driver holds that interface, so the open says so and `usb` goes on to the serial port. On Windows, vendor bulk needs the WinUSB driver on that interface.

## Checking a test run

A test records a run with `wireskein.runlog`. This module uses only the standard library.

```python
from wireskein.runlog import Recorder, square, level, only_moving

rec = Recorder("out/run1", target="x035")
with rec.section(1, "test_pwm"):
    for duty in (64, 128, 0):
        want = [square("PA1", 1000, duty / 255), only_moving(["PA1"])] if duty else [level("PA1", 0)]
        with rec.section(2, f"duty={duty}", expect=want):
            rec.command(f"PWM {duty}")          # what the host sent
            rec.reply(reply_line)               # what the device answered
            t = rec.armed()                     # time.monotonic_ns() right after arming the capture
            data = read_capture()               # the probe's samples: one byte per sample, bit k = pin k
            rec.capture(t, rate, interleaved=data, names=["PA1", "PA0"], start_ns=seg.start_ns, start_uncertainty_ns=seg.start_uncertainty_ns)
rec.close()
```

Then check it:

```sh
wireskein verify out/run1 --junit out/run1/report.xml --json out/run1/report.json
```

```text
OK  test_pwm/duty=64  square  c0001.wireskein
OK  test_pwm/duty=64  only_moving  c0001.wireskein
NG  test_pwm/duty=128  square  c0002.wireskein  duty 0.6999 vs 0.5020
OK  test_pwm/duty=128  only_moving  c0002.wireskein
OK  test_pwm/duty=0  level  c0003.wireskein
4 ok, 1 ng, 0 unchecked, 0 measured (4 segments, 3 captures)
```

The captures are stored as `.wireskein` files (below). The exit code is 1 when a check fails. A check that could not be made (its pins are not in the capture, ...) is **unchecked** (`--`) and **fails the run by default**, since it is usually a mistake in the test or the wiring (`--allow-unchecked` lets it pass). A check asked only to measure (`uart(baud=None)`, ...) is **measured** (`ME`) and does not fail. The run format and the result statuses: [docs/run-format.md](docs/run-format.md).

### Headings and segments

Headings split the run into a tree of segments. `#` is a test, `##` is a step, and a heading without a name (`##`) closes that level. `Recorder.section()` opens a heading and closes it when the `with` block ends. A capture belongs to the segment that was open when it was recorded (its path is stored with it). Expectations are stored under the segment path, for example `test_pwm/duty=64`. When a name repeats under the same parent, the first keeps its name and the repeats get an index (`duty=64`, `duty=64[1]`, `duty=64[2]`), each with its own expectations; adding a repeat later does not rename the earlier ones. A broken structure, such as a skipped level, is always reported as NG.

### Checks

| Helper | Checks |
| --- | --- |
| `square(pin, freq_hz, duty, freq_rel, duty_abs, jitter_max, outliers_max)` | A steady square wave, every period: frequency (relative tolerance), duty (absolute), period spread |
| `becomes(pin, level=v)` / `becomes(pin, freq_hz=, duty=, ...)` | The pin ends the segment in a level or a wave, reached by one change from the state before it (at most `irregular_max` odd pulses at the change); the change's time is measured |
| `trim(check, head_s, tail_s, head_periods=, tail_periods=)` | Any check without the ends of its segment |
| `level(pin, value)` | The pin does not move |
| `starts({pin: v})` / `ends({pin: v})` | The level at the first / last sample |
| `only_moving([pins])` | No other captured pin moves |
| `pulses(pin, count, period_s, period_rel)` | Number of rising edges and their period (`period_rel` relative) |
| `i2c(scl, sda, transactions, freq_hz, freq_rel, released)` | Transactions (address, direction, bytes, the ACK after the address and after each byte, `complete`), SCL rate, and a released bus at the end |
| `spi(clk, mosi, miso, cs, mode, mosi_bytes, miso_bytes, freq_hz)` | Mode, bytes on both lines, SCK rate, and CS high at the end |
| `uart(pin, baud, data, baud_rel, idle, bits, parity, stop, errors)` | Bit rate measured from the edges, data, idle level, and framing / parity errors. `baud=None` only measures |
| `voltage(pin, level_v, level_abs_v, level_min_v, level_max_v, ripple_max_v)` | An analog channel: mean within `level_v` ± `level_abs_v`, every sample within `level_min_v`..`level_max_v`, peak-to-peak at most `ripple_max_v`. Only what is given is checked |

The logic checks (`square`, `level`, `starts` / `ends`, `pulses`, `i2c`, `spi`, `uart`) also run on analog channels when given `threshold=`: one voltage, or `(low, high)` for hysteresis (a noisy slow edge then makes one edge). Edges are placed where the line between two samples crosses the threshold; the resolution is one ADC sample, added to the tolerances. Without `threshold=`, an analog channel in a logic check is unchecked, and the reason says so.

Pins and roles are given, so these checks are verification, not discovery. How to choose capture windows and tolerances, with examples from real runs, is in [docs/capture-test-guide.md](docs/capture-test-guide.md) (with every check, not only these).

If a capture has the meta `time_base_slipped: true` (the probe knows some samples were taken late), the verdict does not change, but a failure's reason says so.

### Python API

```python
from wireskein.verify import verify, junit, dumps, lines, summary_line

report = verify("out/run1")          # dict: results (with measured values), summary, log
xml = junit(report)                  # JUnit XML
text = dumps(report)                 # JSON
print(*lines(report, ok=True), summary_line(report), sep="\n")   # as the CLI prints them (without ok=True: the lines that are not OK)
```

For pytest, [pytest-embedded-wireskein](https://github.com/Open-Embedded-Probe/pytest-embedded-wireskein) gives each test a `ws_run` recorder and runs `verify` after the test.

## Capturing

`wireskein capture` takes logic channels from a device and saves a `.wireskein`:

```sh
wireskein capture --source demo:buses -o demo.wireskein     # no hardware: the demo device, its lines and rate chosen
pip install "wireskein[oep]"      # for OEP probes (oep-client-python); sigrok needs sigrok-cli on PATH
wireskein capture --source oep:oep://30eda0123456 --channels SDA=GPIO47,SCL=x035.scl --rate 20M --samples 200k -o i2c.wireskein
wireskein capture --source sigrok:fx2lafw --channels SDA=D0,SCL=D1 --rate 12M --samples 1M \
                  --trigger SCL:fall --pretrigger 1k --note "after reflow" -o i2c.wireskein
```

| Source | Device | Channels |
| --- | --- | --- |
| `oep:<address>` | An OEP probe through oep-client-python (its `acquire`). `<address>` is its OEP address, `oep://<unit_id>` with an optional route (`?via=usb`, `cdc`, `net`, `tcp:HOST:PORT`, `tty:PATH`), or a short form: a serial port, `tcp://HOST:PORT` | The probe's channel names (`GPIO47`) or its ports' line labels (`x035.scl`); a number holds for one boot only |
| `sigrok:<driver>[?cli=NAME]` | Any device sigrok supports, through `sigrok-cli` (`fx2lafw`, `dreamsourcelab-dslogic`, `demo`, ...) or a fork of it added by its full path (the app's settings, `WIRESKEIN_SIGROK_CLI`: [devices](docs/devices.md) §5) | sigrok's channel names (`D0`, ...) |

`--channels` names each logic channel (`NAME=ID`). On an OEP probe with capture format 1, a line that needs less than every sample can be reduced over intervals of D samples, written after the id as `MODE:D`: `CLK=6/sample:4` every 4th sample (`bits` with step 4 in the file), `CS=5/any_low:8` 0 for each 8 samples that held a 0 (`any_low`; `any_high` the other way), `EN=7/change_latch:64` per 64 samples its last level and whether it changed (`change_latch`) ([file format](docs/wireskein-format.md) §4.5). The checks answer only what a reduction makes sure (a count of pulses as a lower bound, a level read at the reduced level unchecked). `--glitch-filter NS` has the probe drop pulses shorter than NS on every logic line, for a steadier reading; the width it used is kept (`meta.probe.glitch_filter_ns`), and spikes under it are not judged ([capture-test-guide](docs/capture-test-guide.md) §4.11). `capture` prints the bytes the probe sent against what the setting makes of them (`data:`, kept in `meta.probe.data`), and a stream's bytes a second (`data rate:`, `meta.probe.data_rate`). `--mode stream --duration 2s` streams logic channels for longer than the probe's memory; if the probe drops data, `--on-loss stop` (the default) stops there and `--on-loss continue` goes on, and either way what was taken is kept but the capture fails (`INCOMPLETE`, exit 1; the file says `complete: false`). With `--analog`, a stream takes the analog channels too (both tracks started in one group; analog alone works too), each part holding the analog samples of its time. `--mode repeat --segments 20` takes 20 acquisitions of `--samples` into one file (OEP repeat), each read and released as it finishes, so more than the probe holds; with `--trigger` each starts on its own trigger (rearm) and the file is `layout: segments`, each part its own trigger and time (the viewer switches them as tabs); without, they run on as a timeline. `--analog NAME=ID[@FRONTEND],...` adds analog channels (`--analog-rate`, `--analog-samples`; by default as long as the logic capture). On an OEP probe, logic and analog are started together (capture-group); each analog channel keeps its own rate and start (the probe's estimate, with its uncertainty), raw values, input range, reference and the probe's factory calibration. With `--trigger` every track is cut on the one event (OEP capture §4.4's trigger source), each keeping its own pretrigger. An analog line can be the trigger too: `--trigger VDD:fall:2.9` (crossing down through 2.9 V) or `VDD:low:2.9` (staying below it); the event's time and uncertainty go to `meta.probe`. With sigrok, analog ids ride at the device's one rate.

The file keeps the rate the device actually used, plus what the source knows: the probe's `start_ns` and `start_uncertainty_ns` (the probe clock of the first sample), a `time_base_slipped` mark (the probe knows some samples were taken late, e.g. at its buffer limit, so times may be stretched there; `wireskein info` says so, and a failed check names it), the trigger position in ticks (`trigger_tick`). On a UART probe (a classic ESP32 jig, say), the link is raised to a faster rate for reading the capture back: rates that hold are tried and chosen, and remembered per port and probe (an oep-client-python feature). `--fast 0` keeps the boot speed, `--fast 921600` (or a list) tries only those. A probe with USB (an ESP32-P4) is best opened over USB, `oep:oep://<unit_id>` or `?via=usb`: the vendor bulk interface reads back at megabytes per second without loss, where its USB serial port (CDC) is slower and can drop answers under load. `capture` prints how the link went (the rate, the trials, the read time), also kept in `meta.probe.link`. From Python: `wireskein.sources.capture(source, Request(...), out)`. Protocols of your own that ride on the buses are declared in tables (`wireskein --definitions DIR`, [docs/protocols.md](docs/protocols.md)); [docs/extending.md](docs/extending.md) says which way fits what.

## Viewing captures in the browser

```sh
wireskein gui capture.wireskein    # opens the browser on that recording (.wireskein, .sr or .vcd)
wireskein gui runs/run1/           # a recorded run: its sections, OK / NG and the run panel
wireskein gui runs/                # a page listing the recordings and recorded runs below runs/
```

It serves the [web app](#the-web-app-web-in-development) (shipped in the wheel) on a local server and opens the
recording in it (`?file=`). The server listens on 127.0.0.1 only and prints a URL with a one-time token; requests
without it, or for another host name, are refused. For a bench machine, forward the port
(`ssh -L PORT:127.0.0.1:PORT bench`) and open the printed URL. It serves nothing but the web app and the recordings
below the directory given. Served this way, the app does more than it can from a static host:

- **Save writes back in place.** Markers, notes and the channel layout are written into the file it was opened from
  (the server writes a temporary file beside it and renames it over the old one); elsewhere a save is a download.
- **Runs.** A run's directory opens as a run: its captures, its verification (made by the server with
  `wireskein verify`'s engine, in the background: the run panel shows its progress a section at a time, as the
  desktop app does), its sections as bands with OK / NG on the time axis, and the run panel (results, the next NG,
  the captures).
- **Two recordings compared.** On the list page, check two recordings and press *Compare*: the second opens beside
  the first as the comparison reference (`?file=…&ref=…`).

Capturing is in the desktop app.

From a source checkout (the built app is not in git), build the web app once and `wireskein gui` serves `web/dist`:

```sh
sh web/build.sh          # needs the wasm-bindgen CLI and Node.js: see "The web app" below
uv run wireskein gui capture.wireskein
```

A wheel built locally carries it when `web/dist` is copied to `src/wireskein/web/` first (as the Build workflow does).

## The desktop app (wireskein-gui, in development)

```sh
wireskein-gui capture.wireskein        # a recording (.wireskein, .sr, .vcd); a run's folder or run.json opens the run
wireskein-gui --synth 1e8              # a made-up recording of 10^8 changes, to try it
wireskein-gui --synth 1e8 --bench out.txt   # its bench: zooms and a sweep, the numbers to out.txt
```

The "GUI bench" workflow runs this bench, the web app's and the GUI core's on GitHub's Linux and Windows runners
(started by hand; CPU-side numbers, no GPU there), its reports and a summary.json in the
artifact `gui-bench-<run id>`; `python bench/gui_compare.py OLD_DIR NEW_DIR` compares two of them unpacked.

The native app (egui on wgpu), in each release's installers and portable archive beside `wireskein-rs` (one app per user: a file opened while it is open goes to it, in a tab). A frontend of the GUI
core `crates/wireskein-view`, it opens a recording without waiting for it to be read (summaries first, the analysis
in the background) and shows the buses found with their confidence, the results apart from the waveform (as many
lists as wanted, in windows of their own), errors, losses, gaps and parts and a test run's NG on the overview, a run's
sections along the time axis, cursors and their measurements, markers with names, notes and colours kept in the
file, channel names, colours, order, groups and buses, a decode added by hand from the core's list of protocols, a
search by words over the decoded items, exports (a table as CSV / JSON, the selected range as a recording, the view
as PNG, the waveform alone as SVG in color or in black and white for print), every command in a palette (English or Japanese names) and on keys of your own, in English or Japanese.
A test run's verification runs in the background, its progress moving a section at a time (the sections judged
counted), its captures open meanwhile. A merge of
decoded items too narrow to tell apart (and the overview) shows the share of them that are errors, doubtful or
unread, each in its colour as tall as its share, so a few errors among many stay a thin line. A second recording
can be compared (the Compare panel): its lines are drawn under the main one's on the same time, aligned by an
alignment either file holds, the probe's clock or the wall clock where both have it, else by a marker in each or by
hand, and the cursors measure across both (an edge of one to an edge of the other). Its markers are drawn too (read
only, in a colour of their own), and it is analysed as the main one is (a job of its own): its annotations under its
lines, its claims listed under its name in the results, all on the main recording's time. It shows on the
overview too, with the differences of the two: where a line and the compared recording's line paired with it (by
default the one of the same name; the Compare panel pairs others) are at other levels for longer than a tolerance
you set (by default 3 samples of the coarser rate), found from both recordings' edges, listed in the Compare panel
and stepped through (`Alt+D`, `Alt+Shift+D`). When another tool writes the open file, a bar says so at
once (the app looks at the file's size and time every second): reload it (what is unsaved is asked about first) or
keep this one.
Waveform tools: a measurements table (the Measurements panel: per line chosen, over the view, the selection or the
whole part, a digital line's edges, frequency, period, duty and high and low widths with min / mean / max / σ, an
analog line's min, max, mean, RMS, peak-to-peak and its frequency and rise / fall times between two levels you set,
10-90 % of its range by default; it follows the view as it moves, a long range worked out in the background), every
period of a line (the Every period panel: each cycle as a row, a click shows it with the cursors on its edges, the
jitter as σ and peak-to-peak, a histogram of the periods or the high or low widths with the outliers marked and gone
through), a pattern search on the lines themselves (the Pattern search panel: per line a level 0 / 1 / X and an edge
rising / falling / either, a width condition on a line's pulse or the gap before; the hits counted, marked on the
overview and stepped through with `F4` / `Shift+F4`), and the view set by typing a span in its bar (`1ms..2ms`,
`1ms+500us`, `10us`; on the chosen time base; `Ctrl+G`). Several recordings open as tabs (a recording opened goes to
a tab of its own; each tab keeps its own views, markers, compared recording and settings, its jobs going on behind;
the keys, theme and language are shared; closing a tab with something unsaved asks first; `Alt+T`, `Alt+W`,
`Alt+PageDown` / `Alt+PageUp`; a double click renames a tab, a drag along the bar moves it).
The measurements table shows the quantities you pick for each line and checks pass / fail limits you type in their
units (`20us`, `45 %`, `50 kHz`, `3.3 V`): a period, a pulse width, a duty, an analog rise or fall fails at each one
outside, the others once over the range; each row shows its limit with ✓ or × and how many failed, the failures are
marked on the overview and gone through (`Alt+L` / `Alt+Shift+L`), and the limits are kept in the recording
(`view/measures.json`). The Delay between lines panel tables each edge of one line to the next edge of another
(rising, falling or either) with statistics and a histogram; a limit makes it a setup / hold check. A pattern search
can be in stages: a pattern, then another within a time of it (or at any time later), and so on. A stage can ask
for a bus's value (a parallel bus of the channels, or the values of an analysis's layer: `0x50`, `!=5`, `0x10..0x1f`),
and a bus's value can be a row of the measurements with its own limits. Each tool's table (the measurements with
their verdicts, the limits' failures, every period, the delays, the pattern's hits, a terminal's lines) is saved as
CSV or JSON, and the limits' failures, the pattern's hits and the delays out of line are drawn as bands under the
ruler (a click shows one; each kind turned on or off from the View menu). A tab's name is kept with its recording.
A tab can be drawn in a window of its own (its menu, or "Open the tab in a new window"; closing the window puts it
back), its jobs and capture going on there; in the web app the same opens a recording opened by URL in a new browser
window.
The desktop app can serve an automation API on 127.0.0.1 (`wireskein-gui --listen`, or Settings → Automation API;
provisional): another program or an AI agent reads its state (the recording, the view, cursors, markers, claims, a
list's rows in a range, the measurements of a range) and gives it the core's commands as JSON, with a token from a
file only you can read ([interface](docs/interface.md) §7.1; from Python, `wireskein.gui_remote`). `wireskein mcp`
(`wireskein-rs mcp`, without Python) is an MCP server over stdio that gives an AI agent the same as tools (the view and cursors, claims, rows, measurements
with limits, periods, delays, a pattern, commands, markers and notes, exports), and without the app analyses a file and
records from a device too ([interface](docs/interface.md) §7.2; register it as `{"command": "wireskein", "args": ["mcp"]}`). Both give a
picture of the waveform (PNG; the app draws it itself, so its window may be hidden or minimised) and tell what
changes (an analysis done, a capture's end, a marker, the view moved: `GET /api/events`, `gui_wait_event`).
The automatic reading can be corrected: on a claim (its details, a results list row's menu, the waveform band's
menu) "Not this bus" reads the part again without that reading, "Correct it…" fills the decode form with it to say the
protocol, lines and baud rate as a hint, "One bus" keeps readings from crossing its lines' edge (the Channels panel's
marked lines too); the hints show as chips (× lets one go) and are kept in the recording (`view/hints.json`, as
`--hint` takes them). A Terminal panel shows the text read on a bus as lines with their times (a UART's, or an SCPI
pair's commands and answers in time; bytes not text in hex cut at silences), a click shows a line on the waveform; it
follows the view or not, filters and copies. The analysis of the part shown is exported as `wireskein analyze --mode
all` writes it, and its annotation rows kept in the file as `annotate --save` writes them (Tools → What
is analyzed, or File → Export). The settings' Analysis page sets definitions directories: their device packs (`devices/`) are read by the
analysis; their protocol tables and marker dialects are run by the Rust core in both apps, as in Python's `wireskein` (docs/extending.md, markers.md §5).
Files can be dropped on its window. The channel layout is kept in the recording itself when its markers are
(`view/layout.json`, so whoever opens the file sees it the same way). What it keeps for you (the language, the
theme, the recent files, the panels' arrangement, the keys, the channel layout of each recording without one of its
own) is a small file in the OS's config directory (`wireskein/gui.json`). It needs Rust 1.95 to build (eframe 0.38).

The screen has one place for each thing: a bar on the left (Capture, Results, Channels, Find, Measure; Settings at its
foot) with one side beside it, the waveform with the results list, the text and the tools opened under it, and the
details of what is chosen; the capture settings changed most (device, channels, rate, length, trigger) and Capture
on the bar at the top. It is fixed until View → Arrangement → Fixed arrangement is turned off; then every panel is
dragged, split and put in a window as wanted, and an arrangement is kept by a name.

Results says what was found, and comes to the front when a recording is opened or captured
(filled in once the analysis ends): a line that says what to look at first, then the recording (its length, rate, channels, and any data lost, where and how
much), the buses found (protocol, channels, confirmed / likely / ambiguous, items, errors, unread), the reading's
quality (a bus whose clock is too fast for the rate and the rate it needs, a noisy channel, a channel stopped or
oscillating) and the verdict (a test run's results, the measurements' limits, the protocol tables' checks). A row
shows its place (a bus: the waveform and the results list on its first item); a rate too low offers "Capture again
at this rate", which sets it in the capture's settings. The same summary is `GET /api/summary` (`wireskein-summary/1`,
[ai-guide](docs/ai-guide.md) §2.1). Save (`Ctrl+S`, File → Save) writes the markers, notes, hints and channel
layout into the recording's file; a capture held in memory asks where at its first save.

Capturing (the Capture side, or the bar at the top; choose the channels and capture: no bus or name has to be given,
the lines are recorded by the device's own names and the analysis finds the buses; `F5` to start, `Shift+F5` to stop, `Ctrl+F5` for the same capture again): the devices
the drivers see (the demo device and OEP probes; a kind that could not look says why), a device opened for what it
is and what it can do, and a form built from that (never a screen per device): the lines with their ids and the
names to record, the rate the device takes with the lines chosen, samples or seconds, one-shot, repeat (segments) or
stream, a trigger and samples before it where the device has one, the threshold where it sets one, reduced lines,
stop or go on at a loss, and where to write it; its analog lines and a trigger on one at a voltage where it has
them, and the settings it declares beyond these (arming, the trigger's timeout, a glitch filter, hysteresis, a UART
link's speeds, the analog rate: each drawn from its type, range, default and help, `Caps::options`). What the device refuses is said on the field it is about, before
anything is sent. While it runs: received bytes, the backlog waiting to be written against its budget, and losses,
as numbers and bars. The result opens as the recording (a loss shows it as a failure, what came kept), in memory
until saved as `.wireskein` or written as it ends. Forms are kept as named presets. A device is held only while it
captures (an OEP probe's lease included). The waveform is drawn while it captures. Try it without hardware:
`demo:counter`, `demo:buses` (UART, I2C and SPI to read), `demo:analog` (UART and I2C as voltages, and a sine), or `demo:counter?drop=3` for a loss.

## The web app (web/, in development)

The latest release's is on GitHub Pages, nothing to install: <https://open-embedded-probe.github.io/wireskein/> (recordings are opened in the page and
stay in the browser; nothing is uploaded). Two recordings to try it with:
[an I2C and an SPI](https://open-embedded-probe.github.io/wireskein/?file=examples/mixed-1.wireskein) and
[another mix](https://open-embedded-probe.github.io/wireskein/?file=examples/mixed-0.wireskein) (generated ones, `tests/data/examples`). More, each with its explanation (a bus that works, and what goes wrong on one):
[sample waveforms, explained](https://open-embedded-probe.github.io/wireskein-samples/). The site is put
there by the release (not by a beta), and by the *Build* workflow started by hand with `pages` ticked (to look at a
build in a browser: the site is replaced by it).

Each release also has it built as `wireskein-web-VERSION.zip` (with its `.sha256`), beside the app's archives: unzip it
and serve it (`node tools/serve.mjs` in the folder, Node.js 22.12 or later, then http://127.0.0.1:8080/; or put its
`dist/` on any static web server: the page needs http(s), not a file opened from disk). To build it from source:

```sh
cargo install --locked wasm-bindgen-cli --version 0.2.130   # once; and rustup target add wasm32-unknown-unknown
web/build.sh                                  # the core for wasm32, its JS glue, npm ci, vite -> web/dist
cd web && node tools/serve.mjs --files ../tests/data          # http://127.0.0.1:8080/
# http://127.0.0.1:8080/?file=files/examples/mixed-1.wireskein   or   ?synth=1e8   (&bench=1&report=1: the bench)
```

The same GUI core in the browser: `crates/wireskein-view-wasm` wraps it with wasm-bindgen, its session runs in a Web
Worker (jobs stepped between frames, frames first; made-up lines' summaries in workers of their own, analyze and
decode in another), and the page (Solid, dockview,
WebGPU or WebGL2) only draws the frames the core makes and sends it commands. Its screen is laid out as the desktop
app's (the same ribbon, line of results, lists below the waveform, line at the top, menus and settings; on a phone's
screen each group of the ribbon is a button that opens a sheet from the foot), with its elements where a browser allows them: channel layout, markers, time bases, cursors and measurements, a decode by hand, results lists,
the buses found and their confidence, a second recording compared under the main one, the measurements table, every
period with its histogram, the pattern search, a span typed in a view's bar, several recordings as tabs (a core worker
each), a claim corrected and read again with its hints, terminals of the text read on a bus, the analysis exported
(JSON) and its annotations kept in the file, the command palette and keys, English and Japanese; exports are downloads (a
list as CSV / JSON, the selected range as a .wireskein with its markers, the view as PNG). Recordings come from the
file picker, a drop on the window or a URL; nothing reads a path. Served by `wireskein gui` it saves a recording back
in place and opens test runs (above); from a static host a save is a download and runs stay in the desktop app.
It captures from OEP probes on USB, over WebUSB, in a browser that has it (Chrome and Edge on a computer): *Add a USB
probe…* once, and the probe is in the device list from then on. The page has to be served over HTTPS or from this
computer (localhost). The probe's own serial port, TCP and sigrok's devices are the desktop app's, and the demo
device, made in the page, works in every browser.
`node tools/webusb.mjs` checks that path in a headless Chrome with no hardware (oep-client-python's virtual bench
behind a stand-in for the browser's USB).
`node tools/smoke.mjs` checks the built app in a headless Chrome. `node tools/shake.mjs` works it at random (whatever is on the screen pressed, dragged, typed into) and prints the few steps a failure needs. `node tools/shots.mjs OUT` takes pictures of the screen's states at three widths (`--stretch 50`: every text half as long again) and prints what is wider than its room. On GitHub, the *Web smoke* workflow (`.github/workflows/web-smoke.yml`) builds the app, runs these in the runner's Chrome and keeps the pictures as an artifact: on a push to main that touches the web app or its core, or started by hand. The built files are not in git.

## WireSkein files (.wireskein) and conversion

A WireSkein file (`.wireskein`, a zip) holds a capture and what goes with it: attachments, notes, markers and decode annotations. Tools tell it apart by its content, not its name. A capture keeps each channel at its own sample rate. A probe that decimates some channels to fit its link (every 32nd sample, say) stores only the samples it took, with `step=32`. Nothing is repeated to fill the gaps, so a viewer can show exactly the samples that exist. The module `wireskein.capture` reads and writes it with the standard library only (numpy only to turn a line into its changes):

```python
from fractions import Fraction
from wireskein import capture as wc

part = wc.Part(n, [
    wc.Channel("PA5", wc.pack(pa5_samples), n),                 # samples: one byte per sample, 0 or 1
    wc.Channel("PB0", wc.pack(pb0_samples), n // 32, step=32),  # a channel kept at 1/32 of the rate
], {"start_ns": seg.start_ns, "start_uncertainty_ns": seg.start_uncertainty_ns})
wc.write("c.wireskein", wc.Capture(100_000_000, [part]))
channels = wc.from_interleaved(data, ["PA5", "PA7"], width=8)    # a probe's stream: width bits per sample, bit k = channel k

cap = wc.read("c.wireskein")                                     # every part, with what was lost (cap.lost)
initial, edges = cap.parts[0].channel("PA5").changes()           # ticks from the part's tick 0
```

Analog channels can sit in the same file, each with its own rate and start time (`t0_ticks`), so an ADC whose real rate is not a whole number of logic ticks keeps its true timing. ADC values are kept raw with their linear conversion (`zero`, `scale_nv`), and how they were taken (pin, attenuation, reference voltage, the probe's factory calibration values) is stored too, whether or not the analysis uses it:

```python
wc.write("m.wireskein", wc.Capture(20_000_000, [wc.Part(n, [
    wc.Channel("CLK", wc.pack(clk_samples), n),
    wc.analog_raw("VBUS", raw_values, Fraction(80_000_000, 1667), width=16, value_bits=12, zero=0, scale_nv=805_860,
                   pin=22, attenuation_db=12, reference={"source": "vdd", "mv": 3300}),
    wc.analog_volts("SINE", volts, 1_000_000),                     # volts, e.g. from sigrok or Saleae
])], meta={"probe": {"chip": "ESP32-P4", "calibration": {"scheme": "curve-fitting-v1", "raw": "..."}}}))
```

In a recorded run, pass the same channels to `rec.capture(t, tick_hz, channels=[...])`.

`wireskein capture --source sigrok:<driver>` takes analog channels too (`--channels CLK=D0,VBUS=A0`). The analysis reads the logic channels, and the analog ones that are digital signals (at a threshold found from their samples; `--threshold` sets it); the checks read analog channels too (`voltage()`, and `threshold=` on the logic checks). The format is specified in `docs/wireskein-format.md`.

A probe's analog start time is an estimate (an ADC may start some hundred microseconds off and run a little fast or slow). When the same signal is on a logic channel and an analog channel (the same net wired to both, or a marker pulse), `wireskein align` finds the offset and the time scale from its edges and stores them as `attach/alignment.json`; the samples and stored times are not changed:

```sh
wireskein align m.wireskein --reference SYNC --via SYNC_A --threshold 1.0,2.3 --save
# SYNC_A against SYNC: start +197.890 us, scale +1490.7 ppm, 166/166 edges matched, residual 5.665 us
```

Other tools read the result from `attach/alignment.json` (wireskein-format §5.1). A periodic signal is ambiguous when the start may be off by more than its period: give `--max-offset`, or align on an irregular marker pulse.

Captures from two probes taken at the same time line up the same way, from a signal both saw (wired to a pin of each):

```sh
wireskein align B.wireskein --to A.wireskein --reference SYNC --via SYNC --save
# B.wireskein onto A.wireskein: tick 0 at +3699.999 us, clock -79.98 +- 0.02 ppm, 264/264 edges matched, residual 0.031 us
```

The result goes into B's `alignment.json` (with A's identity); neither file's samples change. The viewer's compared recording (Compared: Open…) then draws B's channels under A's on A's time axis, aligned by the files' alignment (`align.between()` in Python).

A WireSkein file can also carry anything else about the capture: acquisition settings, a wiring note, analysis results. Attachments are named files (text, JSON or bytes) and can be replaced. Notes form an append-only log, one entry per call, with its time. Both can be added to an existing file without rewriting the channels:

```python
wc.attach("c.wireskein", "probe.json", {"fw": "1.2", "plan": plan})   # dict / list -> JSON, str -> text, bytes as is
wc.note("c.wireskein", "PA5 looked noisy; shorter wire next time")
wc.note("c.wireskein", {"i2c": transactions}, kind="analysis")
wc.attachments("c.wireskein"), wc.notes("c.wireskein")
```

```sh
wireskein info c.wireskein                                  # channels and rates, metadata, attachments, notes
wireskein states c.wireskein --pin PB6                      # each line as levels, waves and the odd pulses between
wireskein note c.wireskein "re-captured after reflow"
wireskein attach c.wireskein setup.txt --text "10k pull-ups on SDA/SCL"
wireskein attach c.wireskein scope.png scope.png            # any file
```

`rec.capture(..., attachments={...})` stores attachments with a capture of a recorded run. Attachments and notes go along when a capture is converted to `.sr` and back.

Convert between formats on the command line (the format follows the extension):

```sh
wireskein convert c0001.wireskein c0001.sr     # for PulseView: one rate, slow channels repeated
wireskein convert c0001.sr c0001.wireskein     # back: channels get their real rate again
wireskein convert c0001.wireskein c0001.vcd    # GTKWave etc.: only the changes, each channel at its own rate
wireskein convert saleae.vcd s.wireskein       # a VCD from elsewhere: the tick is the common divisor of its times
wireskein convert long.sr part.wireskein --from 0.1 --to 0.5   # an excerpt, seconds from the start (meta.excerpt)
```

A `.sr` has one sample rate for all channels, so slow channels are repeated to the fastest rate there. The real rate of each channel is kept in `wireskein.json` inside the `.sr`. sigrok ignores this file, and WireSkein reads it back. In PulseView, the repeated samples look like real ones.

A logic `.sr` is converted a block of samples at a time, straight into the WireSkein file: a capture of any length (a long stream at a high rate, gigabytes) in a block's memory. `--from` / `--to` write only a stretch of it.

## Decoding a capture

```sh
wireskein analyze capture.wireskein          # a WireSkein file, a sigrok .sr, a VCD or a CSV (an oscilloscope's too)
wireskein analyze capture.sr --hint '{"protocols": ["i2c"]}'
wireskein analyze m.wireskein --threshold TX=1.0,2.3        # an analog channel read as logic there (else at a threshold found from its samples)
wireskein analyze capture.sr --mode all --out result.json
wireskein segments capture.sr --results                   # a capture with marker lines on a UART
```

`--hint` restricts what is tried. It can name protocols, or give pins with their roles and baud rates. The result is still scored by the decoders' own checks.

When the wiring is known (a run that drove a part through its bus), `wireskein decode` gives the buses a spec names, decoded with exactly those roles however little a short case shows, every part of the capture on its own, with what was not read and what was lost beside them ([docs/analysis-format.md](docs/analysis-format.md)):

```sh
wireskein decode c0001.wireskein --spec '{"buses": [{"protocol": "i2c", "pins": {"scl": "SCL", "sda": "SDA"}}]}' --out analysis.json
```

```python
from wireskein import capture
from wireskein.decode import analyze, export

cap = capture.read("capture.wireskein")                             # or .sr / .vcd / a format added
res = analyze(cap, {"protocols": ["spi"]})                          # a capture of several parts: cap.parts[k]
doc = export(res, cap)
capture.write("capture.vcd", cap)                                   # by the name: .sr, .vcd, else WireSkein
```

After each bus, `decode` and `analyze` say how it read on stderr: frames read and ok, unread stretches, the clock's
speeds, and when it did not read well, whether the sample rate is too low for the clock (with the rate to capture at,
the least and the best) or the lines carry noise (glitches, ringing). How to capture so that it reads, and what to
do about each: [docs/capturing.md](docs/capturing.md).

A long capture (gigabytes) is read a block at a time and analysed in pieces, memory bounded whatever its length
([docs/long-captures.md](docs/long-captures.md)):

```sh
wireskein survey long.sr                                   # how each line moves over the whole, read once
wireskein decode long.sr --spec spec.json --split workers=4 --items items.ndjson --out analysis.json
wireskein analyze long.sr --pins SWCLK,SWDIO --split max_edges=500000
```

## Stability

Until version 1, breaking changes are allowed and backward compatibility is not kept.

- Every format is number 1 until version 1 (`wireskein/1`, `wireskein-run/1`, `wireskein-analysis/1` and the parts of a file), also through incompatible changes; from version 1 on an incompatible change raises the number, an addition does not. A reader refuses a number it does not know, with a clear error, and ignores keys it does not know; older numbers are not read.
- Additions (new keys, new arguments) keep the current meaning by default.
- `wireskein._engine` is internal.

## Repository layout

```text
src/wireskein/          the package (capture, runlog, verify, decode, sources, cli, _engine, decl/ data)
tests/                  pytest (tests/data: real captures and examples)
eval/                   measuring what analyze infers: the corpus with ground truth and the scripts (not packaged)
docs/                   specifications and design decisions (English and Japanese)
tools/                  fetching the viewer, release scripts
packaging/              the desktop app's installers and portable archive (package.py, cargo-packager), its icons and file types
```

To measure the inference: `uv sync`, then `cd eval && uv run python evaluate.py --set heldout`. See [eval/README.md](eval/README.md).

## Development

Needs Rust (stable; `rust-version` in Cargo.toml) as well as uv: `uv sync` builds the Rust core into `src/wireskein/` (ignored by git), again when the Rust changes.

```sh
uv sync                          # builds the Rust core (wireskein._core)
uv run pytest                    # the default: the Rust core for every part
WIRESKEIN_RUST=none uv run pytest   # Python's parts
cargo test --workspace --exclude wireskein-py
uv build                         # the sdist and a wheel for this machine
```

## Release

Releases use GitHub Actions, the same way as pytest-embedded-arduino-cli.

1. Update the `## Unreleased` section of `CHANGELOG.md`.
2. Run the `Release` workflow manually and enter the version (`X.Y.Z`).
3. The workflow does the rest. It updates the version in `pyproject.toml`, `src/wireskein/__init__.py` and the Rust crates, moves the changelog entries under the new version, runs the tests, commits, tags `v<version>`, then builds from the tag (`build.yml`: the wheels for five platforms and the sdist, the app's installers and portable archives by packaging/package.py with cargo-packager, checked for what they hold), creates a GitHub Release with them, and publishes the wheels and the sdist to PyPI. Nothing built is kept in git.

PyPI publishing uses Trusted Publishing.

## License

MIT
