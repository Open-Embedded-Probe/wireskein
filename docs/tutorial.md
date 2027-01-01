# Your first logic analyzer

[日本語](tutorial.ja.md)

A tutorial for people who have never used a logic analyzer. First you go once around, from a capture to its results, with no hardware at all (§2). Then you choose a device, wire it to a circuit of your own, and capture that.

| Where to go | Section |
| --- | --- |
| What a logic analyzer does | [§1](#1-what-a-logic-analyzer-is) |
| Once around with the demo, no hardware | [§2](#2-once-around-with-the-demo) |
| Choose a device and wire it | [§3](#3-choosing-a-device), [§4](#4-wiring) |
| Capture your own circuit and read the results | [§5](#5-capturing-your-own-circuit), [§6](#6-reading-the-results) |
| Put right what did not read well | [§7](#7-when-it-does-not-read-well) |

Everything on the screen is explained in [Using the app](app.md). This page has only what you need to begin.

## 1. What a logic analyzer is

A logic analyzer records the 0s and 1s of digital signals, on many lines at once, at a fixed interval. It records what a microcontroller and the chips around it say to each other over UART, I2C, SPI and the like, so you can look later at what was sent, when, and on which line.

- **Threshold**: what is on a line is a voltage. The analyzer reads a voltage above a certain level as 1 (high) and one below it as 0 (low). That level is the threshold.
- **Sample rate**: how many times a second it reads the 0s and 1s, in S/s (samples a second): 24 MS/s is 24 million a second. A faster signal needs a higher rate (§3.3).
- **Channels**: how many lines it records at once.
- **Decoding**: reading a run of 0s and 1s back as what was said, such as "0x00 written to address 0x50".

**Against an oscilloscope**: an oscilloscope shows a voltage's shape (slow edges, noise, levels) in detail, on 2 to 4 lines or so. A logic analyzer does not keep the shape, and in exchange records 8, 16 or more lines at once for a long time.

For more on voltages and thresholds, read [What a signal is](https://open-embedded-probe.github.io/wireskein-samples/signal/) in the sample collection.

In most programs you first say which line carries what, and then decode. WireSkein finds by itself which channels carry which protocol. You can start without telling it anything.

## 2. Once around with the demo

You need no hardware, and nothing to install.

### 2.1 Capture

1. Open the [web app](https://open-embedded-probe.github.io/wireskein/) in a browser. If you have the desktop app (`wireskein-gui`), start that: the screen is the same.
2. Press *Try the demo* (2 in the picture).

![The start screen: 1 is the list of devices, 2 is "Try the demo"](images/guide/start.en.webp)

The demo device is a make-believe one: the app makes its signals. One press chooses it and captures from it.

### 2.2 The screen

When the capture ends, you see this.

![The demo captured: 1 is "Capture", 2 the line of results, 3 the waveform, 4 the list of results read](images/guide/result.en.webp)

1. **● Capture**: press it to capture again (F5).
2. **The line of results**: look here first. It says "4 buses read". A problem, if there is one, is said here.
3. **The waveform**: the highs and lows of each line. Under a line of a bus is what was read on it.
4. **Results read**: the list of what was read. The chips above it choose a bus.

The demo has four buses. Nobody told the app which line is which: it found them in the waveform.

| Lines | Bus found | What it carries |
| --- | --- | --- |
| D0 | UART, 115200 bps | `Hello, wireskein!` |
| D1 and D2 | I2C, 100 kHz | a write to address 0x50 and a read of 2 bytes |
| D3 to D6 | SPI, mode 0 | a flash chip's ID read |
| D7 | UART, 57600 bps | `ok 42` |

### 2.3 Read what was sent

1. Above the list, press the chip of the I2C. The list has only the I2C's transactions now.
2. Press the first row. Upright lines on the waveform mark where that transaction is.
3. Put the pointer on the mark and turn the mouse wheel to zoom in. Drag the waveform to move left and right.

![An I2C transaction near enough to see its bits: the 0s and 1s read are written on SDA](images/guide/bits.en.webp)

Zoomed in, the bits read are written on the line, `0` and `1`. The small arrows on the clock's line are the edges (the changes between high and low) those bits were read on.

The boxes below are the bits taken together, 8 at a time.

- `W 0x50`: a call to the chip at address 0x50, to write (W) to it.
- `0x00`: the value sent.
- the `0` between two boxes: the chip's sign that it got the byte (an ACK).
- `S` and `Sr`: where the exchange starts, and where it starts again without a stop.

It works the other way round too: press a box on the waveform, and its row in the list is chosen. If you get lost, the **F** key shows everything again.

That is once around. With a circuit of your own you do the same.

## 3. Choosing a device

### 3.1 The devices you can use

| Device | How | Roughly how fast |
| --- | --- | --- |
| **A board with an ESP32-P4** (for a first one) | Put [Open Embedded Probe](https://github.com/Open-Embedded-Probe/oep-spec) (OEP) firmware on it. Plugged in over USB, it shows in the device list | 20 MS/s on 16 lines, 40 MS/s on 8, 160 MS/s on 2 |
| WeAct Studio's Logic Analyzer V2 (its chip is a CH32H417) | With OEP firmware too | up to 16 lines, 200 MS/s at most |
| A logic analyzer you can buy | With [sigrok](https://sigrok.org/)'s `sigrok-cli` installed, the devices sigrok supports (cheap 8-channel FX2 boards and more) show in the list; some need more to be set up, which [the table of devices](devices.md#6-which-devices-can-be-captured-from-directly) tells | an FX2 board: about 24 MS/s on 8 lines |
| A Saleae logic analyzer | With Logic 2 running and its automation server turned on, it shows in the list ([how](devices.md#7-saleae-through-its-automation-server)) | as Logic 2 allows |
| An oscilloscope on the network or on USB | RIGOL, Siglent, Keysight, R&S, Tektronix, LeCroy, GW Instek and Hantek MPO6000 / HRDO2000, by typing `scope:` and its address as the device (one on USB: choose it in the list) ([how](devices.md#8-oscilloscopes-on-the-network-or-on-usb)). For any other, save the waveform to a file and open that | as the scope is set |
| A PicoScope | The 2000, 3000, 4000, 5000 and 6000 series, in the list of devices once the maker's PicoSDK is installed ([how](devices.md#9-picoscope-through-picosdk)) | by its model and how many channels are on |
| A Digilent Analog Discovery or Digital Discovery | In the list of devices once Digilent's WaveForms is installed ([how](devices.md#10-digilent-through-waveforms)) | an Analog Discovery 2: 100 MS/s for a short capture, some MS/s for a long one |
| An Ikalogic SP209, SP259, SP1000G or SQ | In the list of devices while ScanaStudio 6 runs ([how](devices.md#11-ikalogic-through-scanastudio)) | what the device's memory holds, at its full rate |
| A Nordic Power Profiler Kit II | In the list of devices once connected; it takes the current a board draws ([how](devices.md#12-power-profiler-kit-ii)) | 100 kS/s; ten minutes, or hours at fewer values a second |
| An oscilloscope, or any other | Capture with its own program, save as CSV or the like, and open that in WireSkein | depends on the device |

- Only OEP probes and FX2 boards have been tried for real. The others are tested against stand-ins, made from the makers' documents for the most part. If yours does not work, [send a report](device-report.md).
- A board with OEP firmware is called an **OEP probe**. One with analog inputs records voltages alongside.
- [Choosing an instrument](https://open-embedded-probe.github.io/wireskein-samples/choosing/) in the sample collection compares the devices by their waveforms.
- A vendor's own build of sigrok-cli works too ([adding a capture device](devices.md) §5).

### 3.2 How many channels

Add up the lines of the buses you want to see.

| Bus | Lines |
| --- | --- |
| UART | TX, RX (1 if one way) |
| I2C | SCL, SDA |
| SPI | SCLK, MOSI, MISO, CS (one more for each further CS; for a display, also its D/C line) |
| SWD | SWCLK, SWDIO |

Add more for an interrupt or reset line you want to see alongside. For most hobby circuits 8 are enough.

### 3.3 What rate

Aim for **10 samples in the shortest time you look at (T)**, 5 at least. T is the shorter of the clock's high and low for a bus with a clock, and one bit for a UART.

| Signal | T | At least (5 / T) | Norm (10 / T) |
| --- | --- | --- | --- |
| UART 115200 bps | 8.7 µs | 0.6 MS/s | 1.2 MS/s |
| I2C 100 kHz | 5 µs | 1 MS/s | 2 MS/s |
| I2C 400 kHz | 0.6 µs (its high is the shorter) | 8 MS/s | 16 MS/s |
| SPI 1 MHz | 0.5 µs | 10 MS/s | 20 MS/s |
| SPI 10 MHz | 50 ns | 100 MS/s | 200 MS/s |

You will often read "5 to 10 times the clock" instead. The table asks for 10 to 20 times, twice as much. 5 to 10 times is enough **to read what is sent**. The table also covers a clock whose high and low differ, and leaves enough to measure times. If your device cannot reach it, 5 to 10 times is still worth a try. [Sample rate](https://open-embedded-probe.github.io/wireskein-samples/sampling-speed/) in the sample collection shows how a signal looks at each speed.

**There is no need to work it out.** The app begins at a rate with room to spare on your device. If it was too low, the results say which rate to use (§7).

## 4. Wiring

1. **Switch the circuit off**, so that a slip onto the next pin shorts nothing.
2. **Check the voltage.** Look up what the analyzer's inputs take. Most OEP probes are 3.3 V microcontrollers: **a 5 V signal wired straight to one can destroy it**.
3. **Connect GND.** Always connect the analyzer's GND to the board's GND. Without it, the 0s and 1s are not read right.
4. **Connect the signals.** Note which line went to which channel (SCL on D1, SDA on D2, for instance).
5. Plug the analyzer into the PC over USB, and switch the circuit on.

Keep the wires short, and connect GND close to the signals: long wires can add pulses that are not there. How to bring 5 V down, and what the wiring does to a waveform, is in [Connecting the instrument](https://open-embedded-probe.github.io/wireskein-samples/connecting/) in the sample collection.

## 5. Capturing your own circuit

### 5.1 Getting the app

- **Only an OEP probe?** Then there is nothing to install. Open the [web app](https://open-embedded-probe.github.io/wireskein/) in Chrome or Edge on a computer, and choose the probe with *Add a USB probe…* beside the device list.
- **Another device?** Install the desktop app from a GitHub release: the `.msi` on Windows, the `.dmg` on macOS, the `.deb` or the AppImage on Linux. There is also a portable one with nothing to install ([more](app.md#1-installing-the-app)).

### 5.2 Setting up and capturing

Go down the start screen.

1. **① Device**: press your device's row in the list. If it is not there, plug it in again and press *List again*.
2. **② Lines used**: choose the channels you wired. The first 8 are taken to begin with.
3. **③ Rate and length**: leave it at *automatic*.
4. **④ Trigger**: leave it at *At once*.
5. Press **● Capture** (F5), and **make the circuit do its work**: read the sensor, send the text, whatever you want to see.
6. When it has happened, press *■ Stop*. Some devices stop by themselves after a fixed length.

No bus or line name has to be given.

**To see what is sent right after a reset**, press *● Capture* first and then reset the circuit.

**To wait for something that comes at an unknown time**, use the trigger. At ④, open *Wait for a change of a line…* and choose a condition for a line (↑ rising edge, ↓ falling edge, H while high, L while low), and the capture is taken when that comes. A UART rests high, so ↓ catches it from its first character.

For finer settings see [Using the app](app.md#3-capturing) §3.

## 6. Reading the results

### 6.1 In what order

1. Look at **the line of results**: how many buses were read, and whether there is a problem.
2. Look at **the frames** on the waveform. They are what the app found worth a look by itself: an address nobody answers, a thin pulse, a line that stays low. Each frames that very line for just that time. Red is something that did not work, orange something with little room to spare, blue something good to know.
3. Read what was sent in **Results read**, and see whether the addresses and values are the ones you expect.

What you want to read in one go, a UART's log say, is better as *Text* (above the list): it runs on as in a terminal.

A line keeps the name it was captured by, `D1`, with the role found beside it, as in `D1 (I2C SCL)`.

### 6.2 How sure it is

Each bus found says how sure that is.

| Shown | Meaning |
| --- | --- |
| confirmed | What was recorded shows it is that protocol |
| likely | It looks like that protocol, but there is not enough to be sure (a short recording, few frames) |
| ambiguous | Another reading fits as well |

If a bus is not *confirmed*, hold the pointer over its chip: it says why, and what would make it sure. Mostly that is a longer recording with more varied content.

### 6.3 When the other side does not answer

A bus can read well while the other side does not answer. Its chip says so.

- ***no answer from 0x48***: an I2C address that never acknowledged. Look at that device's power, its wires and its address.
- ***nobody acknowledges***: a CAN bus where no frame has an ACK. Look at the other node's power, its wires and its bit rate.

## 7. When it does not read well

WireSkein does not fill in with a guess: it says what it could not read, and why. Look at the line of results, and at the lines' names at the left of the waveform.

| What it says | Why, and what to do |
| --- | --- |
| **The device is not found, or the capture fails** | See what to check, and how to send a report of it, in [When a device cannot be used](device-report.md) |
| **No line moves** | If all are at the level they rest at, nothing was sent meanwhile: capture longer, or use a trigger. If a line of an I2C or a UART stays low, it lacks a supply, GND or a pull-up, or a wire is off |
| ***RX: stays high*** | The other side sent nothing on that line |
| **The rate fell short** | It gives the rate needed. *Capture again at this rate* puts it in the settings |
| **No bus found, though a line moves** | One character, or the same one again and again, is too little to tell a bus by. Send something longer, or press *Add a bus* and give the protocol, the lines and the speed: it is read as you say |
| **Much noise** | Shorten the wires, and connect GND close to the signals |
| **Data lost** | The capture lost data on the way. What came is kept. Take fewer lines or a lower rate, and capture again |
| **An SPI or an I2S read as a UART** | Its clock was not captured. A data line alone looks much like a UART. Capture the clock with it, and CS if there is one |
| ***an I2S's clocks*** and no more | The clocks run, but there is no data. Start the microphone or the player, or capture the data line too |
| **Read as another protocol** | Choose the bus and press *Not this bus*: it is analyzed again without that reading. *Correct it…* lets you give the protocol, the lines and the speed by hand |

To find the cause of an odd waveform by its shape, see [Which noise is it?](https://open-embedded-probe.github.io/wireskein-samples/noise/) in the sample collection. How to tell too low a rate from noise in the command line's output is in [Capturing well](capturing.md).

Still read wrongly, though the rate is enough and the lines are clean? Then it is WireSkein's fault, and your recording is what mends it: [how to send it](capturing.md#7-still-read-wrongly-send-the-recording).

## 8. Saving and opening

- **Save** (Ctrl+S) as `.wireskein`. Your marks, notes and line names go into the file, so whoever opens it sees it the same way.
- **Open** (Ctrl+O): choose a recording, or drop it on the window. sigrok's `.sr`, VCD, an oscilloscope's CSV and others open too ([what opens](app.md#4-opening-a-recording)).
- **Captured too much?** You can narrow it to what matters, or cut that out ([tidying a long recording](app.md#7-tidying-a-long-recording)).

## 9. Next steps

- **What a fault looks like**: recordings of everyday symptoms (a sensor that does not answer, garbled text, an LED of the wrong colour), each with what to look at. All open in the browser. → [Sample waveforms, explained](https://open-embedded-probe.github.io/wireskein-samples/)
- **More of the app**: measure, find, mark, change the view. → [Using the app](app.md)
- **The command line and CI**: run the same capture and analysis automatically, with a pass or a fail. A preset made in the app works there as it is. → [Advanced guide](guide-advanced.md)
- **Having an AI agent use it**: through the MCP server (`wireskein mcp`) or the desktop app's local API, an AI captures, analyzes and checks. → [WireSkein for AI agents](ai-guide.md)
- **Pass or fail in tests**: write what the wire should show (a 1 kHz square wave, an I2C write to 0x42) and check the recording against it. → [Testing with captures](capture-test-guide.md)
- **A protocol of your own**: add your own frames on UART and the like with a definition file. → [Protocols of your own](protocols.md)
