# Advanced guide: capture, analyse and judge without the waveform

[日本語](guide-advanced.ja.md)

The GUI is the way in: it shows what a capture holds, and it is where you first look at a signal you do not know. Once the analysis reads your buses and the checks say what each step should look like, the waveform is no longer needed for the daily work. A command captures, a command analyses, a command says OK or NG, and the exit code decides what happens next: in a shell script, in pytest, in CI, or in an AI agent's hands.

This guide is for embedded developers and test engineers who have done the tutorial and want that loop. In a hurry, run §2.1 as it stands first. The guide says which command line to use (§1), how the loop goes (§2), each step - capturing (§3), analysing (§4), reading the outputs (§5), judging (§6) - then Python (§7), CI (§8), three whole flows (§9), AI agents (§10), and when to go back to the GUI (§11).

Every example runs without hardware on the demo device `demo:buses`: UART 115200 on D0 (`Hello, wireskein!`), I2C 100 kHz on D1 SCL / D2 SDA (a write to 0x50, then a read of 2 bytes), SPI mode 0 on D3 SCLK / D4 MOSI / D5 MISO / D6 CS (a flash's JEDEC id) and UART 57600 on D7 (`ok 42`), a scene of 5 ms repeated ([devices](devices.md) §2). With a probe, only `--source` and `--channels` change.

The full reference of every option is [the command line and the Python API](interface.md); this guide picks what the loop needs.

## 1. Two command lines

| | `wireskein` | `wireskein-rs` |
| --- | --- | --- |
| What it is | The Python package's command (`pip install wireskein`; also `python -m wireskein`) | One binary in Rust, no Python (an archive per platform on each GitHub release: `wireskein-VERSION-TARGET-portable.tar.gz`, `.zip` on Windows, with `wireskein-gui` beside it) |
| Engine | The same Rust core, built into the wheel (`WIRESKEIN_ENGINE=python` for Python's) | The Rust core |
| Output | The same stdout, stderr and exit codes for every subcommand both have (compared in tests/test_rust_cli.py) | |
| Only here | `gui` (the web app in the browser), Python's API, `oep:` through oep-client-python (a broker, ...) | Nothing to install but the file |

Choose by where it runs:

- **In a Python test** (pytest, your own scripts): `wireskein`. You need its API anyway (§7), and the command comes with it.
- **On a CI runner or a bench machine without Python, or in a shell script**: `wireskein-rs`. Copy one file; nothing else to keep up to date.
- Both read and write the same files, so a run captured with one is checked with the other.

```sh
pip install wireskein                 # or: uv add wireskein
pip install "wireskein[oep]"          # with oep-client-python, for the OEP probes it alone reaches
wireskein --version                   # wireskein 0.1.5
wireskein-rs --version                # wireskein-rs 0.1.5
```

The examples below use `wireskein`; `wireskein-rs` takes the same arguments.

## 2. The loop

```
capture ──> FILE.wireskein ──> analyze / decode ──> wireskein-analysis/1 (JSON) ──> jq, your code
                       └─────> verify (with the checks) ──> OK / NG, report JSON, JUnit XML
                                                         └─> exit code 0 / 1
```

- **capture** takes a recording from a device. It fails (exit 1) when data was lost, and keeps what was taken.
- **analyze** finds the buses by itself and decodes them; **decode** decodes the buses you name, with exactly those roles. Both print a JSON document.
- **verify** compares the captures with what each step should look like (the checks) and says OK or NG with the measured values.
- **measure** works out the measurements a recording keeps and checks their limits.

Which one judges? When the test knows the pins and what should be on them, **verify**: it never depends on what the automatic analysis finds. **analyze** is for "what is on these lines", and for gates of the kind "an I2C bus must be found".

### 2.1 Once around

The demo device goes the whole way round, from the capture to the verdict, with no hardware. Capture 5 ms first, and see what is on the lines:

```sh
wireskein capture --source 'demo:buses?lines=8' --rate 1M --samples 5k -o boot.wireskein \
    --channels TX=D0,SCL=D1,SDA=D2,SCLK=D3,MOSI=D4,MISO=D5,CS=D6,RX=D7
wireskein summary boot.wireskein
```

```text
boot.wireskein: 0.005 s at 1 MS/s, 8 channels, complete
spi   likely     clk=SCLK cs=CS miso=MISO mosi=MOSI with SPI NOR flash  1 transfer, 0 errors
i2c   confirmed  scl=SCL sda=SDA  2 transactions, 0 errors
uart  confirmed  data=TX 114948 baud  1 line, 0 errors
uart  likely     data=RX 57732 baud  1 line, 0 errors
quality: the rate is enough for every clock, no noise, no line stopped
```

Then write down what should be there, and judge. The UART is to send `Hello, wireskein!` and a line end (bytes that are no text are written in hex, `"data": "9f0001"` in place of `text`); the I2C is to have one byte written to 0x50 (80 in decimal) and two read back:

```sh
cat > checks.json <<'EOF'
[{"kind": "uart", "pin": "TX", "baud": 115200, "text": "Hello, wireskein!\r\n"},
 {"kind": "i2c", "scl": "SCL", "sda": "SDA",
  "transactions": [{"addr": 80, "rw": "write", "bytes": [0]}, {"addr": 80, "rw": "read", "bytes": [18, 52]}]}]
EOF
wireskein verify boot.wireskein --checks checks.json; echo "exit $?"
```

```text
OK  boot  uart  boot.wireskein  [a bit 8.681 us: 8.68 samples of 1 us]
OK  boot  i2c  boot.wireskein  [SCL's shorter half 5 us: 5 samples of 1 us]  [1 notice]
2 ok, 0 ng, 0 unchecked, 0 measured, 1 notice (1 segments, 1 captures)
exit 0
```

See what an NG looks like before you need it: change `Hello` in `checks.json` to `Jello`, and run `verify` again:

```text
NG  boot  uart  boot.wireskein  data differs from byte 0: want "Jello, wireskein"..., got "Hello, wireskein"...  [a bit 8.681 us: 8.68 samples of 1 us]
OK  boot  i2c  boot.wireskein  [SCL's shorter half 5 us: 5 samples of 1 us]  [1 notice]
1 ok, 1 ng, 0 unchecked, 0 measured, 1 notice (1 segments, 1 captures)
exit 1
```

The line says where it differs and how, and the exit code is 1: that is all a script or a CI job has to look at. For your own board, change `--source` and `--channels` to the probe's, and the checks to your signals.

## 3. Capturing

### 3.1 The source

`--source KIND:ADDRESS` names the device:

| Source | Device | Channels (`--channels NAME=ID`) |
| --- | --- | --- |
| `oep:oep://UNIT_ID` (or `?via=usb`, `cdc`, `net`, `tcp:HOST:PORT`, `tty:PATH`; or a serial port, `tcp://HOST:PORT`) | An OEP probe | The probe's channel names (`GPIO47`) or its ports' line labels (`x035.scl`) |
| `sigrok:DRIVER` (`fx2lafw`, `dreamsourcelab-dslogic`, ...) | A device sigrok-cli supports | sigrok's names (`D0`, `A0`; an analog line in `--channels` or by `--analog`) |
| `saleae:` or `saleae:SERIAL` | A Saleae Logic 8, Pro 8 or Pro 16 through Logic 2 with its automation server on, or a Logic MSO through the server alone ([how](devices.md#7-saleae-through-its-automation-server)) | `D0` ..., and `A0` ... by `--analog` |
| `scope:HOST`, `scope:usb`, `scope:HOST?read=held` | An oscilloscope on the network or on USB, of eight makers ([how](devices.md#8-oscilloscopes-on-the-network-or-on-usb)) | `CH1` ... by `--analog`, and `D0` ... |
| `picoscope:`, `picoscope:SERIAL?A=2` | A PicoScope, through PicoSDK ([how](devices.md#9-picoscope-through-picosdk)) | `A` ... by `--analog`, and `D0` ... on an MSO |
| `digilent:`, `digilent:SERIAL?CH1=2.5` | An Analog Discovery, Digital Discovery or ADP of Digilent, through WaveForms ([how](devices.md#10-digilent-through-waveforms)) | `D0` ..., and `CH1` ... by `--analog` |
| `ikalogic:`, `ikalogic:SERIAL?at=HOST:PORT` | An SP209, SP259, SP1000G or SQ analyzer of Ikalogic, through ScanaStudio 6 ([how](devices.md#11-ikalogic-through-scanastudio)) | `CH1` ... |
| `ppk2:`, `ppk2:SERIAL` | A Nordic Power Profiler Kit II: a board's current ([how](devices.md#12-power-profiler-kit-ii)) | `I` (`--analog`), `D0`-`D7` |
| `meter:NAME@PORT` | A multimeter, bench supply or electronic load on a serial port ([how](devices.md#13-meters-multimeters-supplies-loads)) | `Voltage`, `Current` and so on (`--analog`) |
| `readings:tcp:HOST:PORT`, `readings:-` | What a program of yours sends as lines of JSON ([how](extending.md#7-readings-from-a-program-of-your-own)) | the lines it names (`--analog`) |
| `demo:buses`, `demo:counter` (`?lines=8`, ...) | The demo device, no hardware | `D0` ... |
| `demo:analog` | The demo device's voltages, no hardware | `A0` ... `A3` (by `--analog`) |

The demo device needs no more than its name: `wireskein capture --source demo:buses -o first.wireskein` takes its lines by what is on them (`TX`, `SCL`, ...) at 10 MS/s for 0.1 s, and says so. What you give (`--channels`, `--rate`, `--samples`) is taken as given; a real device is told all three.

`capture --list` lists what the drivers see now, one `SOURCE<TAB>LABEL` a line, so a script can pick its probe:

```sh
$ wireskein-rs capture --list --source demo
demo:counter	the demo device (a counter, no hardware)
demo:buses	the demo device (UART, I2C and SPI, no hardware)
demo:analog	the demo device (voltages: UART, I2C and a sine, no hardware)
```

### 3.2 One capture

```sh
wireskein capture --source 'demo:buses?lines=8' \
    --channels TX=D0,SCL=D1,SDA=D2,SCLK=D3,MOSI=D4,MISO=D5,CS=D6,RX=D7 \
    --rate 1M --samples 100k -o buses.wireskein
```

```text
buses.wireskein: 8 logic channels, 100000 ticks at 1 MS/s (0.1 s)
link: opened in 0.00 s, read 100.0 KB in 0.10 s (961.5 KB/s)
```

Name the channels after the target's pins (`TX`, `SCL`): every later step - hints, specs, checks, jq - uses these names, so the wiring is written down once, here.

| Option | What it does |
| --- | --- |
| `--rate`, `--samples` or `--duration T` | Samples a second, and how many (`1M`, `100k`) or how long (`500ms`, `10m`, `1h`). The analysis says when the rate is too low for a bus, and what rate to take (§5.2) |
| `--trigger NAME:rise\|fall\|both\|high\|low`, `--pretrigger N` | The device's own trigger, and the samples kept before it. On a voltage, with its volts (`A:rise:1.5`); `EXT:rise:1.5` is a device's own trigger input, where it has one ([devices](devices.md)) |
| `--mode oneshot\|stream\|repeat`, `--segments K` | In the device's memory once; sent as taken for `--duration`; `K` acquisitions of `--samples` (or `--duration`), one at each trigger (voltages too on a PicoScope and on `demo:analog`) |
| `--soft-trigger SPEC --post N\|T` | A trigger the host decides on a stream: a pattern, a width, stages, a UART byte, an I2C address, an SPI word ([capturing](capturing.md) §5) |
| `--on-loss stop\|continue` | A stream stops at the first loss (default), or goes on to the end. Either way the capture failed |
| `--keep all\|losses` | A stream's samples kept (default), or only a tally of what came and what was lost, as JSON (§3.3) |
| `--note TEXT` | A note kept in the file (which build, which board) |

A trigger on a decoded value keeps only the windows that matter, each a part of the recording:

```sh
wireskein capture --source 'demo:buses?lines=8' \
    --channels TX=D0,SCL=D1,SDA=D2,SCLK=D3,MOSI=D4,MISO=D5,CS=D6,RX=D7 --rate 1M \
    --soft-trigger 'i2c(SCL,SDA)=0x50/r' --pretrigger 200us --post 1ms --segments 3 --duration 5s -o trig.wireskein
```

```text
trig.wireskein: 8 logic channels, 3 parts, 3600 ticks taken at 1 MS/s (0.0036 s)
...
soft trigger: i2c(SCL,SDA)=0x50/r: 3 windows kept, 65536 samples evaluated (13 matches)
```

### 3.3 Lost data fails the capture

A stream that lost samples (the link could not keep up) keeps what was taken, says the losses on stderr and exits 1:

```text
$ wireskein capture --source 'demo:?lines=8&drop=3' --channels A=D0 --rate 1M --mode stream --duration 1s \
      --on-loss continue -o lost.wireskein > /dev/null; echo $?
INCOMPLETE: 1 loss, 65536 ticks lost against 983040 taken (6.2 %)
  after part 0: the probe dropped a segment (no room to send) (65536 ticks)
lost.wireskein: kept what was taken; the capture failed
1
```

Where it is lost says why: `the probe dropped a segment` (the probe had no room to send: a lower rate or fewer lines), `the host dropped N bytes` (the host's disk wrote slower than the stream came: the reading goes on, and what the disk could not take is dropped there - a faster disk, the output on another drive, or a lower rate), `the stream failed: ...` (the link went part way: what came before it is kept, the failure its last loss). A stream's files beside the output are removed whatever happened, and Ctrl-C stops a stream and writes what came.

To check a device and its link over a long stream without keeping the data, `--keep losses` counts what came and what was lost and writes a JSON tally instead of a recording (nothing on disk while it runs; [interface](interface.md) §3):

```sh
wireskein capture --source 'demo:?lines=8&drop=3,7' --channels A=D0 --rate 1M --mode stream --duration 1s \
    --on-loss continue --keep losses -o check.json; echo $?
jq -c '.lost[] | {at_tick, ticks, reason}' check.json
```

```text
{"at_tick":196608,"ticks":65536,"reason":"the probe dropped a segment (no room to send)"}
{"at_tick":458752,"ticks":65536,"reason":"the probe dropped a segment (no room to send)"}
```

A script stops there or keeps the file for a look; it never judges a capture with holes as if it were whole. Every later step says so too: `analyze` and `decode` exit 1 on such a file (§5.3), and `verify` gives it a `capture` NG.

A long stream ends by itself before the disk or the memory runs out. If it has not reached its `--duration`, that is a failure too (exit 1). With no length set, it says why in one line and succeeds.

### 3.4 Long captures

A stream of minutes is gigabytes. WireSkein reads it a block at a time, memory bounded ([long captures](long-captures.md)):

```sh
wireskein survey long.wireskein                       # how each line moves over the whole, read once
wireskein convert long.wireskein part.wireskein --from 0.1 --to 0.5 --pins SCL,SDA   # keep what is needed
wireskein analyze long.wireskein --split workers=2 --items items.ndjson --out analysis.json
```

`--items` writes each decoded item as a line of JSON as it is read (`{"part", "bus", "layer", ...}`), so a script follows a long read without waiting for the whole document. A part short enough to be read whole writes its items too, once it is read (each bus's final layer, then what was left uninterpreted), and the document's `result` then says where they went (`{"items": {"file", "counts"}}`).

### 3.5 What an OEP probe does besides

- **Fewer samples of a slow line.** A line that needs less than every sample is reduced in the probe, so the fast lines have the link to themselves. Write `MODE:D` after its id:

  | Written | What is kept |
  | --- | --- |
  | `CLK=6/sample:4` | Every 4th sample |
  | `CS=5/any_low:8` | 0 for each 8 samples that held a 0 (`any_high`: 1 for each that held a 1) |
  | `EN=7/change_latch:64` | For each 64 samples the last level, and whether it changed |

  The checks answer only what is still sure: a count of pulses is then a lower bound.
- **Short pulses left out.** `--glitch-filter NS` has the probe drop pulses shorter than NS nanoseconds on every logic line. The width is kept in the file, and spikes under it are not judged ([Testing with captures](capture-test-guide.md) §4.11).
- **Voltages with the logic.** `--analog VDD=GPIO20` starts both at once (`--analog-rate`, `--analog-samples`). A voltage can be the trigger: `--trigger VDD:fall:2.9` as it goes down through 2.9 V, `VDD:low:2.9` while it is below.
- **More than its memory holds.** `--mode repeat --segments 20` takes `--samples` twenty times into one file, read out after each. With `--trigger` each waits for its own, and is a part of its own in the file.
- **The link.** A probe with USB (an ESP32-P4) is best opened as `oep:oep://UNIT_ID`: its USB interface reads at megabytes a second, its serial port is slower and may drop answers under load. A probe on a serial port is read at the fastest speed that holds, found by trying and remembered; `--fast 0` stays at the speed it starts with, `--fast 921600` tries only that.

## 4. Analysing

### 4.1 analyze: what is on the lines

```sh
wireskein analyze buses.wireskein --out analysis.json
```

```text
spi(clk=SCLK, cs=CS, miso=MISO, mosi=MOSI) confirmed: 20 frames read, 20 ok, 0 of 20 upper checks failed
i2c(scl=SCL, sda=SDA) confirmed: 40 of 40 frames fit
uart(data=TX) confirmed: 380 of 380 frames fit
uart(data=RX) confirmed: 140 of 140 frames fit
10836 bytes -> analysis.json
```

Each bus found is a **claim** with a verdict: `confirmed`, `likely`, `ambiguous`. Only what the evidence carries is claimed; a capture of one short transfer may claim nothing (then use `decode`, §4.3). An SPI bus of a command or two is still read where its lines are named for it (`CLK`, `CS`, `MOSI`, `MISO`), and said to be read `by name`; so is a JTAG on `TCK`, `TMS`, `TDI`, `TDO` that sends no instruction.

What to pass, to keep the document to what the question needs:

| Option | What it keeps |
| --- | --- |
| `--depth transport\|frames\|protocol\|device` | How far up the results go (default `protocol`: UART as lines of text; `frames`: its bytes with their ticks) |
| `--mode final\|all\|select`, `--select i2c.transactions uart.lines` | The final layer (default), every layer with the evidence, or the layers named (`PROTOCOL.LAYER`, wildcards) |
| `--window 1ms 5ms`, `--part K` | Only the items in a stretch of time, of one part |
| `--segment PATH` | Only a marker segment: the target prints heading lines (`# test`, `## step`) on a UART that is captured too ([markers](markers.md)) |
| `--pins A,B` | Only these channels read |
| `--threshold NAME=V`, `NAME=LOW,HIGH`, `NAME=off`, `off` | At which voltage an analog channel is read as logic. Not needed for a digital signal: its threshold is found from its samples. `off` leaves a channel, or all but those given, out |

### 4.2 Hints

A hint narrows what is tried; what is read is still claimed only on its evidence ([analysis format](analysis-format.md) §4.1):

```sh
wireskein analyze buses.wireskein --hint uart,i2c                                       # only these protocols
wireskein analyze buses.wireskein --hint 'uart(RX,57600)'                               # this bus on this line
wireskein analyze buses.wireskein --hint @hints.json                                    # from a file
wireskein analyze buses.wireskein --hint saved                                          # the hints kept in the recording
```

A bus is written as `decode` takes it (§4.3); the rest of what a hint can say is JSON ([analysis format](analysis-format.md) §4.1). `--hint saved` takes the hints the recording keeps (`view/hints.json`): those given in the GUI ("not this reading", "these lines are one bus") are used on the command line as they were there (§11.2).

A line named in a hint is read as the hint says or not at all. When nothing was read that way, a `note:` on stderr says so (`no uart read on TX (data, 9600 baud)`): leave the hint out to see what the line holds.

### 4.3 decode: the buses you name

When the wiring is known, `decode` decodes exactly the buses a spec names, however little a short capture shows, and says how well they fit and what was not read ([analysis format](analysis-format.md) §1):

```sh
wireskein decode buses.wireskein --spec 'i2c(SCL,SDA) uart(TX,115200)' --out decoded.json
```

```text
i2c(scl=SCL, sda=SDA) confirmed: 40 frames read, 40 ok; nothing unread
uart(data=TX) confirmed: 380 frames read, 380 ok; nothing unread
13390 bytes -> decoded.json
```

A bus is written `PROTOCOL(LINE,...)`, its lines in the order of the protocol's roles, or by role, as the answer above says them: `spi(clk=SCK,mosi=MOSI,cs=CS,mode=3)`. Settings follow the lines (`SETTING=VALUE`); a UART's baud and frame need no name (`uart(TX,9600,8e1)`). What this does not hold (settings of the decode as a whole, a line's name with a comma) goes in the same spec as JSON, in the option or in a file (`--spec @spec.json`):

```json
{"buses": [{"protocol": "i2c", "pins": {"scl": "SCL", "sda": "SDA"}},
           {"protocol": "uart", "pins": {"data": "TX"}, "params": {"baud": 115200}}]}
```


Each bus in the document has `decoded`, `fit` (`score`, `claimed`, `verdict`: would analyze have claimed it), `result` and `uninterpreted` (the stretches with activity that did not decode). Lines the spec does not name but that moved are listed in the part's `undeclared`, so nothing on the wire goes unmentioned.

A bus that does not read as named is said with what its lines do read as (`reads_as` in the document): two lines swapped, or another baud, show at once.

```text
i2c(scl=SDA, sda=SCL): not read
  its lines read as i2c(scl=SCL, sda=SDA) confirmed
```

An analog channel can be named like any other line (`"pins": {"data": "TX V"}`): it is read as logic at a threshold found from its samples, told on stderr. `"thresholds": {"TX V": [0.7, 1.1]}` in the spec, or `--threshold "TX V=0.7,1.1"`, sets the volts.

### 4.4 Read in pieces

A part of more than `max_edges` changes (1 000 000) is cut where the lines are quiet and read piece by piece; `--split off` reads it whole, `--split KEY=VALUE,...` sets how ([long captures](long-captures.md) §3.1: `max_edges`, `workers`, `watch=A;B`, `cuts=T1;T2`, ...). The part's `split` says how it was cut and which pieces read badly (`doubtful`).

## 5. Reading the outputs

### 5.1 The JSON document (jq)

`analyze` and `decode` print `wireskein-analysis/1` on stdout (or to `--out FILE`). Every time is an integer count of ticks from the part's start (`capture.tick_hz` ticks a second); bytes are lower-case hex.

```sh
# the buses found: protocol, verdict, lines
$ jq -r '.parts[].claims[] | "\(.protocol)\t\(.verdict)\t\(.roles|tostring)"' analysis.json
spi	confirmed	{"clk":"SCLK","cs":"CS","miso":"MISO","mosi":"MOSI"}
i2c	confirmed	{"scl":"SCL","sda":"SDA"}
uart	confirmed	{"data":"TX"}
uart	confirmed	{"data":"RX"}

# what the UART on TX said, line by line
$ jq -r '.parts[].claims[] | select(.protocol=="uart" and .roles.data=="TX") | .result.lines[]' analysis.json | sort | uniq -c
     20 Hello, wireskein!

# the I2C transactions
$ jq -c '.parts[].claims[] | select(.protocol=="i2c") | .result.transactions[0:2][] | {s, addr, rw, bytes, acks}' analysis.json
{"s":2010,"addr":80,"rw":"write","bytes":"00","acks":[true]}
{"s":2200,"addr":80,"rw":"read","bytes":"1234","acks":[true,false]}

# a gate: exit 1 unless an I2C bus is confirmed
$ jq -e '[.parts[].claims[] | select(.protocol=="i2c" and .verdict=="confirmed")] | length > 0' analysis.json
true

# a decode: did each named bus decode, and how well
$ jq -c '.parts[].buses[] | {protocol, decoded, fit, unread: (.uninterpreted|length)}' decoded.json
{"protocol":"i2c","decoded":true,"fit":{"score":1.0,"claimed":true,"verdict":"confirmed"},"unread":0}
{"protocol":"uart","decoded":true,"fit":{"score":1.0,"claimed":true,"verdict":"confirmed"},"unread":0}
```

The keys each layer has are in [analysis format](analysis-format.md) §3 and in [analysis-format.fields.json](analysis-format.fields.json). Read keys, never the text lines: the documents are versioned (`format`), the lines for people are not.

### 5.2 The summary lines on stderr

After each bus, `analyze` and `decode` say how it read, one line a bus with its verdict (with `part K: ` before it when the capture has several parts, and also when it is read in pieces; with `--window`, the counts in the window first, then `over the part:` the part's):

```text
rvswd(clk=SWCLK, dio=SWDIO) confirmed: 1736 frames read, 1323 ok, 404 unanswered, 33 with a lost clock restored
  speed: 1110 frames at a clock too fast for 50 MS/s (period 100 ns, high 20 ns, low 80 ns): ...
         capture at 250 MS/s at least, 500 MS/s best
  noise: 1.8% of the clock's changes are glitches, 3.6% of SWDIO's are ringing (...)
```

`speed:` means capture faster (at least the rate given), `noise:` means look at the wiring ([capturing](capturing.md) §1). The same facts are in the document (`reading`, `clock_speeds`, `undersampled` of each bus), which is what a program reads; the lines are for the person reading the CI log.

### 5.3 Exit codes

| Code | When |
| --- | --- |
| 0 | Done; for `verify`, no result fails; for `measure`, every limit holds |
| 1 | Failed: an error on stderr as `PROG CMD: MESSAGE`; `verify` with an `ng` (or `unchecked` without `--allow-unchecked`); `measure` with a limit that fails; `capture` that lost data; `analyze` / `decode` of a capture that lost data, or `analyze` whose `--require` is not met (the document is written all the same) |
| 2 | A usage error: an unknown option, a missing argument (`PROG CMD: error: MESSAGE`) |

So `set -e` in a shell script, or `check=True` in Python, stops the flow at the first failure, and the files written so far are kept for a look.

## 6. Judging

### 6.1 A run and verify

A **run** is a directory: `run.json` (the headings, the captures, what each step should look like) and the captures `c0001.wireskein`, ... ([run format](run-format.md)). Python's `wireskein.runlog.Recorder` writes it (§7); `verify` checks it:

```sh
wireskein verify run1 --json run1/report.json --junit run1/report.xml
```

```text
OK  test_buses/boot  uart  c0001.wireskein  [a bit 8.681 us: 8.68 samples of 1 us]
OK  test_buses/boot  i2c  c0001.wireskein  [SCL's shorter half 5 us: 5 samples of 1 us]  [1 notice]
OK  test_buses/boot  spi  c0001.wireskein  [SCK's shorter half 10 us: 10 samples of 1 us]
OK  test_buses/boot  only_moving  c0001.wireskein
4 ok, 0 ng, 0 unchecked, 0 measured, 1 notice (2 segments, 1 captures)
```

A result is `ok`, `ng`, `unchecked` (could not be checked: a pin not captured, ...; fails by default, `--allow-unchecked` lets it pass) or `measured` (asked only to measure; never fails). An NG says why, with the measured values:

```text
NG  test_buses/boot  i2c  c0001.wireskein  transactions differ: 1 expected, 8 decoded; #1 extra Sr 0x50 read [12 34:NACK] P  ...
```

`-v` lists the notices under each result; `--mark` writes them, and each section's verdict, into the capture files, so the GUI shows OK / NG on the time axis from the file alone; `--suite NAME` names the JUnit test suite (default: `wireskein verify` and the run's own name, `wireskein verify run1`, not the path it was given by); `--quiet` (`-q`) prints only the results that are not OK, and the summary line.

The checks (`uart`, `i2c`, `spi`, `square`, `level`, `voltage`, `pulses`, `can`, ...), and how to choose capture windows and tolerances, are in [checking captures in tests](capture-test-guide.md) §3-§5.

### 6.2 The report, from a script

```sh
$ jq -c .summary run1/report.json
{"ok":4,"ng":0,"unchecked":0,"measured":0,"notices":1,"segments":2,"captures":1}
$ jq -r '.results[] | select(.status!="ok") | [.path, .check, .status, .reason] | @tsv' run1/report.json
$ jq -c '.results[] | select(.check=="uart") | .measured | {baud, baud_error, chars, frame_errors}' run1/report.json
{"baud":115034.3571487706,"baud_error":-0.001437871972477467,"chars":19,"frame_errors":0}
```

The measured values are there for OK results too, so a trend (the baud error over builds, say) is a jq away.

### 6.3 One capture, checks from a file

Without a test harness, a shell script judges one capture against a list of checks:

```json
[{"kind": "uart", "pin": "TX", "baud": 115200, "text": "Hello, wireskein!\r\n"},
 {"kind": "i2c", "scl": "SCL", "sda": "SDA",
  "transactions": [{"addr": 80, "rw": "write", "bytes": [0]}, {"addr": 80, "rw": "read", "bytes": [18, 52]}]}]
```

```sh
wireskein capture --source 'demo:buses?lines=8' --channels TX=D0,SCL=D1,SDA=D2,SCLK=D3,MOSI=D4,MISO=D5,CS=D6,RX=D7 \
    --rate 1M --samples 5k -o boot.wireskein
wireskein verify boot.wireskein --checks checks.json --junit boot.xml
```

```text
OK  boot  uart  boot.wireskein  [a bit 8.681 us: 8.68 samples of 1 us]
OK  boot  i2c  boot.wireskein  [SCL's shorter half 5 us: 5 samples of 1 us]  [1 notice]
2 ok, 0 ng, 0 unchecked, 0 measured, 1 notice (1 segments, 1 captures)
```

The checks are the run format's (§2.3): the objects Python's builders make, a key left out taking the builder's default. Any file `analyze` reads can be checked: a `.sr`, a VCD, a CSV too. The capture is one section named after its file (`boot`); a capture in parts (a soft trigger's windows) is checked part by part against the list, each result naming its part (`boot.wireskein#part0`, `boot.wireskein#part1`, ...). The output, `--json`, `--junit`, `-v`, `--allow-unchecked` and the exit codes are those of `verify RUN_DIR`.

The checks of a step are easier to write in Python and print as JSON once:

```sh
python -c 'import json; from wireskein.runlog import uart; print(json.dumps([uart("TX", 115200)]))'
```

A run directory is still the shape for several steps: it keeps which capture belongs to which step, the commands sent and the replies.

### 6.4 measure: measurements and their limits

`measure` with a recording gives each line's pulses in a row, and its voltages where it was captured as voltages: the quick look at whether a clock runs at the speed it should and how narrow its narrowest pulse is. `--from` and `--to` keep it to a stretch.

```text
$ wireskein measure first.wireskein
part 0, 0 s .. 100.0000 ms
      Edges    Frequency  Period mean  Duty mean  High width min  High width max  Low width min  Low width max
TX     2480  12.8253 kHz   77.9709 µs    50.50 %       8.6000 µs       3.3594 ms      8.6000 µs     52.1000 µs
SCL    1880   9.8366 kHz  101.6613 µs    51.01 %       5.0000 µs       4.5350 ms      5.0000 µs      5.0000 µs
SDA     480   2.5035 kHz  399.4351 µs    42.77 %       5.0000 µs       4.5275 ms      5.0000 µs    150.0000 µs
SCLK   1280   6.6827 kHz  149.6401 µs    48.52 %      10.0000 µs      10.0000 µs     10.0000 µs      4.3700 ms
MOSI     80   410.267 Hz    2.4374 ms    18.08 %      20.0000 µs     100.0000 µs     40.0000 µs      4.8400 ms
MISO    160   826.879 Hz    1.2094 ms    46.21 %      20.0000 µs     220.0000 µs     20.0000 µs      4.4200 ms
CS       40   200.000 Hz    5.0000 ms    86.80 %       4.3400 ms       4.3400 ms    660.0000 µs    660.0000 µs
RX      840   4.3564 kHz  229.5477 µs    47.75 %      17.3000 µs       3.8021 ms     17.3000 µs    104.2000 µs
(no items of its own kept in the recording: add them in the app, or give --setup FILE.json or --measures FILE.py)
```

The GUI's measurements table can also keep items of your own, such as the frequency of one line, with limits set on them. They are kept in the recording (`view/measures.json`). With such a recording `measure` gives those items in place of the rows, worked out as the apps do, and checks the limits. In this recording `cs_rate` is the frequency of CS, which has to be between 190 and 210 Hz:

```text
$ wireskein measure m.wireskein
part 0, 0 s .. 100.0000 ms
cs_rate  200.000 Hz  limit 190.000 Hz .. 210.000 Hz: pass
$ wireskein measure m.wireskein --from 0 --to 0.0026; echo $?
part 0, 0 s .. 2.6000 ms
cs_rate  0.000 Hz  limit 190.000 Hz .. 210.000 Hz: FAIL 1/1
wireskein measure: limits failed: cs_rate 1/1
1
```

Set the items up once in the GUI on a good capture; from then on each new capture is measured with `--setup` from a file (the same `wireskein-view-measures/1` object, [file format](wireskein-format.md) §5.7), so the setup lives in the repository and not in each recording:

```sh
unzip -p good.wireskein view/measures.json > measures.json      # once, from the recording set up in the GUI
wireskein measure new.wireskein --setup measures.json --json    # each new capture; --save also writes it in
```

On a run, `measure RUN_DIR` works out each section's capture (`--section GLOB` for some). JSON: `wireskein-measures/1` (`--json`); `items` holds the items, and a recording without any has each line's values in `lines`, in seconds and hertz:

```sh
wireskein measure first.wireskein --json | jq '.lines[] | select(.name == "SCL") | .values.low.min'   # 5e-06
```

### 6.5 Gates on the analysis

When the question is "is the bus there" rather than "is it right", `analyze --require` makes the analysis itself the gate:

```sh
wireskein analyze boot.wireskein --hint uart,i2c --require 'i2c(SCL,SDA)' --require uart --out analysis.json
```

Each `--require PROTOCOL[(LINE,...)]` must be met in every part read by a claim of that protocol, `confirmed` or `likely`, on those lines when given. One not met is said on stderr (`wireskein analyze: required bus not found: i2c(scl=SCL, sda=SDA) in part 0`) and the exit is 1; the document is written all the same. For anything finer, jq on the document (§5.1), or a check (§6.3).

## 7. In your own Python tests

Everything above is a Python call too. The public modules are those of [interface](interface.md) §5.

```python
import sys
from wireskein import sources
from wireskein.runlog import Recorder, i2c, spi, uart, only_moving

CHANNELS = [("TX", "D0"), ("SCL", "D1"), ("SDA", "D2"), ("SCLK", "D3"),
            ("MOSI", "D4"), ("MISO", "D5"), ("CS", "D6"), ("RX", "D7")]

rec = Recorder("run1", target="demo")
with rec.section(1, "test_buses"):
    with rec.section(2, "boot", expect=[
        uart("TX", 115200, text="Hello, wireskein!\r\n"),
        i2c("SCL", "SDA", [{"addr": 0x50, "rw": "write", "bytes": [0x00]},
                           {"addr": 0x50, "rw": "read", "bytes": [0x12, 0x34]}]),
        spi("SCLK", "MOSI", "MISO", "CS", mode=0, mosi_bytes="9f000000", miso_bytes="ffef4018"),
        only_moving([name for name, _ in CHANNELS]),
    ]):
        rec.command("reset")                                  # what the host sent
        req = sources.Request(CHANNELS, rate_hz=1_000_000, samples=5_000)
        rec.capture_from("demo:buses?lines=8", req)           # captured into the run as c0001.wireskein
rec.close()
```

`Recorder.capture_from(source, request)` takes the armed time, captures through `wireskein.sources` and stores the capture (all its parts, and what was lost) as the run's next file. With a capture you already have, `t = rec.armed()` before arming and `rec.add(t, path_or_capture)` after, or `rec.capture(t, rate, interleaved=data, names=[...])` with a probe's raw samples ([guide](capture-test-guide.md) §2).

Then, in the same script:

```python
from wireskein.verify import verify, failed, summary_line, junit
from wireskein.decode import analyze_file, decode_file

report = verify("run1")                     # dict: results with measured values, summary
print(summary_line(report))                 # 4 ok, 0 ng, 0 unchecked, 0 measured, 1 notice (2 segments, 1 captures)
if failed(report):                          # allow_unchecked=False by default, as the command
    sys.exit(1)

doc = analyze_file("run1/c0001.wireskein", {"protocols": ["uart"]})
for claim in doc["parts"][0]["claims"]:
    print(claim["protocol"], claim["verdict"], claim["roles"], claim["result"].get("lines", [])[:1])
# uart confirmed {'data': 'TX'} ['Hello, wireskein!']
# uart likely {'data': 'RX'} ['ok 42']      (one line in 5 ms: too little to be sure)

doc = decode_file("run1/c0001.wireskein", {"buses": [{"protocol": "i2c", "pins": {"scl": "SCL", "sda": "SDA"}}]})
```

A judgement no check makes is your own code on the analysis of a section: `wireskein.verify.sections(run)` gives each section's capture cut to it, and `rec.result(path, name, status, measured=...)` records your verdict beside the checks' ([extending](extending.md) §1).

## 8. CI

### 8.1 pytest

[pytest-embedded-wireskein](https://github.com/Open-Embedded-Probe/pytest-embedded-wireskein) gives each test a recorder, `ws_run`, and verifies the run when the test body ends: a check that fails fails the test (FAILED, not ERROR), with the NG lines in the report.

```python
from wireskein.runlog import uart

def test_boot_banner(dut, ws_run, probe):          # `probe`: your fixture that drives the analyzer
    with ws_run.section(1, "boot", expect=[uart("TX", 115200, text="Hello, wireskein!\r\n")]):
        dut.write("RESET")
        t = ws_run.armed()
        data, rate = probe.capture()
        ws_run.capture(t, rate, interleaved=data, names=["TX", "RX"])
```

```text
FAILED test_boot.py::test_boot_banner - wireskein: 1 NG (0 ok, 1 ng, 0 unchecked, 0 measured (1 segments, 1 captures))
```

Each test's run is written beside pytest-embedded's `dut.log` (`<root-logdir>/pytest-embedded/<time>/<test>/wireskein/`: `run.json`, the captures, `report.json`, `report.junit`). `--wireskein-verify=report` only reports; `--wireskein-unchecked=pass` lets unchecked pass.

### 8.2 JUnit XML

- `pytest --junitxml=results.xml`: one test case a pytest test, the wireskein NG lines in its failure.
- `wireskein verify RUN --junit FILE`: one test case a check (`classname` the section, `name` the check and the capture). `ng` is a failure, `unchecked` a failure (skipped with `--allow-unchecked`), `measured` passes with its value in system-out.

Any CI's test report reads either.

### 8.3 GitHub Actions

Hardware tests run on a self-hosted runner that has the probe and the target wired; the analysis of files already captured runs anywhere.

```yaml
name: HIL

on:
  push:
    branches: [main]
  schedule:
    - cron: "0 18 * * *"          # nightly

jobs:
  hil:
    runs-on: [self-hosted, probe]  # the bench machine with the probe and the target
    steps:
      - uses: actions/checkout@v7

      - uses: actions/setup-python@v7
        with:
          python-version: "3.13"

      - name: Install
        run: pip install pytest-embedded-wireskein "wireskein[oep]"

      - name: Build and flash the firmware
        run: make flash                     # your build and flasher

      - name: Tests on the hardware
        run: pytest tests/hil --junitxml=results.xml --root-logdir=hil-logs

      - name: Keep the runs of the tests that failed
        if: failure()
        uses: actions/upload-artifact@v7
        with:
          name: hil-runs
          path: hil-logs/
          retention-days: 30

      - name: Keep the test report
        if: always()
        uses: actions/upload-artifact@v7
        with:
          name: junit
          path: results.xml
```

### 8.4 Keeping what failed

An NG is worth only what can be looked at after it. Keep the whole run directory, not only the report:

- The captures are the evidence: `wireskein gui RUN_DIR` (or `wireskein-gui RUN_DIR`) opens the run with its sections as bands on the time axis and OK / NG on each, and jumps from NG to NG.
- `verify --mark` first writes the verdicts and notices into the capture files, so a single `.wireskein` taken out of the run still shows them.
- `wireskein note FILE TEXT` and `wireskein attach FILE NAME SRC` put the build's id, the commit, the firmware's map file beside the samples; the next person, or the next AI, sees how it came about.
- A later version of WireSkein may read the same capture better: keep the capture, and remake the analysis.

## 9. Flows

### 9.1 Flash, capture, decode, judge (a shell script)

No Python on the bench machine: `wireskein-rs` and the firmware's flasher.

```sh
#!/bin/sh
set -e                                             # stop at the first failure: every step exits 1 on failure
out=out/$(date +%Y%m%d-%H%M%S); mkdir -p "$out"

make flash                                         # your build and flasher

# the probe's pins named as the target's; with a probe: --source oep:oep://UNIT_ID --channels TX=GPIO30,...
wireskein-rs capture --source 'demo:buses?lines=8' \
    --channels TX=D0,SCL=D1,SDA=D2,SCLK=D3,MOSI=D4,MISO=D5,CS=D6,RX=D7 \
    --rate 1M --samples 5k --note "build $(git rev-parse --short HEAD)" -o "$out/boot.wireskein"

wireskein-rs verify "$out/boot.wireskein" --checks checks.json --json "$out/report.json" --junit "$out/report.xml"
wireskein-rs decode "$out/boot.wireskein" --spec @spec.json --out "$out/decoded.json"

# what the target printed at boot, for the log
jq -r '.parts[].buses[] | select(.protocol=="uart") | .result.lines[]' "$out/decoded.json"
```

A failure leaves `$out` with what was taken: the capture, and the report that says why.

### 9.2 A pytest suite on every push

§8.1 and §8.3: each test records its steps and captures, the plugin verifies after the body, JUnit goes to the CI's report, and the runs of failed tests are kept as artifacts. Locally, the same suite runs with `pytest tests/hil -k boot`.

### 9.3 A nightly regression of recorded captures

Captures kept in a repository (a corpus of real buses, each with the spec it was decoded with) are decoded again each night, and the result compared with the one kept:

```sh
#!/bin/sh
set -e
for cap in corpus/*.wireskein; do
    name=${cap%.wireskein}
    wireskein-rs decode "$cap" --spec @"$name.spec.json" --out "$name.now.json"
    # what matters, without the version and the timing
    jq -S '[.parts[].buses[] | {protocol, decoded, verdict: .fit.verdict, result}]' "$name.now.json" > "$name.now.cmp"
    diff -u "$name.cmp" "$name.now.cmp" || { echo "changed: $cap"; status=1; }
done
exit ${status:-0}
```

The same for recorded runs: `wireskein verify` on the runs kept from earlier releases says whether a new WireSkein, or a new tolerance, changes a verdict.

### 9.4 Judging a simulator's waveform

The VCD an HDL simulator writes (Icarus Verilog, Verilator and others) is read as it is, so the simulation before the board exists and the capture from the board are judged by the same `checks.json`.

The test bench writes the waveform:

```verilog
initial begin
    $dumpfile("sim.vcd");
    $dumpvars(1, tb);                  // the signals of tb itself
end
```

```sh
iverilog -o tb.vvp tb.v uart_tx.v && vvp tb.vvp                                # your build
wireskein-rs summary sim.vcd                                                   # the lines and buses there
wireskein-rs verify sim.vcd --checks checks.json --junit sim.xml               # checks as in §6.3
```

- **Names**: a line has its signal's name (`tx`), and `pin` in `checks.json` is that. With the levels below written too (`$dumpvars(0, tb)`), signals of one name get their scope (`dut.tx`); `summary` shows them.
- **Times** are read as exact, not as samples: there is no rate to choose.
- **Bit rates** are what the lines carry in the simulation's time: the faster one, if the simulation is sped up to be short.
- To keep the verdicts on the waveform, convert it first (`wireskein-rs convert sim.vcd sim.wireskein`) and give `verify` `--mark`: a VCD has no place for them.

## 10. Letting an AI agent use it

An AI agent works the loop as a person does on the command line: it runs `analyze`, `decode`, `verify`, reads the JSON and decides the next step. Give it:

- **The commands and the documents.** `analyze --select` / `--window` / `--segment` / `--depth` pass only what a question needs; the reports carry measured values and reasons. Tell it the channel names and which spec or checks belong to which capture.
- **The MCP server.** `wireskein mcp` (`wireskein-rs mcp` is the same server) serves MCP on stdio: `summarize_file`, `analyze_file`, `decode_file`, `read_items`, `survey_file`, `verify_run` and `measure_file` for files, `list_devices` and `capture` for recording, all without the app, and the `gui_` tools that read and drive the desktop app ([interface](interface.md) §7.2). Register it once:

  ```sh
  claude mcp add wireskein -- wireskein mcp
  ```

  or in a `mcpServers` configuration (`.mcp.json` of a project, Claude Desktop's `claude_desktop_config.json`):

  ```json
  {"mcpServers": {"wireskein": {"command": "wireskein", "args": ["mcp"]}}}
  ```

  Where `wireskein` is in a virtual environment, give its full path as `command`. Without Python, give `wireskein-rs`'s (it is in the desktop app's download too).
- **The desktop app, to look over its shoulder.** `wireskein-gui --listen` (or Settings → "Automation API") serves the app's local API on 127.0.0.1 with a token written to a file only you can read ([interface](interface.md) §7.1). The agent then sees the tab you see, its claims and measurements, puts markers on what it found, and takes screenshots; Python's `wireskein.gui_remote` speaks the same API.

Capturing drives your hardware. The MCP server's `capture` uses only the device the agent names in `source`, and writes only new files unless `overwrite` is given; whether it may run at all is for the permissions of the agent's client (ask each time, allow, never). A capture that is always done the same way is better kept in a script of yours that the agent runs: the conditions are then the same every time. How an agent should read the documents economically (which layers, which windows, how to follow up) is in the [guide for AI agents](ai-guide.md).

## 11. When to open the GUI

### 11.1 What it is for

- **A signal for the first time.** Which lines move, at what speed, what the analysis takes them for; hints given by clicking ("not this", "these are one bus").
- **A recording on another machine.** `wireskein gui runs/` shows a folder's recordings and runs in a browser. It listens on that machine alone and prints an address with a token of its own; from elsewhere, forward the port (`ssh -L PORT:127.0.0.1:PORT bench`) and open the address printed.
- **An NG.** Open the run (`wireskein gui RUN_DIR`), go to the NG, see the edges the check measured, compare it with a good capture opened beside it.
- **Setting up.** Measurements and their limits, protocol tables and device packs written and tried in *Written here*, a trigger tried on the stream.

Once the setup holds, it moves to files, and the GUI is not needed for the run.

### 11.2 From the GUI to the commands

| Done in the GUI | On the command line |
| --- | --- |
| Hints given to the analysis (kept as `view/hints.json`) | `analyze FILE --hint saved`, or `unzip -p FILE view/hints.json \| jq .hints > hints.json` and `--hint @hints.json` for every capture |
| Measurements and limits (kept as `view/measures.json`) | `unzip -p FILE view/measures.json > measures.json`, then `measure NEW --setup measures.json` |
| A capture's settings in the capture panel | `capture --preset FILE [--preset-name NAME]` with a presets file the panel exported (its device unless `--source`; what to measure and the pass conditions kept in the recording and judged, exit 1 when they fail), or `capture` with the same options |
| Protocol tables, device packs, marker dialects (*Written here*) | *Write into a directory…*, then `wireskein --definitions DIR analyze ...` ([extending](extending.md) §2) |
| *Export the analysis (JSON)* | `analyze FILE --mode all --out analysis.json`: the same document (every layer, as the app reads it) |
| A software trigger on the stream | `capture --soft-trigger SPEC` (§3.2) |

## 12. Where to read more

| For | Read |
| --- | --- |
| Every subcommand, option, exit code and environment variable | [The command line and the Python API](interface.md) |
| Every check, capture windows, tolerances | [Testing with captures](capture-test-guide.md) |
| `run.json` and the report | [Run format](run-format.md) |
| The analysis document | [Analysis format](analysis-format.md) |
| Capturing fast enough and clean | [Capturing well](capturing.md) |
| Captures of gigabytes | [Long captures](long-captures.md) |
| Protocols, device packs, marker dialects of your own | [Analyses of your own](extending.md) |
| Devices and drivers | [Adding a capture device](devices.md) |
