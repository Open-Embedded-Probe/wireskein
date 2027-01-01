# Using the app

[日本語](app.ja.md)

What is on WireSkein's screen, and what can be done with each part. The desktop app (`wireskein-gui`) and the [web app](https://open-embedded-probe.github.io/wireskein/) have the same screen; where they differ, it is said on the spot.

For a first time, read [Your first logic analyzer](tutorial.md) before this. This page is for looking things up.

| What you want | Section |
| --- | --- |
| Install the app, find its settings | [§1](#1-installing-the-app) |
| Know what is where on the screen | [§2](#2-the-screen) |
| Set up a capture | [§3](#3-capturing) |
| Open a recording you have | [§4](#4-opening-a-recording) |
| Know what the results, the marks on the waveform and the frames mean | [§5](#5-reading-the-results) |
| Save | [§6](#6-saving) |
| Keep only what matters of a long recording | [§7](#7-tidying-a-long-recording) |

Every action is in the command palette (Ctrl+Shift+P) by name. The pointer held on a control says in one sentence what a press does. A control that cannot be used now says why.

## 1. Installing the app

From a GitHub release, choose what suits you.

- **An installer** (named `wireskein-VERSION-TARGET` and the extension)
  - A setup (`.msi`) on Windows, a disk image (`.dmg`) on macOS, a package (`.deb`) or an AppImage on Linux.
  - Double-clicking a `.wireskein` file then opens it in WireSkein. With the app already open, it opens in a tab of that app rather than in a new window.
  - `.sr` and `.vcd` files keep opening with the program they opened with (PulseView, GTKWave, ...). WireSkein is offered under *Open with*, where you can also make it the one they always open with.
  - An AppImage is a single file with nothing to install. Its file types are left to a desktop integration tool such as AppImageLauncher (they are inside it).
- **The portable app** (`wireskein-VERSION-TARGET-portable`: .zip on Windows, .tar.gz on Linux and macOS)
  - Unpack it and start `wireskein-gui` in it.
  - Its settings stay in the `wireskein-config` folder beside it, so it can live on a USB stick. It writes nothing to the PC.

From a terminal, `wireskein-gui FILE` opens a recording, as `wireskein-rs gui FILE` does. `wireskein-gui --where` tells where the settings are.

Both hold the command line, `wireskein-rs`. The `.deb` puts it in `/usr/bin`, the portable app has it beside the app. From the Windows and macOS installers it is in the app's folder, not added to PATH. With Python, `pip install wireskein` gives the `wireskein` command line and a web app to look at recordings in the browser (`wireskein gui`).

### With nothing installed: the web app

The [web app](https://open-embedded-probe.github.io/wireskein/) only has to be opened in a browser.

- **What it does**: opens recordings, and captures from the demo device. In Chrome or Edge on a computer it also captures from an OEP probe plugged in over USB. Other devices need the desktop app.
- **An OEP probe**: press *Add a USB probe…* beside the device list and choose the probe in the browser's list. This is needed once; after that it is in the device list whenever it is plugged in.
- **Saving**: in Chrome and Edge a save (Ctrl+S) goes back to the file you opened, as in the desktop app. In other browsers it is a download.

## 2. The screen

Each thing on the screen has one place: a ribbon above, the waveform in the middle, lists below, no panes at the sides.

### 2.1 The top line and the ribbon

- **The top line**, from the left: *Menu* (File, Edit, View and the others), the recordings' tabs, the capture's summary (device, lines, how, trigger; a press opens the *Capture* tab), the green *● Capture*, *Settings*. Whatever tab is shown, capture again from here.
- **The ribbon**: the tabs *Capture*, *Analysis*, *Measure*, *View* and the band under them. A tab is named for what you want to do. A band is groups with a caption, left to right in the order of the work.
- **Opening and folding the band**: it is folded at first. Press a tab to open it; left open, it is open the next time too. *Fold the band*, or another press on the name of the tab shown, folds it.
- ***More ▾***: the band holds what is used often. The rest is under *More ▾* at its right end.
- **How to use it, and where to tell of a problem**: *Help* in *Menu* opens this guide, the first steps with a logic analyzer and the samples in the browser. *Report a problem* opens the page a report is written on. The same links and the app's version are in *About this app*.
- **In a narrow window** a group that does not fit becomes a button of its caption and its value now, and opens when pressed. Those that still find no room go into *More ▾*.

### 2.2 The line of results

At the right of the ribbon's tabs (in a narrow window just above the waveform).

- It has the headline ("2 buses read"), the problems (only when there are any), *Add a bus*, *Analyze again*, and the recording's length, rate and channels.
- While it captures: the time run, the rate, what was taken, the backlog and *■ Stop*.
- The buses found are the chips of *Results read* below. While the lists below are folded, they are on this line.

### 2.3 The waveform and its labels

A lane's label, at the left of the waveform, is the way into its channel.

| On the label | What it is for |
| --- | --- |
| The dots left of the name | Drag them to reorder |
| The name | A press chooses the channel and opens the card of its settings (§2.5). The "⋯" beside it shows that it can be pressed |
| The role found | What the analysis read on it (§5.6) |
| ↑ ↓ H L | The line's trigger, where one is set. On a line with none, the place to press shows under the pointer. Only when the device open has that line |
| A warning | Only when there is one, in words ("rate too low?", "noise", "stopped") |
| The eye at the right end | A press hides the lane: it becomes a thin lane of its name. The closed eye brings it back |

- **With very many channels**, the *View* tab's *Lanes* → *Leave hidden lanes out* takes the thin lanes away too. The line of results then says how many are left out.
- **When there are more lanes than fit**, "▲ N more" and "▼ N more" above the labels, beside the ruler, say so. A press scrolls. A thin bar at the right shows where you are.
- **The strip above the ruler** is the whole recording: the taller and brighter a place, the more the lines change there. Quiet stretches are empty. The frame is what the waveform shows now: drag it to move, or click a place to go there.
- **Moving about**: the wheel zooms, a drag moves, the F key shows all. The time under the pointer is written in the ruler.
- **A right click** opens the waveform's menu. *Cursor A here*, *Add a marker* and the like go where the right click was.

### 2.4 The lists below

- **Results read**: where what the analysis read is read, as a table or as text (§5.2).
- **Channel settings**: every channel's every field. Tick several rows and the row at the top changes them all. The lines are there before anything is captured: their names and the trigger can be set ahead.
- **Bus settings**: the buses found and those hinted (protocol, the lines by role, speed, counts, how sure, its settings, tools).
- **The tools opened**: a table of measurements, the markers' table, and so on.

What a result row, a marker or a range chosen is, and what can be done with it, stands at the table's right. *Details of what is chosen*, at the right of the tabs' row, shows and hides it. The edge drags to size the lists; *Fold* folds them. A tab with nothing in it says in one line what it is for.

At the foot of the window are the device open, how far the analysis is (a click lists the background work), and the time at the pointer.

### 2.5 A channel's card

A press on the name on a lane's label opens the card of that channel's settings: name, colour, shown, height, group and order, the role and its correction, used in the capture, threshold, trigger, short pulses hidden, analog, measuring this channel.

- **Several at once**: Ctrl and a press adds one more channel (again: lets it go). Shift and a press takes all from the one chosen last to this one. The card then says "N channels" and a change goes to all of them. A field whose values differ says "(differ)".
- **The channel before or after**: ◀ ▶ in the card's head.
- **Closing it**: Escape, ×, or a press outside.
- **As a table**: *All the channels in a table…* at its foot opens *Channel settings* below, which changes the same settings.

On a phone's width the card is a sheet from below.

### 2.6 The arrangement

The sizes are kept for the next time. The arrangement is fixed. To move the panels freely, turn off the *View* tab's *More ▾* → *Arrangement* → *Fixed arrangement*. *Back to the first arrangement* brings it back.

## 3. Capturing

### 3.1 The start screen

With nothing open, the capture's setup is in the middle, in the order of the work.

- **① Device**: the devices connected. A press on a row chooses it: the circle before it is filled, and it says "in use". One just plugged in shows within a few seconds; *List again* looks at once. The device used last time, if connected, is chosen already.
- **② Lines used**, **③ Rate and length**, **④ Trigger**: these can be set once a device is chosen.
- **● Capture** (F5): when it cannot be pressed, it says why under it ("Choose a device", and so on).

Beside them (under them in a narrow window) are *Open a file* (Ctrl+O), *Try the demo*, the files opened lately, and the presets kept (a press puts that preset's settings in place).

The same settings are on the *Capture* tab's band, left to right: device → lines used → rate and length → trigger → capture. Changed in either place, they are one.

*All settings…* beside *● Capture* opens every setting of the capture (each line's name, hints of buses, pass conditions, a rate and a length by hand, a software trigger, the threshold, where to save, presets).

### 3.2 Device, lines, rate and length, trigger

The **device** list gives each one's channels and highest rate. A device whose listing does not tell them, as an OEP probe, gives them from the first time it is opened.

The **lines used** are chosen in the grid that the group's button (`D0–D7 8 / 16`) opens. *All*, *First 8* and *None* take many at once. The first 8 are taken to begin with. Above the grid are how many are taken and the fastest rate for that many: some devices are faster with fewer.

The **rate and length** the app chooses from the device and the channels taken. The list the field opens says for each way, in numbers, what it comes to on your device. Under the choices is why the rate is what it is.

| Choice | How it captures |
| --- | --- |
| **automatic** | A rate with room to spare; more below |
| **Fine** | The fastest the device gives. Its own memory then lasts a shorter time; a device that sends as it takes may lose data |
| **Longer** | About a tenth of the rate, for a longer time. A smaller recording, where it goes until stopped |
| **Set by hand…** | The mode, the rate and the length are yours. The rate is used as you set it, and you are told when the device has no room at it. The length is in seconds or samples; 0 in *Stream* is until stopped |

What *automatic* does depends on the kind of device.

- **One that sends its samples over USB as it takes them** (an FX2, an OEP probe that streams) loses data more easily the nearer it is to its fastest. It takes at most half of the fastest these channels allow, and goes on **until you stop it**. An FX2 with 8 channels: 12 MS/s; with `D8` or above taken: 6 MS/s. Only through sigrok-cli on Windows it does not go on: one capture of a set length.
- **One that keeps them in its own memory** takes once, until its memory is full (10 seconds at most).
- After a capture that lost data, the rate stays under the one it was lost at.

The **trigger** starts the capture at a given change. *At once* (none) is what it is at first.

- Opened, the field lists every line taken with the conditions the device can wait for: ↑ rising edge, ↓ falling edge, H while high, L while low. With one, it is taken once, from that change. Pressed again, it is off.
- The mark on a lane's label, the channel's card and the *Trigger* column of *Channel settings* change the same setting.
- A device has one trigger: put on another line, it leaves the first.

*More settings* holds what else the device lets you set: the threshold, where to save, and so on.

With a problem in the settings (two channels of one name, a value the device does not have, and so on) *● Capture* cannot be pressed and says why at the button. In *All settings…* the field shows ▲ and why too.

### 3.3 Hints of buses, names, pass conditions

None of these is needed to capture. *More ▾* → *Bus hints, names, pass conditions…* opens them.

- **Buses to look for**: *+ Add* a protocol (UART, I2C, SPI, ...), its speed if you know it, and its channels. The analysis takes them as hints, and the rate follows them (10 samples in the shortest time looked at). A bus left under half of that, 5 samples, says why. The buses given go into the recording as analysis hints.
- **Channel names**: to record `SCL` in place of `D1`. *Name by role* names the lines of the buses given.
- **Pass conditions**: tick *Everything to measure is found*, *No decoding errors*, *No data lost*, and every capture is passed or failed.

What is given is said while it is folded ("UART, I2C given · 2 conditions"), and *Clear what is given* lets it all go.

Settings you use often can be kept as a named preset (*Presets*), the buses and the pass conditions with them. Exported to a file, a preset works on the command line too (`wireskein-rs capture --preset FILE -o OUT.wireskein`, exit 1 when it fails).

#### Another device at the same time

Two devices or more can be captured together, for example to see a board's current beside its buses (in the desktop app only).

1. Choose the device to take along, set it up, and keep it under a name in *Presets*.
2. Choose the device you mainly look at, set it up, and give a `.wireskein` file in *Write to* (*All settings…*, *More settings*). Each capture is a file of its own: when the name is taken, the next is `run-2.wireskein`, `run-3.wireskein`, and so on.
3. Below it, in *At the same time*, tick the preset of step 1, and capture.

Each device gets a file of its own: with `run.wireskein`, a PPK2's is `run.ppk2.wireskein` beside it. At the end the main device's recording opens, and under it, on the same time axis, every recording captured with it, however many. Each has a band with its name (its header), and zooming and the cursors work across all of them.

- **To put one right**: the computer's clock has lined them up, which may be off by a few milliseconds to some tens of them. Drag the header of the one that is off to the left or right, by a peak both have for example. Each moves on its own. Ctrl+S keeps the place in that recording's file (in the web app, where the file cannot be written, a file with the new place in it is downloaded).
- **To open them later**: open the main device's file (`run.wireskein`), and the others beside it come with it. Leave the files in the same folder. Where they were renamed or moved apart, and in the web app, choose them all at once or drop them together: the alignment kept in the files tells that they were captured together.
- **To put one away**: *Stop showing it*, under its name in the *Results* panel. Its file stays.

No differences are looked for, since each device took lines of its own. To compare two recordings of the same signals, see §5.8.

A preset that streams with no length given ends when the main device does. If one of the devices does not open, none is captured. If one fails on the way, the others' recordings are kept.

### 3.4 From the start of a capture to its end

*● Capture* (F5) turns to *■ Stop* at once.

- **Until the first samples come**, the middle of the waveform says "Capturing from …".
- **While it runs**, the waveform scrolls by, and the line of results shows the time run, the rate, what was received and the data waiting to be written.
- **How it ends**: where it goes until stopped, *■ Stop* (Shift+F5) ends it. Where it has a length, it ends there. It can be stopped sooner, and what was taken is the recording.
- **Left running**, it ends by itself before the disk has less than 1 GB free or the recording takes half of the memory that was free. What was taken is kept, and the line of results and *See every result…* on the *Analysis* tab say why. Where a length was set and is not reached, it counts as incomplete.
- **After it**, the recording opens and the analysis starts by itself. The line of results says "Analyzing…" with a moving mark until the buses are found.

A capture started while a recording is open is taken in a new tab: the recording before stays in its tab. A tab whose capture is not saved has a mark, and closing it asks whether to save. Starting a capture never asks.

Ctrl+F5 puts the settings back to those of the last capture and captures.

## 4. Opening a recording

Choose it with *Open a file* (Ctrl+O) on the start screen, drop the file on the window, or double-click it.

| What opens | Extension |
| --- | --- |
| WireSkein's recordings | `.wireskein` |
| sigrok's recordings | `.sr` |
| VCD | `.vcd` |
| CSV: WireSkein's, other analyzers', and what an oscilloscope saves | `.csv` |
| Tektronix's and LeCroy's oscilloscopes | `.isf`, `.trc` |
| Keysight's, RIGOL's and Siglent's oscilloscopes, Logic 2's binary export | `.bin` |
| A folder | A test run (with its `run.json`) is verified as it opens; else the recordings in it open |

- An oscilloscope's voltages are read as digital lines by themselves.
- Several files dropped or chosen at once open each in a tab of its own, except those of one shot saved a file a channel (`F0001CH1.CSV` and `F0001CH2.CSV`, `digital_0.bin` and `digital_1.bin`). Those open as one recording, so a bus on two of them is read. Recordings captured at the same time (§3.3), opened together, are in one tab too.
- A file that does not open is named with why.
- A large file is read in the background: the bottom of the window says so, you can go on working in the other tabs, and it opens in a tab of its own once it is read. `×` stops it. Reading a file again and opening one to compare with work the same way. A long capture is written in the background in the same way when you first save it.

A recording opened is analyzed by itself, as a capture is.

## 5. Reading the results

### 5.1 Every result

*See every result…* on the *Analysis* tab opens what was found, top to bottom.

- **A line first**: what to look at before anything else ("4 buses read", "Only D7 is not certain", "Data was lost").
- **Verdict**: only where something judges the recording (pass conditions, a test run): passed or failed, and which condition failed. With no conditions yet, *Set conditions* at the end leads to them.
- **Buses found**: each bus's protocol, channels and speed, how much was read (how sure it is, when it is not certain), its errors and what could not be read.
- **Reading quality**: the buses read short of the rate, with the rate to use; channels with much noise (glitches, ringing); channels that stopped.
- **Recording**: its length, rate and channels; data lost, where and how much, if any.

A click on a bus takes the waveform and the results list there and chooses its row of *Bus settings*. At that table's right are the bus and what can be done with it: its channels, its speed, how sure the reading is and why, the buttons that change how it is read.

**How sure** a bus is shows as *confirmed*, *likely* or *ambiguous* ([what they mean](tutorial.md#62-how-sure-it-is)). A bus that is not *confirmed* says why where you look at it. Hold the pointer over its chip in *Results read* (or over its layer's name beside the waveform), or choose it and read the details:

- how many of its frames read
- whether its score is under what *confirmed* needs, or another reading fits nearly as well
- what makes it sure (a longer or more varied recording, or the bus given by hand with *Add a bus*)

***Add a bus*** (Ctrl+D) takes a protocol, a channel for each role and settings such as the speed. The bus is read as given, and the other lines are still analyzed automatically. The buses added are listed under *Buses added by hand* in the same form, where × removes one; *Analyze again* removes them all and analyzes every line.

### 5.2 The list of results read

What was decoded (frames, bytes, characters), in time order. Choosing a row moves the waveform there, and shows it as a band over its time and a frame.

**The other way round, pressing what was read on the waveform (a character, a byte, a word, a transaction) brings this tab to the front with its row chosen.** A filter that hides the row is let go. Lists folded away stay folded and have the row when opened.

What it shows is chosen above the table, from the left.

1. **The buses' chips.** Those that find no room go under *N more*: pressed, it lists every bus, narrowed by a name typed. When there are candidate buses, a switch between *Confirmed* and *Candidates* is at the left.
2. **The layers' buttons**: *transactions*, *words* and so on. The number is its rows, and the order is that of the waveform's rows. A UART of text has *text lines*, *characters*, *bytes*.
3. ***Table | Text***: *Table* has a row for each thing read (time, value, what it is). *Text* runs the same bus's bytes together as a terminal shows them (hex or ASCII, a filter, following the end, copy): for a UART's log, say. A reading with no bytes (a PWM) has no *Text*.

Above the table, *Values in* is how values and bytes are written (hex, decimal, binary, ASCII), *Columns shown* the columns, and *Copy* takes the rows as shown, a tab between the cells. They paste into a spreadsheet.

### 5.3 What is read, on the waveform

Under each bus's data line is what was decoded: what it carries first, and how it was framed below (START/STOP, each data line's words, frames). *Layers shown of each bus* sets how many.

| Bus | Zoomed in | Zoomed out |
| --- | --- | --- |
| I2C (one row) | A box for each word (`W 0x50`, `0x1f`, `NAK` after one not acknowledged) with the marks S, Sr and P | A box for each transaction, and `×N` further out |
| SPI ("SPI MOSI" under MOSI, "SPI MISO" under MISO) | A box for each word | What the line carried in each transfer |
| A UART of text (two rows: "UART", and "bytes" in hex) | Its characters | Its text lines |

- **Hiding a row**: use the eye that shows on its name under the pointer, *Hide this row of the bus* of the menu a right click on the row opens, or the ticks of *Rows on the waveform* in the bus's details. The name of the bus's first row then has `+N`; a press brings them back. The same kind of bus has them hidden on the next capture too.
- **An event at an instant** (I2C's START, repeated START, STOP) is a pin-shaped mark of the same width at every zoom, its name beside it where there is room. Marks too close to tell apart become one block with their count.

**The bits**: zoomed in, the bits read are written on the data line, `0` or `1`.

- Each stands where it was read: at the clock's edge on I2C and SPI, in the middle of each bit on a UART, CAN and LEDs.
- A clocked bus also has a small arrow on its clock's line at every edge a bit was read on (up: read on the rising edge; down: on the falling one).
- On a UART and a CAN, thin dashes between the digits show where each bit really begins by the sender's clock. They are on the voltage the line was made of as well: an edge that comes late (a weak pull-up) is off its dash.
- A dimmer letter is no data: a UART's start bit (`S`) and stop bit (`P`), a CAN's stuffed bits.
- The pointer on a digit or an arrow says which bit it is.
- They are not drawn at a zoom where a bit is too narrow. The *View* tab's *More ▾* → *Hide the bits on the waveform* turns them off.

### 5.4 Lines taken as voltages

A line taken as a voltage gets a digital line right under it (*└ digital*) by itself when it is a digital signal, and is analyzed like any other. The threshold is drawn as dashes on the analog lane.

To change the threshold, press the analog line's name and type it in *Digital at* on the card (`1.65`, or `1.4..1.9`). Empty, the digital line goes. *Digital: find the threshold* puts it back.

### 5.5 Worth a look

What the analysis found by itself.

- **What it finds**: a held clock (clock stretch), an address nobody answers, a line that stays low, a clock that stopped part way, a thin pulse, an edge that bounced, a speed a little off a usual one, a broken frame, an LED that passed on another colour than it was sent. Of a voltage, also a high or a low that does not get there, an I2C line that rises too slowly, ringing.
- **The frame**: each is framed on **the very channel, for just that time**, with its name and length beside it (`Clock stretch 608 µs`). Of a digital line made of a voltage, the voltage's row is in the frame too. Zoomed out until frames would touch, they become one with their count (`Thin pulse ×11`).
- **The colour**: red is something that did not work, orange something with little room to spare, blue something good to know.
- **The list**: the line of results names them for each bus. A press opens the list *worth a look* among the results read and moves the waveform there.
- **Turning them off**: the *View* tab's *More ▾* → *Hide what was found* (the list stays).

They are not the markers you place: they are not saved in the recording, and each analysis makes them anew. To keep one, choose it in the list and press *Make it a marker* in the details.

### 5.6 The role and the speed beside a name

A channel keeps the name it was captured by, with the role found beside it.

| What it shows | For example |
| --- | --- |
| Its role in a bus | `D3 (SPI CLK)`; `SCL (I2C)` where the name already says the role; `?` after a reading only likely |
| What a line in no bus does | `D5 (servo)`, `D6 (echo)`, `D7 (button)`, `D8 (PWM)` |

To change the name itself, choose a bus and press *Name the channels so* for the names of its roles (`SCL`, `SDA`, ...), or type one on the card or in *Channel settings*.

A bus whose two ends must be set to one speed has the speed measured on the line beside its name.

| Bus | For example |
| --- | --- |
| UART | `UART 115200`, and its characters' format where it is not 8N1 (`UART 9600 7E1`: 7 bits, even parity) |
| CAN | `CAN 500k`, and `CAN 500k/2M` with CAN FD's faster data |
| I2S | Its sample rate, `I2S 48k`, and its format where it is another than I2S's own (`I2S 48k left-justified`, `I2S 48k TDM8`) |

A UART's speed that is a little off a usual one says so, `108300 (115200 −6 %)`: its sender's clock is probably not what it should be. An SPI's or an I2C's clock is on the bus's line of results and in the tip over a channel's name: its own line tells the other end, so there is nothing to set.

Hold the pointer over a channel's name for its bus, role, speed and changes, over a layer's name for what its items are, over an item for its times.

### 5.7 Measure, find, mark

These are on the ribbon's *Measure* tab. Their tables and pictures open among the lists below. The pulse under the pointer and what lies between the cursors are measured at the right of the lists below too.

| Button | What it does |
| --- | --- |
| *Pulse width and period* | A table with a row a line. A digital line has its edges, frequency, period, duty, high width and low width. An analog line has its min, max, mean, RMS and peak-to-peak, and its rise and fall times (10-90 % of its amplitude to begin with). Press a line's name there to go to its values in full (min, mean, max and σ). *Over* chooses the view, the selection or the whole part |
| *Every period* | The cycles of one line, a row each. Press a row to see that cycle with the cursors at its ends. The jitter (σ and peak-to-peak) and a histogram of the periods or widths are there too, and the outliers can be gone through |
| *Delay between lines* | The time from an edge of one line to the next edge of another, as a table with statistics and a histogram |
| *Find a value…* | Finds values and words that were read, errors, edges and short pulses |
| *Find a pattern* | Finds high, low and edges line by line, and the width of a pulse. `F4` and `Shift+F4` go to the hit after and before. *Then another pattern* chains them ("after this one, that one within this time"), and a bus's value can be a condition (`0x50`, `!=5`, `0x10..0x1f`) |
| *Place a marker*, *Markers' table* | Marks, and the list of them (§7 B) |
| *See the spectrum*, *See as XY*, *See with persistence* | Tools for analog lines |

- **Pass and fail**: *Quantities and limits…* in *Pulse width and period* chooses what is shown and takes a lower and an upper limit in its unit (`20us`, `45 %`, `50 kHz`, `3.3 V`). A row then shows ✓ or × and how many were outside, and `Alt+L` / `Alt+Shift+L` go through them. The limits are saved in the recording. *Delay between lines* takes limits too, which makes it a check of setup and hold times.
- **Bands over the waveform**: what is outside a limit, a pattern's hits and the delays out of line are bands under the ruler. Press one to see its place. Which are shown is chosen under the *View* tab's *More ▾*.
- **Saving a table**: every table can be saved as CSV or JSON.
- **Typing what to see**: `Ctrl+G` takes a span such as `1ms..2ms`, `1ms+500us` or `10us`.

### 5.8 Comparing with another recording

*With another recording…* under the *Measure* tab's *More ▾* opens a second recording. Its lines are drawn under the ones already open, on the same time axis.

- **Alignment**: where both recordings have something to go by (the probe's clock, the wall clock), they are aligned by it. Otherwise align them by a marker in each, or by a time typed. To do it by eye, drag the band with the second one's name left or right on the waveform; the buttons in the panel move it a little at a time.
- **Keeping it**: *Keep in its file* writes the alignment into the second recording's own file. Opened together again, the two are aligned the same way. No sample is changed.
- **Differences**: lines of the same name are compared, and where one is high and the other low is listed. `Alt+D` / `Alt+Shift+D` go to the difference after and before. *Tolerance* is how long they must differ to count, and *Lines compared* pairs lines whose names are not the same.
- **Measuring and reading**: the cursors measure across the two recordings. The second is analyzed too, and what was read is under its lines.

## 6. Saving

*Save* (Ctrl+S) saves the recording as `.wireskein`.

- **The first save**: a capture is named after its device and its number in the app (`demo-buses-1.wireskein`). When it asks where, the name offered is one no file has yet.
- **What goes in**: markers, notes, analysis hints and the channel layout too, so whoever opens it sees it the same way.
- **With a `.sr`, a VCD or a CSV open**: these cannot hold all that, so saving makes a `.wireskein` of the recording with it (in the desktop app offered beside the file, under its name). That is the recording open from then on. The file you opened stays as it is.
- **Closing an unsaved recording** asks whether to save it. Unsaved means a capture in no file yet, or markers, notes, limits and other measurement settings, or analysis hints changed since the last save. The channel layout and which measurements the table shows are saved with the rest, but not asked about.

## 7. Tidying a long recording

A long capture taken without a trigger has long quiet stretches around what you want to see. For each thing you may want, the shortest way is below. None of them changes the original file.

To select a range, drag over the waveform with Shift held. Its ends snap to a marker nearby.

- **A. Tidy away the quiet before and after.** When the quiet before and after is half of the recording or more, the line of results offers *Narrow to the active part*. Press it: the waveform, the overview, the lists and the analysis are of the active part only, and the same line says "Showing 12.3 s – 12.9 s of 40 s". *Show the whole recording* (`Alt+Shift+R`) brings everything back at any time. To choose it yourself, select a range, then `Alt+R` (the *View* tab → *Range* → *Narrow*). With no range selected it narrows to what the view shows. Times stay as they are; to have the range start at 0, choose *From the start of the range* under the *View* tab's *More ▾* → *Time from*. *Save* (Ctrl+S) puts the range into the recording, which then opens narrowed the next time (all of the recording is still there).
- **B. Mark a place to come back to.** `M` over the waveform puts a marker. `[` and `]` go to the marker before and after. The *Markers* table among the lists below takes a name and a note, and a press on a row goes there. A marker runs through every row at first; choose a channel at *On* in its details, and it is a frame around that channel's row alone. When the marks are in the way, `Alt+H` hides them all, or a row hides its own (nothing is removed; the line of results says how many are hidden).
- **C. Measure or analyze one stretch only.** Select a range, then *Read the selection only* in the *Analysis* tab. The line of results says "Analyzed 12.3 s – 12.5 s only", and *Read all of it* (*Analyze all* on the line of results) goes back. With a span marker, *Analyze* in its row of the markers' table does the same. Set a measuring tool's scope to *Selection*.
- **D. Hand over or keep only what matters.** Select a range, then the *View* tab's *Range* → *More ▾* → *Save as…*: a `.wireskein` of that range alone. The recording open does not change.
- **E. Look into a part beside the original.** Select a range, then *Range* → *More ▾* → *In a new tab*: a recording of that range alone opens in the next tab, and the original's tab stays.
- **F. Throw away what is not needed.** Select a range, then *Range* → *More ▾* → *Keep only the selection* (the menu also has *Delete before*, *Delete after* and *Keep only what the view shows*). The recording open becomes that range. `Ctrl+Z` brings it back. The original file does not change, and a save asks where.
- **G. Split a long recording into its scenes.** Put a marker where each scene starts (span markers too), then *Save a file per marker…* in the markers' table and choose a folder: a file per marker (named after the marker; a point marker reaches to the next marker; where a file of that name is already there, nothing is written and it says so). In the web app each is a download, in place of a folder.

The selection and the markers turn into each other: `Alt+M` with a range selected makes a span marker; *Select* in the markers' table selects that marker's range (choose the first, then *Select* on a second with Shift: the stretch between the two).
