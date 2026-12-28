# WireSkein documents

[日本語](README.ja.md)

The repository's [README](../README.md) gives an overview of using WireSkein. This folder holds the specifications and the design decisions. Each document has a Japanese version (`*.ja.md`) with the same content.

| Document | Contents |
| --- | --- |
| [Your first logic analyzer](tutorial.md) | For a first logic analyzer: once around with the demo, then choosing a device, the rate and channels, wiring, capturing your own circuit, reading the results, and what to do when it does not read well |
| [Using the app](app.md) | For looking things up: installing, what is on the screen, the capture's settings, the files that open, what the marks and frames on the waveform mean, saving, tidying a long recording |
| [Capturing well](capturing.md) | When a bus does not read well: a rate too low for its clock or noise on the lines, telling which from what the analysis says, and what to do about each |
| [Long captures](long-captures.md) | Captures of gigabytes: looking at one first (`survey`), keeping a stretch or some lines (`convert`), analysing it in pieces with bounded memory |
| [Purpose and scope](concept.md) | The problems to solve, the properties that matter, what is out of scope |
| [Design decisions and reasons](design.md) | Versions and compatibility, implementation language, the decoding stages and verdicts, how checks work, evaluation |
| [The WireSkein file format](wireskein-format.md) | The `.wireskein` specification: container, `capture.json`, channel `encoding`s, attachments, notes, markers, annotations, relation to `.sr` and VCD |
| [The run format](run-format.md) | Recorded test runs (`run.json`) and check results |
| [Advanced guide: capture, analyse and judge without the waveform](guide-advanced.md) | For those past the tutorial: the two command lines, capturing, analysing, reading the JSON and the exit codes, verdicts, Python, CI (pytest, JUnit, GitHub Actions), whole flows, AI agents (MCP, the local API), and when to go back to the GUI |
| [The command line and the Python API](interface.md) | `wireskein` and `wireskein-rs` (subcommands, options, exit codes, stdout and stderr, environment variables, where the two differ) and the public Python modules, each marked stable or provisional (a proposal for 1.0) |
| [The analysis format](analysis-format.md) | `wireskein-analysis/1`: what `decode` and `analyze` write |
| [Analyses of your own](extending.md) | Which way to add what WireSkein does not have (protocols, definitions, device packs, marker dialects, checks, a test's own verdicts), what every addition follows, results in the viewer |
| [Protocols of your own](protocols.md) | Adding a protocol to the analysis and the checks: one that rides on UART, SPI or I2C (Python), or one on the wire itself (a TOML definition), each with an example |
| [Markers](markers.md) | Heading markers and the segment rules |
| [Testing with captures](capture-test-guide.md) | How to record a test run, capture windows, the list of checks, how to choose tolerances |
| [WireSkein for AI agents](ai-guide.md) | For an AI agent using WireSkein (MCP, the command line, the desktop app's API) and the person setting it up: which way in, saving tokens (the summary first, narrowing the output, measured sizes), the steps for a recording not known, a test that failed and a capture, reading the verdicts and what was not read, what not to do, a cheat sheet to paste |
| [Adding a capture device](devices.md) | The drivers' interface (find, open and hold, what a device can do, capture, stop), adding a driver with the demo device as the example, devices that keep samples in their memory or need firmware sent, writing a protocol by watching the device (usbmon, Wireshark) without reading GPL code |
| [Terms](glossary.md) | The words the documents use for WireSkein's things and the Japanese word for each |
