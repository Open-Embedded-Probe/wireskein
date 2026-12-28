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
| The demo device | No hardware: the app makes UART, I2C and SPI signals itself, and UART and I2C as voltages | To learn the app first |
| An OEP probe | A board with [Open Embedded Probe](https://github.com/Open-Embedded-Probe/oep-spec) firmware (an ESP32-P4 and others). Plugged in over USB, it shows in the device list | An ESP32-P4: 20 MS/s on 16 lines, 40 MS/s on 8, 160 MS/s on 2 |
| WeAct Studio's Logic Analyzer V2 (its chip is a CH32H417) | With OEP firmware, used as an OEP probe | Streaming on up to 16 lines (6.25-200 MS/s) |
| A logic analyzer sigrok supports | With [sigrok](https://sigrok.org/)'s `sigrok-cli` installed, the devices sigrok supports (cheap 8-channel boards with a Cypress FX2 (fx2lafw), Kingst LA2016, DreamSourceLab DSLogic and more) show in the device list | An fx2lafw board: about 24 MS/s on 8 lines |

- For sigrok's devices, install `sigrok-cli` (found where its installer puts it, or on PATH), or add a vendor's build of it by its full path in the capture's *sigrok-cli programs* ([adding a capture device](devices.md) §5). A sigrok device captures one-shot only.
- An OEP probe lets each test choose the pins it captures, with no change to wiring or firmware. A board with analog inputs records voltages alongside.

### 2.2 How many channels

Add up the lines of the buses you want to see.

| Bus | Lines |
| --- | --- |
| UART | TX, RX (1 if one way) |
| I2C | SCL, SDA |
| SPI | SCLK, MOSI, MISO, CS (one more for each further CS; for a display, also its D/C line) |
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

You will often read "5 to 10 times the clock" instead. The table asks for 10 to 20 times, twice as much. 5 to 10 times is enough **to read what is sent**, as long as the clock is clean: with a high and a low of equal length, each gets at least 2 samples. The table also covers clocks with one side shorter (the high of I2C, or the SPI of a microcontroller that pauses), and leaves enough to measure the clock's width and the margin between a data change and the clock edge. If your device cannot reach the table's rate, 5 to 10 times is still worth a try.

There is no need to work it out: the app begins at a rate with room to spare on your device, and with the buses given it sets the rate by this rule (§4.3). A capture taken short of the rate is read as far as it goes, and the results say it fell short and what rate to use (§6.1). It does not misread in silence.

## 3. Getting ready

### 3.1 Installing the app

From a GitHub release, choose what suits you.

- **An installer**: a setup (`.msi`) on Windows, a disk image (`.dmg`) on macOS, a package (`.deb`) or an AppImage on Linux (named `wireskein-VERSION-TARGET` and the extension). Once installed, double-clicking a `.wireskein` file opens it in WireSkein; with the app already open, it opens in a tab of that app rather than in a new window. `.sr` and `.vcd` files keep opening with the program they opened with (PulseView, GTKWave, ...): WireSkein is offered under *Open with*, where you can also make it the one they always open with. An AppImage is a single file with nothing to install, so its file types are left to a desktop integration tool such as AppImageLauncher (they are inside it).
- **The portable app**: unpack the `wireskein-VERSION-TARGET-portable` archive (.zip on Windows, .tar.gz on Linux and macOS) and start `wireskein-gui` in it. Its settings stay in the `wireskein-config` folder beside it, so it can live on a USB stick; it writes nothing to the PC. `wireskein-gui --where` tells where the settings are.

Both hold the command line, `wireskein-rs` (in `/usr/bin` from the `.deb`, beside the app in the portable one; in the app's folder from the Windows and macOS installers, not added to PATH). With Python, `pip install wireskein` gives the `wireskein` command line and a web app to look at recordings in the browser (`wireskein gui`).

**With nothing installed**, the [web app](https://open-embedded-probe.github.io/wireskein/) has the same screen in the browser. It opens recordings, captures from the demo device and, in Chrome or Edge on a computer, from an OEP probe plugged in over USB: press *Add a USB probe…* beside the device list and choose the probe in the browser's list (once; after that it is in the device list whenever it is plugged in). Other devices need the desktop app. In Chrome and Edge a save (Ctrl+S) goes back to the file you opened, as in the desktop app; in other browsers it is a download.

### 3.2 Wiring

1. **Connect GND.** Always connect the analyzer's GND to the board's GND. Without it, the 0s and 1s are not read right.
2. **Check the voltage.** Check what the analyzer's inputs take. Most OEP probes are 3.3 V microcontrollers: do not wire a 5 V signal to one directly.
3. **Connect the signals.** Wire the probe's lines to the lines you want to see, and note which went to which channel (SCL on D1, SDA on D2, for instance).
4. **Plug it into the PC over USB.**

Long wires can add pulses that are not there (reflections, crosstalk). Keep them short, with a GND wire close by ([capturing](capturing.md) §3).

## 4. Capturing

### 4.1 The start screen

`wireskein-gui` opens with the capture's setup in the middle, in the order of the work. Go down it, then press *● Capture* (F5) at its foot.

- **① Device**: the devices connected. A press on a row chooses that device (the circle before it is filled, and it says "in use"). One just plugged in shows within a few seconds; *List again* looks at once. The device used last time, if connected, is chosen already.
- **② Lines used**: the grid of lines, to choose the channels taken (§4.3).
- **③ Rate and length**: *Auto* will do at first (§4.3).
- **④ Trigger**: *At once* will do at first. *Wait for a change of a line…* opens a condition for each line (↑ ↓ H L).
- **● Capture** (F5): captures with the settings above. It cannot be pressed until a device is chosen, and says why under it ("Choose a device", and so on). ② to ④ can be set once a device is chosen.

Beside them (under them in a narrow window) are the other ways in.

- **Open a file** (Ctrl+O): open a recording (§5).
- **Try the demo**: no hardware needed. One press chooses the demo device and captures it.
- The files opened lately, and the presets kept (a press puts that preset's settings in place).

The same settings are on the *Capture* tab's band above (changed in either place, they are one). *Channel settings* below lists the lines before anything is captured: their names and the trigger can be set there.

The example here is the demo. With a device, choose yours in the list of ①.

### 4.2 The screen

Each thing on the screen has one place: a ribbon above, the waveform in the middle, lists below, no panes at the sides.

- **The top line**: *Menu* (File, Edit, View and the other menus), the recordings' tabs, the capture's summary (device, lines, how, trigger; a press opens the *Capture* tab), the green *● Capture*, *Settings*. With the band folded or another tab shown, capture again from here.
- **The ribbon**: the tabs *Capture*, *Analysis*, *Measure*, *View* and their band, folded at first: press a tab to open it (left open, it is open the next time too). A tab is named for what you want to do. A band is groups with a caption, left to right in the order of the work, and a button's label says what it does. The pointer held on a control says in one sentence what a press does; a control that cannot be used now says why. The band holds what is used often; the rest is under *More ▾* at the band's right end (the same labels, the same sentences). In a narrow window a group that does not fit becomes a button of its caption and its value now, and opens when pressed (those that still find no room go into *More ▾*). *Fold the band* folds it to the tabs' row, and so does a press on the name of the tab shown; while folded, a tab pressed unfolds the band at that tab (the waveform moves down).
- **The line of results**: at the right of the ribbon's tabs (in a narrow window just above the waveform). The headline ("2 buses read"), the problems (only when there are any), *Add a bus*, *Analyze again*, the recording's length, rate and channels. While it captures: the time run, the rate, what was taken, the backlog and *■ Stop*. The buses found are the chips of *Results read* below (while the lists below are folded, they are on this line).
- **Analog lines**: a line taken as a voltage gets a digital line right under it (*└ digital*) by itself when it is a digital signal, and is analyzed like any other. The threshold is drawn as dashes on the analog lane. To change it, press the analog line's name and type it in *Digital at* on the card (`1.65`, or `1.4..1.9`; empty: the line goes; *Digital: find the threshold* puts it back).
- **The waveform**: a lane's label is the way into its channel: its name, the role found, the line's trigger mark where one is set (↑ ↓ H L; a line with none shows the place to press only under the pointer, left of the eye), a warning (only when there is one, in words), the grip that reorders (the dots left of the name: drag it), and at the right end the eye (a press hides the lane: it becomes a thin lane of its name, without its waveform and the decoded rows read on it; the closed eye of the thin lane brings it back. *Shown* in *Channel settings* below and on the channel's card is the same switch. With very many channels, the *View* tab's *Lanes* → *Leave hidden lanes out* takes the thin lanes away too, and the line of results then says how many are left out). When there are more lanes than fit, "▲ N more" and "▼ N more" above the labels, beside the ruler, say so (a press scrolls), and a thin bar at the right shows where you are. The trigger mark is there when the device open has that line. A name pressed chooses the channel and opens the card of its settings at the right of the label (below). The "⋯" beside the name shows that it can be pressed.
- **The lists below**: *Results read*, the two tables of settings (*Channel settings* and *Bus settings*, after a divider and in a quieter colour), and the tools opened (a table of measurements, the markers' table, …). *Results read* is where what the analysis read is read, as a table or as text (§6.2). *Channel settings* has every channel's every field; tick several rows and the row at the top changes them all. A tab with nothing in it says in one line what it is for. What a result row, a marker or a range chosen is, and what can be done with it, stands at the table's right (*Details of what is chosen* at the right of the tabs' row shows and hides it). The edge drags to size it; *Fold* folds it.
- **The foot**: the device open, how far the analysis is (a click lists the background work), the time at the pointer.

A channel's settings (name, colour, shown, height, group and order, the role and its correction, used in the capture, threshold, trigger, short pulses hidden, analog, measuring this channel) are on a card that opens when the name on its lane's label is pressed, in rows with a caption each. Ctrl and a press adds one more channel (again: lets it go); Shift and a press takes all from the one chosen last to this one. With several chosen the card says "N channels" and a change goes to all of them (a field whose values differ says "(differ)"). ◀ ▶ in the card's head go to the channel before and after. Escape, × or a press outside closes it. *All the channels in a table…* at its foot opens the table below, which changes the same settings. On a phone's width the card is a sheet from below.

The sizes are kept for the next time. The arrangement is fixed; to move the panels freely, turn off the *View* tab's *More ▾* → *Arrangement* → *Fixed arrangement* (*Reset the arrangement* brings it back). Every action is in the command palette (Ctrl+Shift+P) by name.

### 4.3 The capture's settings

The settings are on the *Capture* tab's band, left to right: device → lines used → rate and length → trigger → capture. *All settings…* beside *● Capture* opens every setting of the capture (each line's name, hints of buses, pass conditions, a rate and a length by hand, a software trigger, the threshold, where to save, presets). The button that opens only the hints of buses, the names and the pass conditions, and the rules, are under *More ▾* at the band's right end. With nothing open the same settings are also in the middle, on the start screen (§4.1).

**Choosing the channels and capturing** is all there is to it. No bus or line name has to be given: the app finds them after the capture.

1. **Device**: choose the device to use. The list gives each one's channels and highest rate (a device whose listing does not tell them, as an OEP probe, gives them from the first time it is opened). The device used last time, if connected, is chosen already. The one in use has the circle before it filled and says "in use" ("not open" until it is opened); it is the one under **Device** on the bar at the top.
2. **Lines used**: the group's button (`D0–D7 8 / 16`) opens a grid; press the channels to use among `D0`, `D1`, ...; *All*, *First 8* and *None* take many at once. The first 8 are taken to begin with. Above the grid are how many are taken and the fastest rate for that many (some devices are faster with fewer). The recording's channels keep these names.
3. **Rate and length**: the app chooses the mode, the rate and the length from the device and the channels taken. None is a fixed value: the field shows the way set, and the list it opens says for each way, in numbers, what it comes to on your device. *Automatic* will do to begin with.
   - **Automatic**: a rate with room to spare. A device that sends its samples over USB as it takes them (an FX2, an OEP probe that streams) loses data more easily the nearer it is to its fastest, so it takes at most half of the fastest these channels allow, and goes on **until you stop it** (an FX2 with 8 channels: 12 MS/s; with `D8` or above taken: 6 MS/s). A device that keeps them in its own memory takes once, until its memory is full at that rate (10 seconds at most). After a capture that lost data, the rate stays under the one it was lost at.
   - **Fine**: the fastest the device gives. Its own memory then lasts a shorter time; a device that sends as it takes may lose data.
   - **Longer**: about a tenth of the rate, for a longer time (a smaller recording where it goes until stopped).
   - **Set by hand…**: the mode, the rate and the length, from what they are now. The rate is used as you set it, and you are told when the device has no room at it. The length is in seconds or samples; 0 in *Stream* is until stopped.
   - **Trigger**: to start at a given change. *At once* (none) will do at first. Opened, the field lists every line taken with the conditions the device can wait for (↑ rising edge, ↓ falling edge, H while high, L while low). With one, it is taken once, from that change; pressed again, it is off. The trigger mark on a lane's label, the channel's card and the *Trigger* column of *Channel settings* below change the same setting (a device has one trigger line: put on another line, it leaves the first).
   - Under the choices is why the rate is what it is. With a bus too fast for it (§2.3's rule, 10 / T), the results say the rate is too low, and which to use.
   - *More settings* holds what else the device lets you set: the threshold, where to save, and so on.
4. **Optional** (not needed to capture), opened by *More ▾* → *Bus hints, names, pass conditions…*:
   - **Buses to look for**: *+ Add* a protocol (UART, I2C, SPI, ...), its speed if you know it, and its channels. The analysis takes them as hints, and the rate follows them (10 / T); a bus left under 5 / T says why.
   - **Channel names**: to record `SCL` in place of `D1`. *Name by role* names the lines of the buses given.
   - **Pass conditions**: tick *Everything to measure is found*, *No decoding errors*, *No data lost*, and every capture is passed or failed.

   What is given is said while it is folded ("UART, I2C given · 2 conditions"), and *Clear what is given* lets it all go.

With a problem in the settings (two channels of one name, a value the device does not have, and so on) *● Capture* cannot be pressed and says why at the button (in *All settings…* the field shows ▲ and why too); put right, it can be pressed again. Settings you use often can be kept as a named preset (*Presets*), the buses and the pass conditions with them.

### 4.4 Capturing

Press *● Capture* on the top line or at the band's right end (F5). The button turns to *■ Stop* at once and the line of results says what runs; until the first samples come, the middle of the waveform says "Capturing from …". After the capture, the line says "Analyzing…" with a moving mark until the buses are found. While it runs, the waveform scrolls by, and the line of results shows the time run, the rate, what was received and the data waiting to be written. Where it goes until stopped, *■ Stop* (Shift+F5) ends it, and what was taken is the recording. Where it has a length, it ends there (*■ Stop* ends it sooner). Left running, it ends by itself before the disk has less than 1 GB free or the recording takes half of the memory that was free, what was taken kept (the line of results and *See every result…* on the *Analysis* tab say why). Ctrl+F5 puts the settings back to those of the last capture and captures (with nothing changed since, the same as F5). A capture started while a recording is open is taken in a new tab: the recording before stays in its tab. A tab whose capture is not saved has a mark, and closing it asks whether to save; starting a capture never asks.

When it ends, the recording opens, the analysis starts by itself, and the line of results and *Results read* below show what was found (§6.1). The buses given, if any, go into the recording as analysis hints.

## 5. Opening a recording

To look at a recording you have, choose it with *Open a file* (Ctrl+O) on the start screen, drop the file on the window, or double-click it: WireSkein recordings (`.wireskein`), sigrok's (`.sr`), VCD (`.vcd`), CSV (`.csv`: WireSkein's, other analyzers', and what an oscilloscope saves), and the files instruments save of their own: Tektronix's `.isf`, LeCroy's `.trc`, Keysight's, RIGOL's and Siglent's `.bin`, and Logic 2's binary export (`.bin`). An oscilloscope's voltages are read as digital lines by themselves. Several files dropped or chosen at once open each in a tab of its own, except those of one shot saved a file a channel (`F0001CH1.CSV` and `F0001CH2.CSV`, `digital_0.bin` and `digital_1.bin`): those open as one recording, so a bus on two of them is read. A file that does not open is named with why. A folder opens too: a test run a test recorded (with its `run.json`), verified as it opens, or else the recordings in it.

A recording opened is analyzed by itself and the line of results shows what was found, as with a capture.

## 6. Reading the results

### 6.1 Results

The line of results (at the right of the ribbon's tabs) says what to look at first; the buses found are the chips of *Results read* below. *See every result…* on the *Analysis* tab opens what was found, top to bottom.

- **A line first**: what to look at before anything else ("4 buses read", "Only D7 is not certain", "Data was lost").
- **Verdict**: only where something judges the recording (pass conditions, a test run): passed or failed, and which condition failed.
- **Buses found**: each bus's protocol, channels and speed, how much was read (how sure it is, when it is not certain), its errors and what could not be read.
- **Reading quality**: the buses read short of the rate, with the rate to use; channels with much noise (glitches, ringing); channels that stopped.
- **Recording**: its length, rate and channels; data lost, where and how much, if any.

With no pass conditions yet, *Set conditions* at the end leads to them. The buses found and those hinted are in *Bus settings* below as well (protocol, the lines by role, speed, counts, how sure, its settings, tools).

For `demo:buses` it shows these four buses found, all *confirmed*, with no errors and no data lost; the line of results says "4 buses read".

- a UART on D0 (115200 bps, `Hello, wireskein!`)
- an I2C on D1 and D2 (100 kHz, a write to address 0x50 and a read of 2 bytes)
- an SPI on D3-D6 (mode 0, a flash's JEDEC id read)
- a UART on D7 (57600 bps, `ok 42`)

How sure a bus is shows as one of three:

| Shown | Meaning |
| --- | --- |
| confirmed | What was recorded shows it is that protocol |
| likely | It looks like that protocol, but there is not enough to be sure (a short recording, few frames) |
| ambiguous | Another reading fits as well |

A bus that is not *confirmed* says why where you look at it: hold the pointer over its chip in *Results read* (or over its layer's name beside the waveform), or choose it and read the details - how many of its frames read, whether its score is under what *confirmed* needs or another reading fits nearly as well, and what makes it sure (a longer or more varied recording, or the bus given by hand with *Add a bus*).

A bus whose other side does not answer says so on its chip: *no answer from 0x48* for an I2C address that never acknowledged (from four such addresses on it is taken for a scan of the bus, and nothing is said), *nobody acknowledges* for a CAN bus where no frame has an ACK. Look at the other device's power, its wires, and its address or bit rate. A CAN frame that an error flag cut short is shown in red, `0x2a4 ERROR`. One now and then is sent again and does no harm; if they go on, look at the bus's end resistors, its wires and the nodes' bit rates.

A click on a bus takes the waveform and the results list there, chooses its row of *Bus settings* below, and shows the bus and what can be done with it at the table's right.

### 6.2 Reading what it carries

- **Results read** (the first tab of the lists below): what was decoded (frames, bytes, characters) in time order. Choosing a row moves the waveform there. **The other way round, pressing what was read on the waveform (a character, a byte, a word, a transaction) brings this tab to the front with that bus and that kind of item, its row chosen.** A filter that hides the row is let go. Lists folded away stay folded and have the row when opened. What it shows can also be chosen above the table, from the left: press a bus's chip, then one of the layers' buttons at its right (*transactions*, *words*, …; the number is its rows; in the order of the waveform's rows, a UART of text's *text lines*, *characters*, *bytes*: the waveform's row "UART" is its text lines zoomed out and its characters zoomed in), then *Table | Text* at their right for how it is read. *Table* has a row for each thing read (time, value, what it is); *Text* runs the same bus's bytes together as a terminal shows them (hex or ASCII, a filter, following the end, copy: a UART's log, say). For a reading with no bytes (a PWM) *Text* cannot be pressed and says why. When there are candidate buses, a switch between *Confirmed* and *Candidates* is at the left. Chips that find no room go under *N more*: pressed, it lists every bus, narrowed by a name typed. A chip of the line of results chooses the same bus here. The row chosen is shown on the waveform as a band over its time and a frame. Above the table, *Values in* is how values and bytes are written (hex, decimal, binary, ASCII), *Columns shown* the columns, and *Copy* takes the rows as shown, a tab between the cells (they paste into a spreadsheet).
- **Waveform**: under each bus's data line, what was decoded, what it carries first (I2C's transactions, a UART's text lines and bytes) and how it was framed below (START/STOP, each data line's words, frames; *Layers shown of each bus* sets how many). An I2C bus has one row: a box for each word once zoomed in (`W 0x50`, `0x1f`, `NAK` after one not acknowledged) with the marks S, Sr and P, a box for each transaction zoomed out, and `×N` further out. An SPI bus has a row for each data line, right under that line ("SPI MOSI" under MOSI, "SPI MISO" under MISO): a box for each word zoomed in, what the line carried in each transfer zoomed out. A UART of text has the row "UART", its characters zoomed in and its text lines zoomed out, and the row "bytes" in hex. A row not wanted can be hidden: the eye that shows on its name under the pointer, *Hide this row of the bus* of the menu a right click on the row opens, or the ticks of *Rows on the waveform* in the bus's details (a UART as its text alone, say). The name of the bus's first row then has `+N`; a press brings them back. The same kind of bus has them hidden on the next capture too. An event at an instant (I2C's START, repeated START, STOP) is a pin-shaped mark of the same width at every zoom, its name beside it where there is room; marks too close to tell apart become one block with their count. Zoomed in, the bits read are written on the data line, `0` or `1`, each where it was read, whatever the bus (I2C and SPI: at the clock's edge; a UART, CAN, LEDs: in the middle of each bit). On a UART and a CAN, which have no clock line, thin dashes between the digits show where each bit really begins by the sender's clock, on the digital line and on the voltage it was made of: an edge that comes late (a weak pull-up) is off its dash. A dimmer letter is no data: a UART's start bit (`S`) and stop bit (`P`), a CAN's stuffed bits. A clocked bus also has a small arrow on its clock's line at every edge a bit was read on (up: read on the rising edge; down: on the falling one). The pointer on a digit or an arrow says which bit it is. They are not drawn at a zoom where a bit is too narrow; the *View* tab's *More ▾* → *Hide the bits on the waveform* turns them off. A channel's name says what the analysis read on it (`SCLK (SPI CLK)`; `SCL (I2C)` where the name already says the role; `?` after a reading only likely). Hold the pointer over a channel's name for what is known of it (its bus, role and speed - a UART's baud, an SPI clock's or an I2C SCL's rate -, its changes), over a layer's name for what its items are, over an item for its times; the time under the pointer is written in the ruler. The wheel zooms, a drag moves it, the F key shows all.
- **Worth a look**: what the analysis found by itself: a held clock (clock stretch), an address nobody answers, a line that stays low, a clock that stopped part way, a thin pulse, an edge that bounced, a speed a little off a usual one, a broken frame, an LED that passed on another colour than it was sent; of a voltage also a high or a low that does not get there, an I2C line that rises too slowly, ringing. Each is framed on **the very channel, for just that time**, with its name and length beside it (`Clock stretch 608 µs`); of a digital line made of a voltage, the voltage's row is in the frame too. Zoomed out until frames would touch, they become one with their count (`Thin pulse ×11`). Red is something that did not work, orange something with little room to spare, blue something good to know. The line of results names them for each bus; a press opens the list *worth a look* among the results read and moves the waveform there. The list can be filtered, searched and copied as any other. *View* tab's *More ▾* → *Hide what was found* turns the frames off (the list stays). They are not the markers you place: they are not saved in the recording, and each analysis makes them anew. To keep one, choose it in the list and press *Make it a marker* in the details.
- **The strip above the ruler** is the whole recording: the taller and brighter a place, the more the lines change there (a line that never changes adds nothing, so quiet stretches are empty). The frame is what the waveform shows now: drag it to move, or click a place to go there. A right click on the waveform opens its menu; *Cursor A here*, *Add a marker* and the like go where the right click was.
- **What is chosen**: a bus, at the right of *Bus settings* below: its channels, its speed, how sure the reading is and why, the buttons that change how it is read. A channel: press the name on its lane's label, and the card of its settings (name, colour, role, trigger and the rest) opens there. A result row, a marker or a range: at the right of the lists below, where the pulse under the pointer and what lies between the cursors are measured too.
- **Measure, find, mark** (the ribbon's *Measure* tab): measure time (the table of pulse widths and periods, every period of a line, the delay between lines), find (words in what was read, errors, edges, short pulses, a pattern over several channels, going to a marker), mark (place a marker, the markers' table), the analog tools. Comparing with another recording is under *More ▾*. Their tables and pictures open among the lists below.

A bus whose two ends must be set to one speed has it beside its name: `UART 115200`, `CAN 500k` (`CAN 500k/2M` with CAN FD's faster data); an I2S bus has its sample rate, `I2S 48k`, and its format where it is another than I2S's own (`I2S 48k left-justified`, `I2S 48k TDM8`), as a UART has its characters' where they are not 8N1 (`UART 9600 7E1`: 7 bits, even parity). It is the speed measured on the line; a UART's that is off a usual one says so, `108300 (115200 −6 %)`: its sender's clock is probably not what it should be. An SPI's or an I2C's clock is on the bus's line of results and in the tip: its own line tells the other end.

A channel keeps the name it was captured by, with the role found beside it: `D3 (SPI CLK)`. A line that is in no bus says what it does there, where that can be told: `D5 (servo)`, `D6 (echo)`, `D7 (button)`, `D8 (PWM)`. To change the name itself, choose a bus and press *Name the channels so* for the names of its roles (`SCL`, `SDA`, ...), or type one on the card that the name on its lane's label opens, or in *Channel settings* below.

### 6.3 When it does not read well

WireSkein does not fill in with a guess: the line of results (in a colour that stands out only when there is a problem) and *See every result…* on the *Analysis* tab say what it could not read, and why; the lane's label of that line says it too, in words ("rate too low?", "noise", "stopped").

- **No line moves**: what each line stays at is listed (`SDA: stays low`). A line that rests high (I2C, UART) and stays low has no pull-up, supply or ground, or a wire is off. If all of them are at the level they rest at, nothing was sent meanwhile: use a trigger, or capture longer.
- **The other line of a bus is missing**: what each line in no bus did is listed under the buses found (`RX: stays high`, `INT: 2 changes`). A UART's RX that stays high means that nothing was answered.
- **Only some lines of a bus were captured**: without its clock, a data line of an SPI or an I2S looks much like a UART, and may be read as one (likely or ambiguous, not confirmed). Capture the clock with it, and the chip select where there is one. An I2S whose clocks run with no data is told as that (`an I2S's clocks, 48 kHz with 32 bits a slot, and no data`): start the microphone or the player, or capture its data line.
- **The rate fell short**: it gives the rate needed. *Capture again at this rate* puts that rate in the capture's settings.
- **Much noise**: it names the channels with many glitches or much ringing. Shorten the wires, run GND close by.
- **Data lost**: a capture that lost data on the way is a failure; what came is kept. Take fewer channels or a lower rate, or lighten the PC's load, and capture again.
- **Read as another protocol**: choose the bus; *Not this bus* analyzes again without that reading. *Correct it…* lets you give the protocol, channels and baud rate by hand. *One bus* makes its channels one bus. What you give stays in the recording, and *Use for the next capture* puts it in the capture's *Buses to look for*.

### 6.4 Saving

*Save* (Ctrl+S) saves it as `.wireskein`. A capture kept in memory is named after its device and its number in the app (`demo-buses-1.wireskein`), and asks where on its first save. The name offered is one no file has yet. Closing an unsaved recording asks whether to save it. Markers, notes, analysis hints and the channel layout go in the recording's file, so whoever opens it sees it the same way. A sigrok `.sr`, a VCD or a CSV cannot hold these: saving makes a `.wireskein` of the recording with them (in the desktop app offered beside it, under its name), which is the recording open from then on; the file you opened stays as it is.

### 6.5 Tidying a long recording

A long capture taken without a trigger has long quiet stretches around what you want to see. For each thing you may want, the shortest way is below. None of them changes the original file.

- **A. Tidy away the quiet before and after.** When the quiet before and after is half of the recording or more, the line of results offers *Narrow to the active part*. Press it: the waveform, the overview, the lists and the analysis are of the active part only, and the same line says "Showing 12.3 s – 12.9 s of 40 s". *Show the whole recording* (`Alt+Shift+R`) brings everything back at any time. To choose the range yourself, drag over the waveform with Shift held, then `Alt+R` (the *View* tab → *Range* → *Narrow*). With no range selected it narrows to what the view shows. Times stay as they are; to have the range start at 0, choose *Start of the range* under the *View* tab's *More ▾* → *Time from*. *Save* (Ctrl+S) puts the range into the recording, which then opens narrowed the next time (all of the recording is still there).
- **B. Mark a place to come back to.** `M` over the waveform puts a marker. `[` and `]` go to the marker before and after. The *Markers* table among the lists below takes a name and a note, and a press on a row goes there. A marker runs through every row at first; choose a channel at *On* in its details, and it is a frame around that channel's row alone. When the marks are in the way, `Alt+H` hides them all, or a row hides its own (nothing is removed; the line of results says how many are hidden).
- **C. Measure or analyze one stretch only.** Select a range, then *Read the selection only* in the *Analysis* tab. The line of results says "Analyzed 12.3 s – 12.5 s only", and *Read all of it* (*Analyze all* on the line of results) goes back. With a span marker, *Analyze* in its row of the markers' table does the same. Set a measuring tool's scope to *Selection*.
- **D. Hand over or keep only what matters.** Select a range, then the *View* tab's *Range* → *More ▾* → *Save as…*: a `.wireskein` of that range alone. The recording open does not change.
- **E. Look into a part beside the original.** Select a range, then *Range* → *More ▾* → *Open in a new tab*: a recording of that range alone opens in the next tab, and the original's tab stays.
- **F. Throw away what is not needed.** Select a range, then *Range* → *More ▾* → *Keep only the selection* (the menu also has *Delete before*, *Delete after* and *Keep only what the view shows*). The recording open becomes that range. `Ctrl+Z` brings it back. The original file does not change, and a save asks where.
- **G. Split a long recording into its scenes.** Put a marker where each scene starts (span markers too), then *Save a file per marker…* in the markers' table and choose a folder: a file per marker (named after the marker; a point marker reaches to the next marker; where a file of that name is already there, nothing is written and it says so). In the web app each is a download, in place of a folder.

The selection and the markers turn into each other: `Alt+M` with a range selected makes a span marker; *Select* in the markers' table selects that marker's range (choose the first, then *Select* on a second with Shift: the stretch between the two). While you drag a range, its ends snap to a marker nearby.

## 7. Next steps

- **What a fault looks like**: recordings of I2C, UART and SPI, working and with one thing wrong each (a weak pull-up, spikes, the wrong speed or mode), with what to look at; each opens in the browser. → [Sample waveforms, explained](https://open-embedded-probe.github.io/wireskein-samples/)
- **The command line and CI**: `wireskein-rs capture` and `wireskein-rs analyze` run the same capture and analysis automatically, and a preset made in the app works there as it is (export it from *Presets*, then `wireskein-rs capture --preset FILE -o OUT.wireskein`: the buses given and the pass conditions too, exit 1 when they fail). In a test, only the captures of an NG need be kept. → [Advanced guide](guide-advanced.md)
- **Having an AI agent use it**: through the MCP server (`wireskein mcp`) or the desktop app's local API, an AI agent captures, analyzes and checks. → [WireSkein for AI agents](ai-guide.md)
- **Pass or fail in tests**: write what the wire should show (a 1 kHz square wave, an I2C write to 0x42) and check the recording against it. → [Testing with captures](capture-test-guide.md)
- **A protocol of your own**: add your own frames on UART and the like with a definition file. → [Protocols of your own](protocols.md)
