# Your first logic analyzer

[日本語](tutorial.ja.md)

This tutorial is for people who have never used a logic analyzer. It goes from choosing a device to capturing signals and reading the analysis in WireSkein's desktop app. With no hardware, the demo device takes you all the way through.

After it, to analyze and check captures automatically from the command line or CI without looking at waveforms, go on to the [advanced guide](guide-advanced.md); to have an AI agent use WireSkein, see the [guide for AI agents](ai-guide.md).

## 1. What a logic analyzer is

A logic analyzer records the 0s and 1s of digital signals, on many lines at once, at a fixed interval. It records what a microcontroller and the chips around it say to each other over UART, I2C, SPI and the like, so you can look later at what was sent, when, and on which line.

- **Against an oscilloscope**: an oscilloscope shows a voltage's shape (slow edges, noise, levels) in detail, on 2 to 4 lines or so. A logic analyzer turns each voltage into 0 or 1 at a threshold and in exchange records 8, 16 or more lines at once for a long time. Reading what a bus carries (decoding) is what it does best.
- **Sample rate**: how many times a second it reads the 0s and 1s, in S/s (samples a second): 24 MS/s is 24 million a second. A faster signal needs a higher rate (§2.3).
- **Channels**: how many lines it records at once. I2C takes 2, SPI 4, UART 2 for both directions.
- **Protocol decoding**: reading a run of 0s and 1s back as what was said, such as "0x00 written to address 0x50".

WireSkein finds which channels carry which protocol by itself (the buses found), decodes them, and tells what it read apart from what it could not. You can start without naming each channel and protocol yourself.

## 2. Choosing a device

### 2.1 The devices you can use

| Device | How | Roughly |
| --- | --- | --- |
| The demo device (`demo:buses`) | No hardware: the app makes UART, I2C and SPI signals itself | To learn the app first |
| An OEP probe | A board with [Open Embedded Probe](https://github.com/Open-Embedded-Probe/oep-spec) firmware (an ESP32-P4 and others). Plugged in over USB, it shows in the device list | An ESP32-P4: 20 MS/s on 16 lines, 40 MS/s on 8, 160 MS/s on 2 |
| A WeAct CH32H417 board | With OEP firmware, used as an OEP probe | Streaming on up to 16 lines (6.25-200 MS/s) |
| A logic analyzer sigrok supports | With [sigrok](https://sigrok.org/)'s `sigrok-cli` installed, the devices sigrok supports (cheap 8-channel boards with a Cypress FX2 (fx2lafw), Kingst LA2016, DreamSourceLab DSLogic and more) show in the device list | An fx2lafw board: about 24 MS/s on 8 lines |

- For sigrok's devices, put `sigrok-cli` on PATH, or add a vendor's build of it by its full path in the Capture panel's *sigrok-cli programs* ([adding a capture device](devices.md) §5). A sigrok device captures one-shot only.
- An OEP probe lets each test choose the pins it captures, with no change to wiring or firmware. A board with analog inputs records voltages alongside.

### 2.2 How many channels

Add up the lines of the buses you want to see.

| Bus | Lines |
| --- | --- |
| UART | TX, RX (1 if one way) |
| I2C | SCL, SDA |
| SPI | SCLK, MOSI, MISO, CS (one more for each further CS) |
| SWD | SWCLK, SWDIO |

Add more for several buses at once, or for an interrupt or reset line you want to see alongside.

### 2.3 What rate

Aim for **10 samples in the shortest time you look at (T)**, 5 at least (more in [capturing](capturing.md) §2). For decoding a bus, T is the shorter of the clock's high and low; for UART, one bit.

| Signal | T | At least (5 / T) | Norm (10 / T) |
| --- | --- | --- | --- |
| UART 115200 bps | 8.7 µs | 0.6 MS/s | 1.2 MS/s |
| I2C 100 kHz | 5 µs | 1 MS/s | 2 MS/s |
| I2C 400 kHz | 1.25 µs (at a 50 % duty) | 4 MS/s | 8 MS/s |
| SPI 1 MHz | 0.5 µs | 10 MS/s | 20 MS/s |
| SPI 10 MHz | 50 ns | 100 MS/s | 200 MS/s |

When the rate falls short, WireSkein reads as far as it can and says it fell short, with the rate to use (§6.3). It does not misread in silence.

## 3. Getting ready

### 3.1 Installing the app

- **The desktop app**: unpack the `wireskein-rs-VERSION-TARGET` archive from a GitHub release (.zip on Windows, .tar.gz on Linux and macOS) and start `wireskein-gui` in it. Nothing to install. The same archive holds the command line, `wireskein-rs`.
- **With Python**: `pip install wireskein` gives the `wireskein` command line and a web app in the browser (`wireskein gui`). The web app is for looking at recordings; capture from a device with the desktop app.

### 3.2 Wiring

1. **Connect GND.** Always connect the analyzer's GND to the board's GND. Without it, the 0s and 1s are not read right.
2. **Check the voltage.** Check what the analyzer's inputs take. Most OEP probes are 3.3 V microcontrollers: do not wire a 5 V signal to one directly.
3. **Connect the signals.** Wire the probe's lines to the lines you want to see, and note which went to which channel (SCL on D1, SDA on D2, for instance).
4. **Plug it into the PC over USB.**

Long wires can add pulses that are not there (reflections, crosstalk). Keep them short, with a GND wire close by ([capturing](capturing.md) §3).

## 4. Capturing

The example is `demo:buses`, which needs no hardware. With a device, pick yours in the device list instead.

1. Start `wireskein-gui`. At first it says *No recording open*.
2. Press *● Capture* on the top bar, or open the *Capture* tab at the top right. Opening the Capture panel looks for the devices connected.
3. Choose a device in the *Devices* list. For the demo, type `demo:buses` in *Source* and press *Open*. A device plugged in later shows after *List again*.
4. An opened device shows the form.
   - **Lines**: tick the channels to use and name them as they are to be recorded (`SCL`, `SDA`, ...). Names make the results easier to read.
   - **Mode**: *One-shot* (one capture of the length set) is enough to start. *Stream* captures for a long time.
   - **Rate**: as §2.3 says; 1 MS/s or more for `demo:buses`.
   - **Length**: in samples or seconds. Try 0.1 to 1 s at first.
   - **Trigger**: to start at a given change. *none (at once)* will do at first.
   - **Threshold**: the voltage between 0 and 1, where the device lets you set it.
   - **Write to**: left empty, the capture stays in memory, to be saved after.
   - A field with a problem shows ▲ and why. *Start* stays off until it is put right.
5. Press *Start* (F5). While it runs it shows the bytes received and the data waiting to be written. It stops at the length set; *Stop* (Shift+F5) stops it sooner.
6. When it ends, the recording opens with its waveform, and the analysis starts by itself.

A form you use often can be kept as a named preset (*Presets*). Ctrl+F5 takes the same capture again.

## 5. Opening a recording

To look at a recording you have, choose it with *Open* (Ctrl+O) or drop the file on the window: WireSkein recordings (`.wireskein`), sigrok's (`.sr`) and VCD (`.vcd`). A test run a test recorded (its folder or `run.json`) opens too. The recent files show while no recording is open.

A recording opened is analyzed by itself, as a capture is.

## 6. Reading the results

### 6.1 Buses found

The *Buses found* panel shows each bus found. For `demo:buses`, these four:

- a UART on D0 (115200 bps, `Hello, wireskein!`)
- an I2C on D1 and D2 (100 kHz, a write to address 0x50 and a read of 2 bytes)
- an SPI on D3-D6 (mode 0, a flash's JEDEC id read)
- a UART on D7 (57600 bps, `OK`)

Each bus says how sure it is.

| Shown | Meaning |
| --- | --- |
| confirmed | What was recorded shows it is that protocol |
| likely | It looks like that protocol, but there is not enough to be sure (a short recording, few frames) |
| ambiguous | Another reading fits as well |

Each bus shows its errors and what could not be read, as counts.

### 6.2 Reading what it carries

- **Results**: what was decoded (frames, bytes, characters) in time order. Choosing a row moves the waveform there.
- **Waveform**: the decoded annotations over the lines. The wheel zooms, a drag moves it, the F key shows all.
- **Measure**: the time, period, pulse width and so on where the pointer is.

### 6.3 When it does not read well

WireSkein tells what it could not read instead of filling it in with a guess.

- **The rate falls short, or noise**: *Buses found* shows how many frames were not read or were restored. Why (a clock too fast, the rate needed, the share of glitches and ringing) is given for now by the command line, `wireskein-rs analyze RECORDING`, a line for each bus ([capturing](capturing.md) §1). Capture again faster if the rate fell short; shorten the wires and run GND close by for noise.
- **Data lost**: a capture that lost data on the way is a failure; what came is kept. Take fewer channels or a lower rate, or lighten the PC's load, and capture again.
- **Read as another protocol**: *Not this* on a bus analyzes again without that reading. *It is…* lets you give the protocol, channels and baud rate by hand. *One bus* makes the channels chosen one bus.

### 6.4 Saving

A capture kept in memory is saved as `.wireskein` with *Save as…* in the Capture panel once it ends. With *Write to* set before it starts, it is written to that file when it ends. Closing an unsaved recording asks whether to save it. Markers, notes, analysis hints and the channel layout go in the recording's file, so whoever opens it sees it the same way.

## 7. Next steps

- **The command line and CI**: `wireskein-rs capture` and `wireskein analyze` run the same capture and analysis automatically. In a test, only the captures of an NG need be kept. → [Advanced guide](guide-advanced.md)
- **Having an AI agent use it**: through the MCP server (`wireskein mcp`) or the desktop app's local API, an AI agent captures, analyzes and checks. → [Guide for AI agents](ai-guide.md)
- **Pass or fail in tests**: write what the wire should show (a 1 kHz square wave, an I2C write to 0x42) and check the recording against it. → [Checking captures in tests](capture-test-guide.md)
- **A protocol of your own**: add your own frames on UART and the like with a definition file. → [Protocols of your own](protocols.md)
