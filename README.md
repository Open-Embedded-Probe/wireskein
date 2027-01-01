# WireSkein

![WireSkein: open-source logic analyzer library](https://raw.githubusercontent.com/Open-Embedded-Probe/wireskein/main/docs/images/wireskein-top.jpg)

[日本語 README](https://github.com/Open-Embedded-Probe/wireskein/blob/main/README.ja.md)

WireSkein reads what a logic analyzer recorded: it finds by itself which lines carry which bus, and says what was sent. What it reads can be looked at on a screen, held to expectations in a test, or handed to a script or an AI agent. MIT license.

[![A UART, an I2C and an SPI, each with what it says written under it](https://raw.githubusercontent.com/Open-Embedded-Probe/wireskein/main/docs/images/reading.svg)](https://open-embedded-probe.github.io/wireskein/)

**Try it now, with nothing to install**: open the [browser version](https://open-embedded-probe.github.io/wireskein/) and press *Try the demo* for the recording in this picture, or drop a `.wireskein`, `.sr`, `.vcd` or `.csv` of your own on it (the file stays in your browser). No protocol, pin or speed is set: they are found.

## What it does

- **Finds the buses and reads them.** UART, I2C, SPI, CAN, USB, SWD, JTAG, I2S, 1-Wire and some thirty more; some 300 parts on I2C and SPI by name; the modules that join by a UART. Lines that are no bus are told too: a button that bounces, a rotary encoder, a motor's PWM. → [What WireSkein reads](https://github.com/Open-Embedded-Probe/wireskein/blob/main/docs/supported.md)
- **Says how sure it is.** Each bus comes with its grounds: confirmed, likely or ambiguous. What could not be read, lost data and a rate too low for the signal are said, not hidden.
- **Checks a test's waveforms.** What the lines should do is written in code, and `wireskein verify` answers OK or NG with the measured values, as text, JSON and JUnit XML. → [Testing with captures](https://github.com/Open-Embedded-Probe/wireskein/blob/main/docs/capture-test-guide.md)
- **Works with the device you have.** OEP probes (an ESP32-P4 board, say), everything sigrok-cli drives, Saleae, PicoScope, Digilent, oscilloscopes on the network, and the files they save. → [Devices](https://github.com/Open-Embedded-Probe/wireskein/blob/main/docs/tutorial.md#31-the-devices-you-can-use)
- **Keeps logic and voltages in one file**, each line at its own rate and with only the samples that were taken. A voltage that is a digital signal is read like any other line.

## Three ways to use it

| | For | Where to begin |
| --- | --- | --- |
| **The app** (`wireskein-gui`, and the [browser version](https://open-embedded-probe.github.io/wireskein/)) | Looking at a waveform: capture, what was read on the waveform itself, measure, find, compare | [Your first logic analyzer](https://github.com/Open-Embedded-Probe/wireskein/blob/main/docs/tutorial.md), then [Using the app](https://github.com/Open-Embedded-Probe/wireskein/blob/main/docs/app.md) |
| **The command line and Python** (`wireskein`) | Capture to verdict without a screen, in scripts, pytest and CI | [Advanced guide](https://github.com/Open-Embedded-Probe/wireskein/blob/main/docs/guide-advanced.md) |
| **An AI agent** (`wireskein mcp`) | Having an agent capture, read and judge, over MCP | [WireSkein for AI agents](https://github.com/Open-Embedded-Probe/wireskein/blob/main/docs/ai-guide.md) |

Something does not work, and you wonder what it looks like on the wire? See the [sample waveforms, explained](https://open-embedded-probe.github.io/wireskein-samples/): a sensor that does not answer, garbled text, an edge that rings.

## Install

**The app**: take the installer from the [latest release](https://github.com/Open-Embedded-Probe/wireskein/releases/latest) (Windows `.msi`, macOS `.dmg`, Linux `.deb` or `.AppImage`), or the portable version, which installs nothing. Python is not needed.

**The command line and Python** (3.11 or newer):

```sh
pip install wireskein              # or: uv add wireskein
pip install "wireskein[oep]"       # to capture from OEP probes too
```

Ready-made wheels are for Linux (x86_64, arm64), macOS (arm64) and Windows (x86_64); elsewhere pip builds it, which needs Rust. `wireskein-rs`, in each release, is the same command line without Python.

## The command line in a minute

With no hardware: capture from the demo device, and ask what is in the recording.

```sh
wireskein capture --source demo:buses -o demo.wireskein
wireskein summary demo.wireskein
```

```text
demo.wireskein: 0.1 s at 10 MS/s, 8 channels, complete
spi   confirmed  clk=SCLK cs=CS miso=MISO mosi=MOSI with SPI NOR flash  20 transfers, 0 errors
i2c   confirmed  scl=SCL sda=SDA  40 transactions, 0 errors
uart  confirmed  data=TX 115150 baud  20 lines, 0 errors
uart  confirmed  data=RX 57598 baud  20 lines, 0 errors
quality: the rate is enough for every clock, no noise, no line stopped
```

`wireskein analyze demo.wireskein` gives all of it as JSON, `wireskein gui demo.wireskein` shows the waveform in a browser.

### In a test

Write what should be on the lines beside what the test does:

```python
from wireskein import sources
from wireskein.runlog import Recorder, i2c, uart

rec = Recorder("run1", target="demo")
with rec.section(1, "boot", expect=[
    uart("TX", 115200, text="Hello, wireskein!\r\n"),
    i2c("SCL", "SDA", [{"addr": 0x50, "rw": "write", "bytes": [0x00]},
                       {"addr": 0x50, "rw": "read", "bytes": [0x12, 0x35]}]),    # wrong on purpose: it sends 0x34
]):
    lines = [("TX", "D0"), ("SCL", "D1"), ("SDA", "D2")]
    rec.capture_from("demo:buses", sources.Request(lines, rate_hz=1_000_000, samples=5_000))
rec.close()
```

`wireskein verify run1` then says what fits and what does not, and ends with exit code 1:

```text
OK  boot  uart  c0001.wireskein  [a bit 8.681 us: 8.68 samples of 1 us]
NG  boot  i2c  c0001.wireskein  transactions differ: #1 want 0x50 read [12 35:NACK], got Sr 0x50 read [12 34:NACK] P  ...
1 ok, 1 ng, 0 unchecked, 0 measured, 1 notice (1 segments, 1 captures)
```

What could not be checked (a pin not captured, say) fails as well, unless told otherwise. In pytest, [pytest-embedded-wireskein](https://github.com/Open-Embedded-Probe/pytest-embedded-wireskein) records and checks each test.

## Documents

| To | Read |
| --- | --- |
| Use a logic analyzer for the first time | [Your first logic analyzer](https://github.com/Open-Embedded-Probe/wireskein/blob/main/docs/tutorial.md) |
| See whether a bus, a part or a file is read | [What WireSkein reads](https://github.com/Open-Embedded-Probe/wireskein/blob/main/docs/supported.md) |
| Read a bus that does not read well | [Capturing well](https://github.com/Open-Embedded-Probe/wireskein/blob/main/docs/capturing.md) |
| Read, write and convert recordings | [Recordings as files](https://github.com/Open-Embedded-Probe/wireskein/blob/main/docs/files.md) |
| Add a protocol, a part or a meter of your own | [Your own analysis](https://github.com/Open-Embedded-Probe/wireskein/blob/main/docs/extending.md) |
| Look up a command, an option or a Python name | [The command line and the Python API](https://github.com/Open-Embedded-Probe/wireskein/blob/main/docs/interface.md) |
| See all of them | [The list of documents](https://github.com/Open-Embedded-Probe/wireskein/blob/main/docs/README.md) |

## Open Embedded Probe

[Open Embedded Probe (OEP)](https://github.com/Open-Embedded-Probe/oep-spec) is an open protocol between a small board wired to the chip you develop on and the software on your PC. One such probe is a debugger, a console to the target, a test fixture and a logic analyzer at once. An ESP32-P4 as the probe captures 16 lines at 20 MS/s, up to 2 lines at 160 MS/s; the firmware is [oep-probe-arduino](https://github.com/Open-Embedded-Probe/oep-probe-arduino).

## Status

**Beta.** Until version 1, breaking changes happen and older formats are not read on. Every format keeps the number 1 until then; a reader refuses a number it does not know and ignores keys it does not know. What is meant to stay and what may change is marked in [the command line and the Python API](https://github.com/Open-Embedded-Probe/wireskein/blob/main/docs/interface.md); changes are in the [changelog](https://github.com/Open-Embedded-Probe/wireskein/blob/main/CHANGELOG.md).

Building it, its tests and the release are in [CONTRIBUTING](https://github.com/Open-Embedded-Probe/wireskein/blob/main/CONTRIBUTING.md).

## License

MIT
