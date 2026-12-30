# Analyses of your own

[日本語](extending.ja.md)

WireSkein turns a capture into what a reader needs - the buses on it, their messages, whether a test held - so the samples themselves need not be read. What is not built in is added in one of two ways, and neither runs code of yours inside WireSkein:

- **Tables** in a definitions directory, for what rides on the buses WireSkein reads: protocols of your own, device packs, marker dialects. A table reads what the analysis exports, so it works whatever finds the buses, and in any program that reads the analysis format.
- **Documented formats** in and out, for anything a table cannot say: a capture file goes in, the analysis and the run's verdicts come out as JSON, and your own code reads them.

What neither covers (a bus WireSkein does not read, a line coding, a check kind, a file format) is a request for WireSkein itself: propose it.

## 1. Which way

| You want | Use | Details |
| --- | --- | --- |
| Frames that ride on a UART, SPI or I2C (a start byte, a length, a CRC) | A protocol table, `[frame]` | [Protocols](protocols.md) §2 |
| A higher layer in CAN, LIN or DMX512 frames (a node's readings, a counter, a check byte) | A protocol table, `[frame]` on `"can"` / `"lin"` / `"dmx512"` | [Protocols](protocols.md) §1, §2 |
| Text commands on one UART line and their answers on another (AT commands, a shell) | A protocol table, `[lines]` on `"uart_pair"` | [Protocols](protocols.md) §3 |
| The registers and commands of a device on I2C or SPI named | A device pack under `devices/` | [Device packs](../src/wireskein/decl/devices/README.md) |
| The marker lines of your own test logs read as segments | A marker dialect under `markers/` | [Markers](markers.md) §4 |
| A protocol a table cannot say (state across frames, reassembly, a calculation of its own) | Your code on the analysis's output: `wireskein analyze FILE` (or `wireskein.decode.analyze_file`) and the bus's layers | [Analysis format](analysis-format.md) §4 |
| A judgement only one test makes | `wireskein.verify.sections(run)`, an analysis of the segment, `rec.result(...)` | [Guide](capture-test-guide.md) §3.3 |
| Captures in a file format WireSkein does not read | Convert them to a WireSkein file with `wireskein.capture` (`logic`, `analog_volts`, `Part`, `Capture`, `write`) | [File format](wireskein-format.md) |
| Something to look at, not to judge | Read the capture in Python (`wireskein.capture`, `wireskein.decode`) and put what you find in the file (§3) | [File format](wireskein-format.md) §5 |
| Readings of a meter on a serial port that WireSkein does not know | A definition file, `meter:./mine.toml@PORT` | §6 |
| Readings of any other device | A program of yours that prints them, `readings:` | §7 |
| A kind of capture device WireSkein does not have | A driver added to WireSkein itself (Rust), not a plug-in | [Adding a capture device](devices.md) |
| A bus, a line coding, a check kind WireSkein does not have | Not an extension point | Propose it |

The ways stack: the analysis finds the buses, a protocol table, a device pack or a marker dialect reads what rides on them, a test's `protocol(...)` check judges it, and its messages end up as annotations and markers in the file.

## 2. A definitions directory

```
my_definitions/
  protocols/acme_link.toml        protocols of your own (wireskein-protocol/1)
  devices/i2c/acme/sensor.toml    device packs (wireskein-device/1)
  markers/acme.toml               marker dialects (wireskein-marker-dialect/1)
```

- **Adding it:** `wireskein --definitions DIR <command> ...` on the command line (repeatable; `wireskein-rs` reads the same, its tables run by the core: [interface](interface.md) §6), `wireskein.plugins.add_definitions(DIR)` in a script or a test (`remove_definitions(DIR)`), or the environment's `WIRESKEIN_DEFINITIONS` (directories separated by the path separator; the command line sets it, so a split read's worker processes have them too). In either app, the settings' *Analysis* page (the web app: the analysis settings) takes one (the web app: chosen in the browser): its device packs are read, its protocol tables run as on the command line, and its marker dialects read the marker lines on the UART buses as `wireskein segments` does, each table's and dialect's outcome under it.
- **Written in the app:** *Definitions written here* (both apps: the *Analysis* tab's *More*) takes a place in the directory (`protocols/x.toml`, `devices/<bus>/.../x.toml`, `markers/x.toml`) and its text; *Apply* puts it on the recording at once, as that file in a directory would be, and its outcome shows under it (a pack's device found on which bus; a table's checks passed and failed on each bus; a marker dialect's segments on which bus; what is wrong). Templates start one; the field colours the TOML and offers the keys, values and sections that may be written at the cursor. A table whose checks hold raises its bus's score and verdict, as on the command line, and is in the analysis and the annotations the app writes out. A marker dialect's segments of the marker lines on a UART bus are layers of that bus, a level each, as `wireskein --definitions DIR segments` reads them ([markers](markers.md) §5; not in what the app writes out). Both apps' analysis reads device packs and runs protocol tables, with WireSkein's core (`wireskein_core::declared`: Python's `wireskein._declared` in Rust, the same messages and checks; its patterns are Rust's `regex`, without look-around or back-references, and never take long). They are kept with the app's settings, not in the recording; *Write into a directory…* makes them a definitions directory for the command line and tests (docs/interface.md §7).
- **Checked when added:** a table in error (its format, a name, a bus, a check kind, a field it names) is refused then, not when a capture is read. A directory with tables at its top (`*.toml` beside `protocols/`) is refused: a protocol on the wire itself is part of WireSkein's analysis engine ([protocols](protocols.md) §5).
- **Names:** a protocol's is its owner's namespace and its own, `owner.name` (`acme.link`: lowercase letters, digits and `_`). WireSkein's own names have none (`src/wireskein/registry.toml`, the one ledger of them), so a name of yours never meets one of them, now or later. One name is declared once over all the directories added.
- **Read the documented shapes.** A table reads the bus as the [analysis format](analysis-format.md) exports it. Within a format number (`/1`) that does not change, so a table keeps working.
- **Show only what evidence carries.** A protocol counts the checks its frames pass and fail (a CRC, a sum, an answer that belongs to its command); the analysis believes it only above chance, and with no check passed it shows nothing.
- **Take the truth from elsewhere than what is tested.** Test a table on signals made apart from it: an encoder of your own in the test, or a probe sending with an established library (an OEP probe's ESP-IDF UART driver, say). The output of a device under test is never the truth.

## 3. Results in the viewer

- **Annotations:** `wireskein annotate FILE --save` (or `wireskein.decode.annotations_file` and `wireskein.capture.write_annotations`) writes the analysis as rows, the messages of a protocol of your own among them. A message's `text` is what the viewer draws for it (else its fields), its `level` (`ok`, `warn`, `error`) its colour, its `s` and `e` its span.
- **Markers:** `wireskein.capture.add_markers(path, [{"t": tick, "label": ..., "end"?: tick, "part"?: k}], by="my_tool")` puts markers of your own in the file, in place of the ones your tool put there before; others' stay. `wireskein.capture.markers(path)` reads them all. Verification writes its notices and changes the same way (`by: "verify"`).
- **Notes and attachments:** `wireskein.capture.note(path, ...)` and `attach(path, name, data)` keep anything else with the capture without rewriting its channels.

## 4. From an unknown capture to an analysis of your own

1. `wireskein analyze FILE` says what it finds: a UART `likely`, say, with its bytes but nothing above them.
2. `wireskein states FILE` and the bytes tell the shape: a start byte, a length, a checksum.
3. Write the table ([protocols](protocols.md) §2): the fields in order, the check over some of them.
4. Test it on signals made apart from it: the frames encoded and put on a line by an encoder of your own in the test (a UART frame is a start bit, the data bits least significant first, a stop bit), written as a capture with `wireskein.capture`; or a probe sending them with its UART driver.
5. `wireskein --definitions DIR analyze FILE` now reads the UART `confirmed` with its frames under `result`. Steps 3 to 5 also go round in either app's *Written here*: applied, the table is a layer of the bus by its name, with the checks it passed under it.
6. In a test, `protocol(NAME, "uart", {"data": PIN}, messages=[...])` checks the frames of a segment.

A protocol with no check of its own (plain text on one line, say) shows nothing in the analysis: give it one (an answer that matches, a field that counts, a fixed shape strict enough not to happen by chance), or read the lines in a test (`wireskein.verify.sections`, the analysis's `lines`) and judge them there.

## 5. Examples in the repository

`examples/` is a definitions directory: `wireskein --definitions examples analyze examples/protocols/demo_link_p4.wireskein`.

| Example | Shows |
| --- | --- |
| `examples/protocols/demo_link.toml` | Frames on UART and SPI: a start byte, a length, a flag in a byte, a CRC-8 as evidence |
| `examples/protocols/demo_cmd.toml` | Text commands and answers on a UART pair: the pairing as the evidence, events, levels for the viewer |
| `examples/protocols/demo_telemetry.toml` | Frames in CAN and LIN frames: a check byte seeded by the identifier, a counter per identifier, a text for the viewer |
| `examples/protocols/*_p4.wireskein` | Each sent by an OEP probe's ESP-IDF drivers (UART, TWAI) and captured, with what it sent in `*.truth.json` |
| `tests/test_protocols.py`, `tests/test_demo_cmd.py`, `tests/test_demo_telemetry.py` | The examples tested on signals made apart from them, the protocol check in a test, annotations and markers |
| `tests/test_plugins.py` | The names refused, a definitions directory from the command line and the environment |

## 6. A meter of your own

A multimeter, a supply or a load that gives readings by a serial port is described in a TOML file and named by its path: `wireskein capture --source meter:./mine.toml@/dev/ttyUSB0`. Kept in `meters/` beside WireSkein's settings (`~/.config/wireskein/meters/mine.toml` on Linux, `%APPDATA%\wireskein\meters\` on Windows) it is named without the path: `meter:mine@PORT`. A definition of yours goes before WireSkein's of the same name. Those WireSkein has are in `src/wireskein/decl/meters/`, good to start from.

A device that sends lines of text by itself:

```toml
format = "wireskein-meter/1"
title = "My load"
every_ms = 1000                       # how often a reading comes
lines = [["Voltage", "V"], ["Current", "A"]]
start = ["start"]                     # sent once as a recording begins (nothing when it needs none)
stop = ["stop"]                       # and as it ends

[link]
baud = 9600
frame = "8n1"                         # or 7o1, 7e1, 7n2

[text]
end = "\r"                            # what a line ends with
read = ["{Voltage}V,{Current}A,{}"]   # reads "11.90V,0.11A,00:02"
notes = ["OCP", "LVP"]                # lines that are no reading, kept with their time
```

- `{Voltage}` is the number of that line, up to the text that follows it. `{Voltage:7}` is exactly 7 characters. `{}` is anything, not looked at.
- The first pattern that fits a whole line is taken. A line that fits none is passed over; when nothing fits, the capture ends with an error that shows what came.
- `OL`, `----` and the like are "over range": no value.

A device that is asked, and says what it measures:

```toml
ask = ["FUNC1?\n", "MEAS1?\n"]        # sent in turn, every every_ms

[text]
end = "\n"
read = ["\"{mode}\"", "{value}"]       # "VOLT", then -2.758856E-05

[modes]                               # the line each mode is
"VOLT" = "Voltage"
"RES" = "Resistance"
```

With `{unit}` in the pattern (`{mode:2}{value:7}{unit:4}`) a prefix is counted in (`mV`, `kOhm`), and the names in `[modes]` have the unit after the mode: `"DC V"`.

A Modbus RTU device has `[modbus]` in place of `[text]`:

```toml
[modbus]
unit = 1                              # its address
function = 3                          # 3: holding registers, 4: input registers
address = 10                          # the first register read, and how many
count = 5
read = [
  { line = "Voltage", at = 10, scale = 0.01 },
  { line = "Energy", at = 12, scale = 0.001, pair = "high", signed = false },
]
```

`pair` makes one value of two registers, `"high"` or `"low"` word first. `signed = true` is for values that go below 0.

A multimeter's chip often sends bytes that mirror its display. Two more tables read those, in place of `[text]`: `[packet]`, codes at fixed places (a digit a byte, a function and a range code), and `[lcd]`, the display's segments four to a byte. `ut61e.toml` and `fs9721.toml` are examples of them; every key is explained at the top of `crates/wireskein-sources/src/packet.rs`.

Some cables take their power from the serial port's own outputs: `dtr = true` and `rts = false` in `[link]` set them (both are on otherwise).

Units: V, A, W, Ohm, F, H, Hz, s, Ah, Wh, VA, °C, °F, K, %, dB. A mistake in the file is told with the file's name and what is wrong. Commands that switch an output on or set a voltage can be written in `start` as well: they are sent at every recording, so leave them out unless you mean it.

## 7. Readings from a program of your own

A device that a definition cannot describe (Bluetooth, USB HID, the maker's own library) is read by a small program of yours, in any language, that prints lines of JSON. WireSkein takes them from a pipe or over TCP, records them, and lays them beside a logic capture like any other device.

```bash
python my_meter.py | wireskein capture --source readings:- --samples 6000 -o volts.wireskein
wireskein capture --source readings:tcp:127.0.0.1:5555 --mode stream --rate 100 --duration 10m -o volts.wireskein
```

`readings:-` is the command's standard input. With `readings:tcp:HOST:PORT` your program is the server: it waits for a connection and sends the same lines. WireSkein never starts your program itself.

The first line says what will come, each line after it is a reading:

```json
{"format": "wireskein-readings/1", "title": "My meter", "every_ms": 500, "lines": {"Voltage": "V", "Light": "lx"}}
{"t": 12.5, "Voltage": 3.301, "Light": 210}
{"t": 13.0, "Voltage": null}
{"t": 13.2, "note": "range changed"}
```

| Key | Meaning |
| --- | --- |
| `format` | `"wireskein-readings/1"`, always |
| `title` | what the device is called; may be left out |
| `every_ms` | how often a reading comes (1000 when left out). A reading is held for three times as long, then the line has a gap |
| `lines` | each line's name and its unit, any text up to 12 characters (`""` for none) |
| `t` | when it was measured, in seconds by any clock of yours; only the steps between readings count. Left out: when the line arrived |
| a line's name | its value; `null` for none (over range), `true` / `false` as 1 / 0 |
| `note` | something to keep with its time |

A reading may name only some of the lines. A line that is not such a reading is passed over. When the program ends, so does the recording.

```python
import json, time

def say(**line):
    print(json.dumps(line), flush=True)      # flush: each reading is sent at once

say(format="wireskein-readings/1", title="My meter", every_ms=500, lines={"Voltage": "V"})
while True:
    say(t=time.monotonic(), Voltage=read_my_meter())
    time.sleep(0.5)
```
