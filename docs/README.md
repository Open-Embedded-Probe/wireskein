# WireSkein documents

[日本語](README.ja.md)

New here? Begin with *Your first logic analyzer*. The repository's [README](../README.md) gives an overview of WireSkein; for example waveforms, and how the signals and circuits behind them work, see the [samples](https://open-embedded-probe.github.io/wireskein-samples/). Each document has a Japanese version (`*.ja.md`) with the same content.

## Using it

| Document | Contents |
| --- | --- |
| [Your first logic analyzer](tutorial.md) | For a first logic analyzer: once around with the demo, then choosing a device, the rate and channels, wiring, capturing your own circuit, reading the results, and what to do when it does not read well |
| [Using the app](app.md) | For looking things up: installing, what is on the screen, the capture's settings, the files that open, what the marks and frames on the waveform mean, saving, tidying a long recording |
| [Capturing well](capturing.md) | When a bus does not read well: a rate too low for its clock or noise on the lines, telling which from what the analysis says, and what to do about each |
| [Long captures](long-captures.md) | Captures of gigabytes: looking at one first (`survey`), keeping a stretch or some lines (`convert`), analysing it in pieces with bounded memory |
| [When a device cannot be used](device-report.md) | A capture device that is not found, fails or gives wrong values: what to check first, how to make a report of what was said to it, what is in the report, how to send it |
| [What WireSkein reads](supported.md) | The list: buses, the modules on a UART, the parts on I2C and SPI by name, lines that are no bus, files |
| [Recordings as files](files.md) | Outside the app: notes and attached files, converting, lining two recordings up, reading and writing them in Python |
| [Terms](glossary.md) | The words the documents use for WireSkein's things and the Japanese word for each |

## From tests, CI and AI agents

| Document | Contents |
| --- | --- |
| [Advanced guide: capture, analyse and judge without the waveform](guide-advanced.md) | For those past the tutorial: the two command lines, capturing, analysing, reading the JSON and the exit codes, verdicts, Python, CI (pytest, JUnit, GitHub Actions), whole flows, AI agents (MCP, the local API), and when to go back to the GUI |
| [Testing with captures](capture-test-guide.md) | How to record a test run, capture windows, the list of checks, how to choose tolerances |
| [WireSkein for AI agents](ai-guide.md) | For an AI agent using WireSkein (MCP, the command line, the desktop app's API) and the person setting it up: which way in, saving tokens (the summary first, narrowing the output, measured sizes), the steps for a recording not known, a test that failed and a capture, reading the verdicts and what was not read, what not to do, a cheat sheet to paste |
| [Markers](markers.md) | Heading markers and the segment rules |

## Adding to it

| Document | Contents |
| --- | --- |
| [Analyses of your own](extending.md) | Which way to add what WireSkein does not have (protocols, definitions, device packs, marker dialects, checks, a test's own verdicts), what every addition follows, results in the viewer |
| [Protocols of your own](protocols.md) | Adding a protocol to the analysis and the checks: one that rides on UART, SPI or I2C (Python), or one on the wire itself (a TOML definition), each with an example |
| [Adding a capture device](devices.md) | The drivers' interface (find, open and hold, what a device can do, capture, stop), adding a driver with the demo device as the example, devices that keep samples in their memory or need firmware sent, writing a protocol by watching the device (usbmon, Wireshark) without reading GPL code |

## Specifications

| Document | Contents |
| --- | --- |
| [The command line and the Python API](interface.md) | `wireskein` and `wireskein-rs` (subcommands, options, exit codes, stdout and stderr, environment variables, where the two differ) and the public Python modules, each marked stable or provisional (a proposal for 1.0) |
| [The analysis format](analysis-format.md) | `wireskein-analysis/1`: what `decode` and `analyze` write |
| [The run format](run-format.md) | Recorded test runs (`run.json`) and check results |
| [The WireSkein file format](wireskein-format.md) | The `.wireskein` specification: container, `capture.json`, channel `encoding`s, attachments, notes, markers, annotations, relation to `.sr` and VCD |

## Aims and design

| Document | Contents |
| --- | --- |
| [Purpose and scope](concept.md) | The problems to solve, the properties that matter, what is out of scope |
| [Design decisions and reasons](design.md) | Versions and compatibility, implementation language, the decoding stages and verdicts, how checks work, evaluation |
