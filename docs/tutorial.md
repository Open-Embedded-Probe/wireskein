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

There is no need to work it out: the app begins at a rate with room to spare on your device, and with the buses given it sets the rate by this rule (§4.3). A capture taken short of the rate is read as far as it goes, and the results say it fell short and what rate to use (§6.1). It does not misread in silence.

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

- **New capture** (F5): the *Capture* settings open at the left.
- **Open a file** (Ctrl+O): open a recording (§5).
- **Try the demo**: on to the *Capture* settings with the demo device chosen, no hardware needed.

Below them are the devices connected, the files opened lately and the presets kept. A device plugged in shows in the list at once.

The example here is *Try the demo*. With a device, press *New capture* and choose yours in the device list.

### 4.2 The screen

Each thing on the screen has one place.

- **The bar on the left**: *Capture*, *Results*, *Channels*, *Find*, *Measure*, and *Settings* at its foot. Each shows one side beside it; pressed again, it folds away and leaves the room to the waveform.
- **The bar at the top**: the menus, the capture settings changed most (device, channels, how, trigger) and the green *● Capture*: capture again from wherever you are.
- **The middle**: the waveform; under it the results list, the text (terminal), and the tables and pictures of the tools you open.
- **Details**: what is chosen (a channel, a bus, an item read, a marker, a range; with none, the recording) and what can be done with it. At the right in a wide window, else at the right of what is under the waveform.
- **The foot**: the device open, how far the analysis is (a click lists the background work), the time at the pointer.

Drag the edges between them to size them; they stay so the next time. The panels are fixed, so none moves by accident. To arrange them as you like, turn off *View → Arrangement → Fixed arrangement* (*Back to the first arrangement* undoes it). Every command is found by its name in the command palette (Ctrl+Shift+P).

### 4.3 The capture's settings

**Choosing the channels and capturing** is all there is to it. No bus or line name has to be given: the app finds them after the capture.

1. **Device**: choose the device to use. The list gives each one's channels and highest rate (a device whose listing does not tell them, as an OEP probe, gives them from the first time it is opened). The device used last time, if connected, is chosen already. The one in use has the circle before it filled and says "in use" ("not open" until it is opened); it is the one under **Device** on the bar at the top.
2. **Channels**: press the channels to use in the grid of `D0`, `D1`, ...; *All*, *First 8* and *None* take many at once. The first 8 are taken to begin with. Above the grid are how many are taken and the fastest rate for that many (some devices are faster with fewer). The recording's channels keep these names.
3. **How to capture**: the app chooses the mode, the rate and the length from the device and the channels taken. None is a fixed value: each way says in numbers what it comes to on your device. *Automatic* will do to begin with.
   - **Automatic**: a rate with room to spare. A device that sends its samples over USB as it takes them (an FX2, an OEP probe that streams) loses data more easily the nearer it is to its fastest, so it takes at most half of the fastest these channels allow, and goes on **until you stop it** (an FX2 with 8 channels: 12 MS/s; with `D8` or above taken: 6 MS/s). A device that keeps them in its own memory takes once, until its memory is full at that rate (10 seconds at most). After a capture that lost data, the rate stays under the one it was lost at.
   - **Fine**: the fastest the device gives. Its own memory then lasts a shorter time; a device that sends as it takes may lose data.
   - **Longer**: about a tenth of the rate, for a longer time (a smaller recording where it goes until stopped).
   - **Set by hand…**: the mode, the rate and the length, from what they are now. The rate is used as you set it, and you are told when the device has no room at it. The length is in seconds or samples; 0 in *Stream* is until stopped.
   - **Trigger**: to start at a given change. None will do at first. With one, it is taken once, from that change.
   - Under the choices is why the rate is what it is. With a bus too fast for it (§2.3's rule, 10 / T), the results say the rate is too low, and which to use.
   - *More settings* holds what else the device lets you set: the threshold, where to save, and so on.
4. **Optional** (not needed to capture), shown when unfolded:
   - **Buses to look for**: *+ Add* a protocol (UART, I2C, SPI, ...), its speed if you know it, and its channels. The analysis takes them as hints, and the rate follows them (10 / T); a bus left under 5 / T says why.
   - **Channel names**: to record `SCL` in place of `D1`. *Name by role* names the lines of the buses given.
   - **Pass conditions**: tick *Everything to measure is found*, *No decoding errors*, *No data lost*, and every capture is passed or failed.

   What is given is said while it is folded ("UART, I2C given · 2 conditions"), and *Clear what is given* lets it all go.

A field with a problem (two channels of one name, a value the device does not have, and so on) shows ▲ and why; it does not capture until it is put right. Settings you use often can be kept as a named preset (*Presets*), the buses and the pass conditions with them.

### 4.4 Capturing

Press *● Capture* at the top (F5). While it runs, the waveform scrolls by, and the top of *Capture* shows the bytes received and the data waiting to be written. Where it goes until stopped, *■ Stop* (Shift+F5) ends it, and what was taken is the recording. Where it has a length, it ends there (*■ Stop* ends it sooner). Left running, it ends by itself before the disk has less than 1 GB free or the recording takes half of the memory that was free, what was taken kept (*Results* says why). Ctrl+F5 takes the same capture again.

When it ends, the recording opens, the analysis starts by itself, and *Results* comes to the front (§6.1). The buses given, if any, go into the recording as analysis hints.

## 5. Opening a recording

To look at a recording you have, choose it with *Open a file* (Ctrl+O) on the start screen, drop the file on the window, or double-click it: WireSkein recordings (`.wireskein`), sigrok's (`.sr`) and VCD (`.vcd`). A test run a test recorded (its folder or `run.json`) opens too.

A recording opened is analyzed by itself and *Results* comes to the front, as with a capture.

## 6. Reading the results

### 6.1 Results

*Results*, at the front after a capture or an open, says what was found, top to bottom.

- **A line first**: what to look at before anything else ("4 buses read", "Only D7 is not certain", "Data was lost").
- **Verdict**: only where something judges the recording (pass conditions, a test run): passed or failed, and which condition failed.
- **Buses found**: each bus's protocol, channels and speed, how much was read (how sure it is, when it is not certain), its errors and what could not be read.
- **Reading quality**: the buses read short of the rate, with the rate to use; channels with much noise (glitches, ringing); channels that stopped.
- **Recording**: its length, rate and channels; data lost, where and how much, if any.

With no pass conditions yet, *Set conditions* at the end leads to them.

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

A click on a bus takes the waveform and the results list there, and the details show the bus.

### 6.2 Reading what it carries

- **Results**: what was decoded (frames, bytes, characters) in time order. Choosing a row moves the waveform there.
- **Waveform**: under each bus's data line, what was decoded, what it carries first (I2C's transactions, a UART's text lines and bytes) and how it was framed below (START/STOP, each data line's words, frames; *Layers shown of each bus* sets how many). An event at an instant (I2C's START, repeated START, STOP) is a pin-shaped mark of the same width at every zoom, its name beside it where there is room; marks too close to tell apart become one block with their count. A channel's name says what the analysis read on it (`SCLK (SPI CLK)`; `SCL (I2C)` where the name already says the role; `?` after a reading only likely). Hold the pointer over a channel's name for what is known of it (its bus, role and speed - a UART's baud, an SPI clock's or an I2C SCL's rate -, its changes), over a layer's name for what its items are, over an item for its times; the time under the pointer is written in the ruler. The wheel zooms, a drag moves it, the F key shows all.
- **Details**: what is chosen. A bus: its channels, its speed, how sure the reading is and why, the buttons that change how it is read. A channel (press its name beside the waveform): its frequency, pulse width and duty, its colour and name. Whatever is chosen, the pulse under the pointer and what lies between the cursors are measured there.
- **Find**: words in what was read, errors, edges, short pulses, a pattern over several channels, the markers.
- **Measure**: the measurements table, every period of a line, the delay between lines, another recording to compare, the analog tools. Their tables and pictures open under the waveform.

A channel keeps the name it was captured by, with the role found beside it: `D3 (SPI CLK)`. To change the name itself, press *Name the channels so* in a bus's details for the names of its roles (`SCL`, `SDA`, ...), or type one in the channel's details.

### 6.3 When it does not read well

WireSkein does not fill in with a guess: the results say what it could not read, and why.

- **The rate fell short**: it gives the rate needed. *Capture again at this rate* puts that rate in the capture's settings.
- **Much noise**: it names the channels with many glitches or much ringing. Shorten the wires, run GND close by.
- **Data lost**: a capture that lost data on the way is a failure; what came is kept. Take fewer channels or a lower rate, or lighten the PC's load, and capture again.
- **Read as another protocol**: choose the bus in *Results*; *Not this bus* in its details analyzes again without that reading. *Correct it…* lets you give the protocol, channels and baud rate by hand. *One bus* makes its channels one bus. What you give stays in the recording, and *Use for the next capture* puts it in the capture's *Buses to look for*.

### 6.4 Saving

*Save* (Ctrl+S) saves it as `.wireskein`. A capture kept in memory is named after its device and its number in the app (`demo-buses-1.wireskein`), and asks where on its first save. Closing an unsaved recording asks whether to save it. Markers, notes, analysis hints and the channel layout go in the recording's file, so whoever opens it sees it the same way.

## 7. Next steps

- **The command line and CI**: `wireskein-rs capture` and `wireskein-rs analyze` run the same capture and analysis automatically, and a preset made in the app works there as it is (export it from *Presets*, then `wireskein-rs capture --preset FILE -o OUT.wireskein`: the buses given and the pass conditions too, exit 1 when they fail). In a test, only the captures of an NG need be kept. → [Advanced guide](guide-advanced.md)
- **Having an AI agent use it**: through the MCP server (`wireskein mcp`) or the desktop app's local API, an AI agent captures, analyzes and checks. → [WireSkein for AI agents](ai-guide.md)
- **Pass or fail in tests**: write what the wire should show (a 1 kHz square wave, an I2C write to 0x42) and check the recording against it. → [Testing with captures](capture-test-guide.md)
- **A protocol of your own**: add your own frames on UART and the like with a definition file. → [Protocols of your own](protocols.md)
