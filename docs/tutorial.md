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
| The demo device | No hardware: the app makes UART, I2C and SPI signals itself | To learn the app first |
| An OEP probe | A board with [Open Embedded Probe](https://github.com/Open-Embedded-Probe/oep-spec) firmware (an ESP32-P4 and others). Plugged in over USB, it shows in the device list | An ESP32-P4: 20 MS/s on 16 lines, 40 MS/s on 8, 160 MS/s on 2 |
| A WeAct CH32H417 board | With OEP firmware, used as an OEP probe | Streaming on up to 16 lines (6.25-200 MS/s) |
| A logic analyzer sigrok supports | With [sigrok](https://sigrok.org/)'s `sigrok-cli` installed, the devices sigrok supports (cheap 8-channel boards with a Cypress FX2 (fx2lafw), Kingst LA2016, DreamSourceLab DSLogic and more) show in the device list | An fx2lafw board: about 24 MS/s on 8 lines |

- For sigrok's devices, install `sigrok-cli` (found where its installer puts it, or on PATH), or add a vendor's build of it by its full path in the capture's *sigrok-cli programs* ([adding a capture device](devices.md) §5). A sigrok device captures one-shot only.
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

There is no need to work it out: choose *What to measure* when you capture, and the app sets the rate by this rule (§4.2). A capture taken short of the rate is read as far as it goes, and the summary says it fell short and what rate to use (§6.1). It does not misread in silence.

## 3. Getting ready

### 3.1 Installing the app

From a GitHub release, choose what suits you.

- **An installer**: a setup (`.msi`) on Windows, a disk image (`.dmg`) on macOS, a package (`.deb`) or an AppImage on Linux (named `wireskein-VERSION-TARGET` and the extension). Once installed, double-clicking a `.wireskein` file opens it in WireSkein; with the app already open, it opens in a tab of that app rather than in a new window. `.sr` and `.vcd` files keep opening with the program they opened with (PulseView, GTKWave, ...): WireSkein is offered under *Open with*, where you can also make it the one they always open with. An AppImage is a single file with nothing to install, so its file types are left to a desktop integration tool such as AppImageLauncher (they are inside it).
- **The portable app**: unpack the `wireskein-VERSION-TARGET-portable` archive (.zip on Windows, .tar.gz on Linux and macOS) and start `wireskein-gui` in it. Its settings stay in the `wireskein-config` folder beside it, so it can live on a USB stick; it writes nothing to the PC. `wireskein-gui --where` tells where the settings are.

Both hold the command line, `wireskein-rs` (in `/usr/bin` from the `.deb`, beside the app in the portable one; in the app's folder from the Windows and macOS installers, not added to PATH). With Python, `pip install wireskein` gives the `wireskein` command line and a web app to look at recordings in the browser (`wireskein gui`).

### 3.2 Wiring

1. **Connect GND.** Always connect the analyzer's GND to the board's GND. Without it, the 0s and 1s are not read right.
2. **Check the voltage.** Check what the analyzer's inputs take. Most OEP probes are 3.3 V microcontrollers: do not wire a 5 V signal to one directly.
3. **Connect the signals.** Wire the probe's lines to the lines you want to see, and note which went to which channel (SCL on D1, SDA on D2, for instance).
4. **Plug it into the PC over USB.**

Long wires can add pulses that are not there (reflections, crosstalk). Keep them short, with a GND wire close by ([capturing](capturing.md) §3).

## 4. Capturing

### 4.1 The start screen

`wireskein-gui` opens on its start screen.

- **New capture** (F5): on to the capture's settings.
- **Open a file** (Ctrl+O): open a recording (§5).
- **Try the demo**: on to the capture's settings with the demo device, no hardware needed.

Below them are the devices connected, the files opened lately and the presets kept. A device plugged in shows in the list at once.

The example here is *Try the demo*. With a device, press *New capture* and choose yours in the device list.

### 4.2 The capture's settings

The capture's settings come in four steps, top to bottom.

1. **Device**: choose the device to use. The list gives each one's channels and highest rate (a device whose listing does not tell them, as an OEP probe, gives them from the first time it is opened). The device used last time, if connected, is chosen already.
2. **What to measure**: add what you want to measure.
   - *+ Add* a protocol (UART, I2C, SPI, ...) and, if you know it, its speed (the baud rate or the clock's frequency).
   - The app gives it free channels and names its lines (`SCL`, `SDA`, ...). A UART's line is `TX` or `RX` by which way it goes (the target sending or receiving): the first UART's is `TX`, the second's `RX`, and you can choose. Change the channels to match your wiring.
   - Not knowing what is there, leave it at *Automatic (find them)*: choose the channels only, and the analysis finds the buses after the capture.
   - With the demo, the four buses the demo device sends (a UART on D0 (`TX`), an I2C on D1 and D2, an SPI on D3-D6, a UART on D7 (`RX`)) are there already.
3. **Capture settings**:
   - **Rate**: set from *What to measure* by §2.3's rule (10 / T). Where the device cannot reach it, the highest it can; a bus left under 5 / T shows ▲ and why. You can change it by hand.
   - **Mode**: *One-shot* (one capture of the length set) is enough to start. *Stream* captures for a long time.
   - **Length**: in samples or seconds. Try 0.1 to 1 s at first.
   - **Trigger**: to start at a given change. *none (at once)* will do at first.
   - **Threshold**: the voltage between 0 and 1, where the device lets you set it.
4. **Pass conditions (optional)**: to have the result passed or failed.
   - Tick *Everything to measure is found*, *No decoding errors*, *No data lost*.
   - With conditions, the summary says *Pass* or *Fail*, and which condition failed.

A field with a problem (two lines of one name, a value the device does not have, and so on) shows ▲ and why; *Start* stays off until it is put right. The ▲ of a bus under 5 / T is a warning: you can capture as it is (that bus may not read). A form you use often can be kept as a named preset (*Presets*), what to measure and the pass conditions with it.

### 4.3 Capturing

Press *Start* (F5). While it runs, the waveform scrolls by and it shows the bytes received and the data waiting to be written. It stops at the length set; *Stop* (Shift+F5) stops it sooner. Ctrl+F5 takes the same capture again.

When it ends, the recording opens, the analysis starts by itself, and the summary comes to the front (§6.1). The protocols, channels and speeds given in *What to measure* go into the recording as analysis hints.

## 5. Opening a recording

To look at a recording you have, choose it with *Open a file* (Ctrl+O) on the start screen, drop the file on the window, or double-click it: WireSkein recordings (`.wireskein`), sigrok's (`.sr`) and VCD (`.vcd`). A test run a test recorded (its folder or `run.json`) opens too.

A recording opened is analyzed by itself and its summary comes to the front, as with a capture.

## 6. Reading the results

### 6.1 The summary

The *Summary*, at the front after a capture or an open, puts what was found on one page.

- **Recording**: its length, rate and channels; data lost, where and how much, if any.
- **Buses found**: each bus's protocol, channels, how sure it is, its frames, its errors and what could not be read.
- **Reading quality**: the buses read short of the rate, with the rate to use; channels with much noise (glitches, ringing); channels that stopped.
- **Verdict**: with pass conditions, *Pass* or *Fail*, and which condition failed.

For `demo:buses` it shows these four buses found, with no errors and no data lost. The UART on D7 may be *likely*: all it sends is a short `OK` again and again, too little to be sure. The other three are *confirmed*.

- a UART on D0 (115200 bps, `Hello, wireskein!`)
- an I2C on D1 and D2 (100 kHz, a write to address 0x50 and a read of 2 bytes)
- an SPI on D3-D6 (mode 0, a flash's JEDEC id read)
- a UART on D7 (57600 bps, `OK`)

How sure a bus is shows as one of three:

| Shown | Meaning |
| --- | --- |
| confirmed | What was recorded shows it is that protocol |
| likely | It looks like that protocol, but there is not enough to be sure (a short recording, few frames) |
| ambiguous | Another reading fits as well |

A click on a row of the summary takes the waveform and the results there.

### 6.2 Reading what it carries

- **Results**: what was decoded (frames, bytes, characters) in time order. Choosing a row moves the waveform there.
- **Waveform**: under each bus's data line, what was decoded, what it carries first (I2C's transactions, a UART's text lines and bytes) and how it was framed below (START/STOP, each data line's words, frames; *Layers shown of each bus* sets how many). An event at an instant (I2C's START, repeated START, STOP) is a pin-shaped mark of the same width at every zoom, its name beside it where there is room; marks too close to tell apart become one block with their count. A channel's name says what the analysis read on it (`SCLK (SPI CLK)`; `SCL (I2C)` where the name already says the role; `?` after a reading only likely). Hold the pointer over a channel's name for what is known of it (its bus, role and speed - a UART's baud, an SPI clock's or an I2C SCL's rate -, its changes), over a layer's name for what its items are, over an item for its times; the time under the pointer is written in the ruler. The wheel zooms, a drag moves it, the F key shows all.
- **Buses found**: each bus in detail, with the buttons that change how it is read.
- **Measure**: the time, period, pulse width and so on where the pointer is.

### 6.3 When it does not read well

WireSkein does not fill in with a guess: the summary says what it could not read, and why.

- **The rate fell short**: it gives the rate needed. *Capture again at this rate* puts that rate in the capture's settings.
- **Much noise**: it names the channels with many glitches or much ringing. Shorten the wires, run GND close by.
- **Data lost**: a capture that lost data on the way is a failure; what came is kept. Take fewer channels or a lower rate, or lighten the PC's load, and capture again.
- **Read as another protocol**: in *Buses found*, *Not this* on the bus analyzes again without that reading. *It is…* lets you give the protocol, channels and baud rate by hand. *One bus* makes the channels chosen one bus. What you give stays in the recording, and *Use for the next capture* puts it in the capture's *What to measure*.

### 6.4 Saving

*Save* (Ctrl+S) saves it as `.wireskein`. A capture kept in memory is named after its device and its number in the app (`demo-buses-1.wireskein`), and asks where on its first save. Closing an unsaved recording asks whether to save it. Markers, notes, analysis hints and the channel layout go in the recording's file, so whoever opens it sees it the same way.

## 7. Next steps

- **The command line and CI**: `wireskein-rs capture` and `wireskein-rs analyze` run the same capture and analysis automatically, and a preset made in the app works there as it is (export it from *Presets*, then `wireskein-rs capture --preset FILE -o OUT.wireskein`: what to measure and the pass conditions too, exit 1 when they fail). In a test, only the captures of an NG need be kept. → [Advanced guide](guide-advanced.md)
- **Having an AI agent use it**: through the MCP server (`wireskein mcp`) or the desktop app's local API, an AI agent captures, analyzes and checks. → [WireSkein for AI agents](ai-guide.md)
- **Pass or fail in tests**: write what the wire should show (a 1 kHz square wave, an I2C write to 0x42) and check the recording against it. → [Testing with captures](capture-test-guide.md)
- **A protocol of your own**: add your own frames on UART and the like with a definition file. → [Protocols of your own](protocols.md)
