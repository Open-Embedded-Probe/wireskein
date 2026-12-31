# Adding a capture device

[日本語](devices.ja.md)

WireSkein captures from a device through a **driver**, one for each kind of device. A source names its kind first: `wireskein capture --source oep:oep://30eda0123456` uses the `oep` driver, `--source demo:counter` the demo device's. The drivers are WireSkein's own: a new kind of device is a driver added to WireSkein (nothing is plugged in from outside), written in Rust against one interface, `crates/wireskein-capture`. Everything after the device - the budget the received bytes wait in, putting them together, losses, the files - is shared, so a driver only speaks to its device.

This document says what the interface is (§1), how to add a driver, taking the demo device as the example (§2), what a device that keeps its samples in its own memory and a device that needs its firmware sent each time do differently (§3), and how to write a device's protocol by watching it, without reading code whose licence WireSkein cannot take (§4).

## 1. The interface

`crates/wireskein-capture` (module `driver`):

| Part | What it is |
| --- | --- |
| `Driver` | A kind: `kind()` (the source's prefix), `about()`, `list()` (the devices that can be seen now, each as a `Found` with its source), `open(address, &Open)` |
| `Device` | An open device, held until `close()`: `facts()` (model, serial, firmware: the capture's `meta.probe`), `hold()`, `caps()`, `capture(&Request, &Ctl)` |
| `Hold` | How it is held against other users: `Lease` (OEP: the probe keeps it, renewed while the capture runs, lapsing if the host dies), `Lock` (a claimed USB interface, a tty's lock, a lock file), `None` |
| `Caps` | What it can do: its lines, the rates it takes, `stream` and/or `memory` with their limits (`RateLimit`: up to so many lines, up to so many samples a second; what the link carries and the bits a sample crosses it in; a memory's bytes, or what is kept by mode and lines; whether it keeps samples before a trigger; `repeats_analog` when its voltages too are taken in mode repeat; `from_first` when what counts is the last line on, not how many are; `lines` when only some go that way, `together` when only lines of one set go at once), modes, trigger kinds, thresholds, reductions, `firmware` it needs sent. `Caps::check(&Request)` refuses what is beyond them, with the reason; `Caps::check_field` gives the same reason with the field it is about (`request::Field`: lines, mode, rate, length, segments, trigger, pretrigger, threshold, reductions, ...), for a form to show it there. The app's automatic rate is at most half of `Caps::ceiling`, so limits left out or too high make it a bad one |
| `Request` | What to capture, the same for every device (Python's `wireskein.sources.Request`): lines by name and the device's id, rate, samples or duration, trigger and pretrigger, mode (`OneShot`, `Repeat`, `Stream`), on loss stop or continue, where a stream's files go, a threshold; settings by name (`set_option`: its own fields `arm_now`, `timeout_s`, `glitch_filter_ns`, `input_hysteresis`, `fast`, `analog_rate_hz`, `analog_samples`, or a device's own in `options`) |
| `OptionCap` | A setting beyond the shared form a device declares in `Caps::options`: its key, label, kind (`Bool`, `Int` / `Float` with a range, `Choice`, `IntList`), default, unit and help. A form draws it from this alone (no screen per device); `Caps::check_field` refuses a value out of its range, and a setting of the device's own it does not declare |
| `Ctl` | The caller's hold on a capture as it runs: `stop()` (from another thread), hearing its `Progress` (taking or reading out, bytes so far and of how many, the backlog, losses), and watching what it has taken (`watching`: a `live::Live` about every 200 ms, see below) |
| `Acquired` | The capture put together: parts (blocks of ticks with no gap inside), each part's lines, what was lost, meta |
| `Registry` | The kinds a program knows; `crates/wireskein-sources::builtin()` is WireSkein's (`demo`, `oep`, `sigrok`) |

The shared flow (modules `flow`, `stream`, `spool`, `packed`):

- **The IN side never waits for the host** (`stream::Inlet`). What came in waits in memory within **one budget in bytes** over everything received and not yet written out (512 MiB by default; `WIRESKEIN_CAPTURE_FLOW=budget=MIB`). A disk that stalls or a busy host only grows the backlog. **The reading never waits for the disk**: when what the spool has not yet written comes to the budget less an eighth of it (`flow::DROP_MARGIN`), the reader drops what it would hand on (`Flow::spool_full`, counted in `meta.probe.link.flow.dropped_bytes`) and goes on reading - the link, its answers and an OEP probe's keepalives never wait for a disk slower than the stream - and the spool records the gap as a loss said to be the host's (`the host dropped N bytes ...`). Past the whole budget (the reader itself behind: a host with every core busy) a streaming device keeps what it can in its own buffer and drops the rest (`Inlet::try_put`), which shows as a gap in the stream's positions; a device read out at the host's pace waits instead (`Inlet::put`, its spool `SpoolWorker::waits`: nothing dropped on the host).
- **Gaps are losses** (`spool::Spool`). Bytes come with their position in the stream; a skipped position ends the part and is recorded as a loss. A loss makes the capture a failure, and what was taken is kept (`--on-loss stop`, the default, stops at the first; `continue` goes to the end). A capture may hold several parts in one file.
- **Packed samples into lines** (`packed`). Most logic analysers send N lines packed in 1, 2 or 4 bytes a sample. `Format::Packed { width, positions }` takes each line's bits out (8 x 8 bit transposes; any width works, whole bytes are the fast case), and the spool writes them to disk. A stream on disk of samples in 1, 2 or 4 bytes with no watcher and no software trigger is written as it comes and made into its lines' bits after it ends (`Spool::raw_first`): while it runs the spool only writes, which kept more of a WeAct LA V2's 16 lines at 160-200 MS/s; the split after it takes time (`meta.probe.link.flow.split_ms`, about as long as the stream at 133-160 MS/s on 16 lines). `WIRESKEIN_CAPTURE_FLOW=split=stream` makes the bits as the stream comes instead (what a watcher or a software trigger takes anyway).
- **Where a stream's files go** (`Request::spool_dir`). Next to the file the capture is saved to (wireskein-rs `capture -o`, the desktop app's save), else the system's temporary directory; they are removed once the capture is written, and when it fails (`Acquired::discard`; a failure after every byte was taken - the device not closed, an OEP probe's plan not released - keeps the capture whole and says it in `meta.end_errors`). On a tmpfs (`/dev/shm`) they take memory, besides the backlog's budget. The room they take is the capture's lines' bits (samples x lines / 8 bytes), and while a stream written as it came is split, one part twice over (its samples and its bits). A write that fails for want of room is an error of the capture: give it a place with the room, or a smaller budget, length or rate; nothing is chosen for the user. A device with a layout of its own (OEP's capture format 1) gives a `spool::BlockLayout`.
- **Watched as it comes** (`live`, `Ctl::watching`). A caller that draws the capture while it runs (the desktop app's waveform) gives `Ctl` a watcher. The spool counts each line's changes in what it put together and, at each poll of `stream::collect` (about every 200 ms) and at the end, hands over a `Live`: per part (`part`, its `tick0`, the samples `[first, first + samples)`) and line, the level before and the changes one by one while there are at most 4096, else bins of 2^shift samples (the changes in each and the levels at its ends, 4096 bins at most: a view's summary level). It is a pass over the bits in words of 64 samples, as much work as the data. The watcher is called on a thread of its own behind a bounded queue (`live::LiveQueue`, 8): when it is slower than the capture the oldest `Live` is dropped and counted (`Live::missed`). The IN side and the spool never wait for it; the capture is whole either way. **A driver that goes through `stream::collect` gives it without more**; a driver with a loop of its own over a `SpoolWorker` calls `spool.watch(ctl)` once before the first bytes (OEP's stream does); a driver without the shared spool calls `ctl.watcher()` itself, never on its IN side.
- **Triggered on the host** (`soft`, `Request::soft_trigger`, docs/capturing.md §5). A stream's software trigger (a pattern over lines in stages, a pulse's width, a UART byte, an I2C address, an SPI word) rides on the same spool: `capture_with` puts the request's trigger on the `Ctl`, and `SpoolWorker::watch(ctl)` - the call that hands over a watcher - hands it to the spool too. The spool then gives each stretch of lines' bits to a `soft::Gate` instead of its files: the gate keeps the latest in a ring of bounded bytes (the pretrigger), passes them by a weak reference to an evaluator on a thread of its own, and writes the window around each trigger it reports as a part of its own (`layout: "segments"`, `meta.trigger_tick`); once its count is reached it stops the capture as `Ctl::stop` does. The evaluator is never waited for: what the ring let go before it got there is not evaluated (`skipped_samples`), and nothing the device sent is dropped for it; positions are still checked for losses. **A driver does nothing for it**: one that goes through `stream::collect`, or calls `spool.watch(ctl)` before its first bytes, has it; one without the shared spool cannot, and the capture says so. `Caps::check` refuses it for a device without `stream`.
- **Written out** by wireskein-io (`save::to_capture`, `save::save`), with the flow's counts in `meta.probe.link.flow`.

## 2. Adding a driver

The demo device (`crates/wireskein-capture/src/demo.rs`) is the example to follow: a device with no hardware that sends a counter (line Dk is bit k of the sample's index) as packed samples, or with `demo:buses` real buses to read - UART 115200 on D0 (`Hello, wireskein!`), I2C 100 kHz on D1 SCL / D2 SDA (a write to 0x50, then a read of 2 bytes), SPI mode 0 50 kHz on D3 SCLK / D4 MOSI / D5 MISO / D6 CS (a flash's JEDEC id) and UART 57600 on D7 (`ok 42`), a scene of 5 ms repeated, laid in time, so the buses keep their speeds at any rate (1 MHz at least: `crates/wireskein-capture/src/demo_buses.rs`). Its options make the shared flow show what it does: `type=stream|memory`, `pace=real|fast`, `drop=K` (drop chunk K: a loss), `stall=MS` (the spool stands still: the budget holds it; `stall=drop` until the device drops a chunk, `stall=backlog:BYTES` until the backlog comes to that - a stall that ends on an event, so a test does not change with the host's pace), `fail=K`, `unplug=K` (the device stops in error, its connection is lost), `budget=MIB`, `disk=MBPS` (the spool's writes paced at that many MB/s: a disk slower than the stream, whose excess the reader drops as a loss on the host), `firmware=FILE`. `stall=drop` ends when the device or the host dropped a chunk.

`demo:analog` (`crates/wireskein-capture/src/demo_volts.rs`) is an oscilloscope with no hardware, the example of a device with no logic line: the same UART on A0 and I2C on A1 SCL / A2 SDA as voltages, SCL and SDA pulled up (a slow rise, a fast fall), and a 1 kHz sine on A3, up to 10 MS/s. A trigger is a voltage crossed. The buses are read from the voltages.

```
wireskein-rs capture --source 'demo:counter?lines=16' --channels A=D0,B=D5 --rate 1M --samples 100k -o demo.wireskein
wireskein-rs capture --source 'demo:buses?lines=8' --channels TX=D0,SCL=D1,SDA=D2,SCLK=D3,MOSI=D4,MISO=D5,CS=D6,RX=D7 --rate 1M --samples 100k -o buses.wireskein
wireskein-rs capture --source 'demo:?lines=8&drop=3' --channels A=D0 --rate 1M --samples 100k --on-loss continue -o lost.wireskein
wireskein-rs capture --source demo:analog --analog TX=A0,SCL=A1,SDA=A2,SINE=A3 --rate 5M --samples 100k -o volts.wireskein
wireskein-rs capture --list
```

To add a kind:

1. **A crate of its own** (`crates/wireskein-<kind>`), depending on `wireskein-capture` (and `nusb` for USB: pure Rust, no libusb). Add it to the workspace and to `wireskein-sources::builtin()`.
2. **`Driver::list`**: the devices of this kind that are plugged in (by VID:PID, an interface's class, a serial number), each as `<kind>:<address>`.
3. **`Driver::open`**: parse the address, open the device, hold it (claim the USB interface; `Hold::Lock`), send its firmware if it needs one (§3), ask what it says about itself.
4. **`Device::caps`**: its lines, `stream` and/or `memory` with their limits by line count, triggers, thresholds, and the settings it takes beyond those (`options`: the request's fields it honours, such as `arm_now` or `glitch_filter_ns`, and any of its own). `capture` starts with `caps.check(req)`: a request beyond the device is refused before anything is sent. The demo declares its analog lines' rate and length (`analog=N`) and a memory device's `arm_now` and `timeout_s`; the OEP driver the trigger's arming and timeout, the glitch filter, the hysteresis, a UART link's speeds and the analog rate and length.
5. **`Device::capture`**: set the device (rate, lines, threshold, trigger), start it, and take its data through the shared flow - `stream::pipe(flow)` gives the IN side and the reader; the IN side (a thread with many USB IN transfers queued, as `crates/wireskein-oep/src/transport.rs` does) puts each transfer's bytes with its stream position; `stream::collect` reads them into a `SpoolWorker` with `Format::Packed` until the duration, `Ctl::stop`, or a loss with on-loss stop (and tells `Ctl`'s watcher what came, so the app draws it as it comes). Then stop the device and return `Acquired` with the device's facts and the flow's report in `meta.probe`. A device that stopped in error adds a loss (`stopped`), keeping what came.
6. **`Device::close`**: stop it, let the interface go.
7. **Tests without the device**: a stand-in IN side that gives the bytes your protocol notes (§4) say the device sends, through `stream::pipe`, as the demo's tests do (a stall within the budget loses nothing, past it is a loss on the host, a slow disk is one too and the reading goes on, a drop is a loss, an error stop keeps what came). With the device: the counts in `meta.probe` and a known signal (a probe's own output, a signal generator), never the device under test's own idea of what it sent.

A driver runs on every platform WireSkein is built for (Linux, macOS, Windows). nusb works on all three; on Windows it reaches a vendor interface only when the WinUSB driver is bound to it. Put what differs by OS (finding a device's serial port, opening one, a lock, the clock) behind one function with a `#[cfg]` body for each OS, as `crates/wireskein-oep` does (`transport::cdc_ports`, `transport::open_serial`, `host::monotonic_ns`). Where an OS has no equivalent, the error says so. The behaviour never changes silently. Keep the logic that is not an OS call (names, parsing) outside the `#[cfg]` so its tests run on Linux, and check the other targets with `cargo check --target x86_64-pc-windows-gnu` and `--target aarch64-apple-darwin`.

**In the browser** (wasm32) there are no threads and no blocking read. A capture is the same code run in place: `wireskein_capture::clock` gives the time and the sleep the page lends (`clock::install`), and where `clock::THREADS` is false the flow, the spool and the software trigger do their work inside the calls that hand them data. A driver there waits only through its page (`wireskein-oep`'s `browser::Link::wait`), which suspends the wasm stack (JavaScript Promise Integration) while the worker goes on answering the screen; so no lock may be held across a wait. The OEP driver is the one built that way (`crates/wireskein-oep/src/browser.rs`; the page's side: `crates/wireskein-view-wasm/src/usb.rs`, `web/src/usb.ts`).

Python reaches every Rust driver through `wireskein_core.capture_source(source, request, owner)`; a kind with no Python implementation (the demo) is a module under `src/wireskein/sources/` that calls it.

## 3. Two other shapes of device

**A device that keeps its samples in its own memory** (fast captures, read out after): its `Caps::memory` says how many bytes (None: not known), how a sample of so many lines is packed in it (`sample_bits`), the rates by line count, and whether it keeps samples before a trigger. `Caps::check` refuses `samples x segments` beyond `MemoryCaps::samples_for(lines)` and a pretrigger it cannot keep. `capture` arms it, waits for the trigger and the samples after it (telling `Ctl` `Stage::Taking`, and stopping early on `Ctl::stop`), then reads the memory out through the same flow, with `Inlet::put` (the device waits for the host, so nothing is dropped) and `Stage::Reading` progress with `of_bytes` the memory's size. The demo's `type=memory` (with `read=BYTES_A_SECOND` for a slow read-out) does exactly this; its tests check the trigger's sample, the pretrigger and both stages.

**A device that needs its firmware or FPGA configuration sent each time it is opened** (an FX2 or FX3, an FPGA analyser): WireSkein does not ship such files, which are the vendor's. The driver names each one in `Caps::firmware` (`FirmwareNeed`: the file's name, what it is, where a user gets it, where the vendor's application installs it) and finds it in `open` with `driver::find_firmware(kind, need)`, which looks, in order, at `WIRESKEIN_FIRMWARE_<KIND>` (the file or its directory), `WIRESKEIN_FIRMWARE_DIR`, WireSkein's directory for the kind (`~/.config/wireskein/firmware/<kind>/` on Linux, `~/Library/Application Support/...` on macOS, `%APPDATA%\wireskein\firmware\<kind>\` on Windows; `firmware/<kind>/` in `WIRESKEIN_CONFIG_DIR` or in a portable app's `wireskein-config` folder instead), then the vendor's own places. When it is nowhere, the error says what the file is, where to get it, every place it looked and the variable to set. Check the vendor's terms on whether a user's copy may be sent by another program before relying on it. The demo's `firmware=FILE` exercises the lookup and the error.

## 4. Writing a protocol by watching the device

Many vendors' host software, and the community drivers for their devices, are under the GPL. WireSkein is MIT: its drivers are written **without reading, copying or writing alongside GPL code** for the device. The protocol is learned by watching the vendor's application talk to the device, and the driver is written from those notes by someone who has not read that code.

1. **Record the traffic** on Linux with usbmon and Wireshark:
   ```
   sudo modprobe usbmon
   lsusb -d 1a86:5537          # the bus and device number (Bus 003 Device 007)
   sudo wireshark -i usbmon3 -k   # or: sudo tshark -i usbmon3 -w run.pcapng
   ```
   Filter on the device (`usb.device_address == 7`). Run the vendor's application (on Linux, or in a Windows VM with the device passed through) and do one thing at a time, noting the time of each: plug in, open, change one setting (the rate, then the lines, then the threshold, then the trigger), start a short capture, stop, close. Record each step in its own file.
2. **Read the records** for:
   - **finding it**: VID:PID, the serial string, the interfaces and endpoints (`lsusb -v`);
   - **opening**: control transfers (`bmRequestType`, `bRequest`, `wValue`, `wIndex`, data) and any firmware upload (a long run of writes after plug-in; the device re-enumerating);
   - **settings**: which bytes change when only the rate changes, only the lines, only the threshold; the rate's encoding (a divider of a base clock?);
   - **start and stop**: the command, and what the device answers;
   - **the data**: the bulk IN endpoint, the transfer sizes, how samples are packed (capture a known signal - a probe's own square wave of known frequency on one line, the others tied low - and find its period in the bytes), any header or counter in each transfer (it shows a dropped transfer), what the end looks like;
   - **errors**: what happens when the host is too slow (unplug a disk, load the CPU) - does the device stop, mark the gap, or drop silently?
3. **Write the notes** in `docs/instruments/<device>-protocol.md`: each message with its fields, what was seen and how sure it is, the records it came from (by name, date, application version). Raw records stay out of the repository (they hold the vendor's firmware when it is uploaded, and serial numbers): keep them with the date and the application's version where your bench keeps its data, and quote only the bytes a note needs.
4. **The driver** is written from the notes alone, by someone who has not read the vendor's or any GPL driver's code; its stand-in tests (§2.7) give the bytes the notes describe. What the notes do not settle is recorded again, not looked up in such code.

## 5. sigrok-cli and its forks

`sigrok:` (`crates/wireskein-sources/src/sigrok.rs`, Python's `src/wireskein/sources/sigrok.py`) captures from any device sigrok supports by running a sigrok-cli program as a process of its own: nothing of sigrok is linked in, and its command line and the `.sr` it writes are the whole contract. Besides the `sigrok-cli` on PATH, else where its installer puts it (`sigrok\sigrok-cli` under Program Files on Windows, Homebrew's and MacPorts' `bin` on macOS, `~/.local/bin`), a fork built for one kind of device (a vendor's libsigrok with a driver of its own, its command line under another name, such as `u3logicanalyzer-cli` with `wch-ch32h417-libusb`) is added by its full path:

- in the desktop app: Settings → *Devices*, *Add* with the path and a name (the file's name by default);
- or in the tools file `<config>/wireskein/sigrok-cli.json` (in `WIRESKEIN_CONFIG_DIR` or a portable app's `wireskein-config` instead) (the one the app writes: `{"tools": [{"name": "u3", "path": "/opt/U3LogicAnalyzer/u3logicanalyzer-cli"}]}`), or `WIRESKEIN_SIGROK_CLI` (entries split as PATH is, each `NAME=PATH` or `PATH`).

The command lines, Python and the app read the same tools. `--list` (and the app's device list) scans with each of them; a device found is `sigrok:SPEC?cli=NAME`. A source is `sigrok:DRIVER[:KEY=VALUE...][?cli=NAME|PATH]`; without `cli`, the first tool whose drivers (`-L`) include DRIVER is used. What a device can do comes from `-d DRIVER --show` (its lines, rates, triggers, a capture ratio for the pretrigger, `voltage_threshold` steps for `--threshold`). A capture is one-shot (`--samples N`); a device that sends as it takes also streams (`--mode stream --duration T`), on Linux and macOS. A stream that gives no more for as long as `--timeout` (5 s at least, longer at a low rate) is ended, and what is missing is a loss. Fewer samples than asked is a loss (the capture fails, what came is kept), and a trigger that never comes is a timeout. The capture's `meta.probe` names the tool (`sigrok_cli`) and the command line, never a path of the host.

Notes on devices: fx2lafw sends its firmware each time it opens a board, and the board comes back on another USB address (`conn=` changes), so keep the source without `conn` when one board is plugged in. Kingst LA2016 needs a libsigrok newer than 0.5.2 (its `kingst-la2016` driver) and the firmware extracted from the vendor's application; an older sigrok-cli does not see it.

## 6. Which devices can be captured from directly

Checked on 2026-12-30 in public documents (sigrok's wiki, vendors' pages and manuals, READMEs); of these, WireSkein itself has been tried only on an FX2 board and OEP probes (how far Saleae's, oscilloscopes, PicoScopes, Digilent's, Ikalogic's, the Power Profiler Kit and meters are checked: §7 to §13). "Directly" means from `wireskein capture` or the app, with no file saved by hand.

### 6.1 Now

| Device | Through | Notes |
| --- | --- | --- |
| OEP probes (ESP32-P4, CH32H417 and others) | `oep:` | none |
| Saleae Logic 8, Pro 8, Pro 16 | `saleae:` | Logic 2 running with its automation server on, or the vendor's server without a window (§7). Tried with the server's simulated devices, not yet on a real one |
| Saleae Logic MSO | `saleae:` | the vendor's server without a window (§7); Logic 2 does not take it. Tried against a stand-in only |
| Oscilloscopes on the network or on USB, of RIGOL, Siglent, Keysight, Rohde & Schwarz, Tektronix and Teledyne LeCroy (the series: §8) | `scope:` | On USB a VISA library, or Linux's own driver (§8). Written from their programming manuals. Not yet tried on a scope |
| PicoScope 2000, 3000, 3000E, 4000, 4000A, 5000, 6000 and 6000E series, those from before the A API too; not the 4444, 5203 and 5204 | `picoscope:` | the maker's PicoSDK installed (§9). Written from the published programmer's guides and Pico's open Python wrappers. Not yet tried on a scope |
| Digilent Analog Discovery 1 / 2 / 3, Digital Discovery, Analog Discovery Pro (ADP3000 series and others) | `digilent:` | WaveForms installed (§10). Written from its library's header and Digilent's published examples. Not yet tried on a device |
| Ikalogic SP209, SP259, SP1000G and the SQ series | `ikalogic:` | ScanaStudio 6, or its server, running (§11). Written from the protocol the maker publishes. Not yet tried with the server or a device |
| Nordic Power Profiler Kit II | `ppk2:` | none (§12). The current a board draws, with eight digital lines. Nordic does not publish its commands; written from what open programs do. Not yet tried on a device |
| Multimeters, bench supplies and electronic loads on a serial port: XY-FZ25 / FZ35, OWON XDM1041 / XDM1241, Metex, UNI-T UT61E, those with an FS9721 or DTM0660 chip, Riden RD6006, and others by a file of yours | `meter:` | none (§13). A reading now and then, held until the next. Written from the makers' and others' descriptions. Not yet tried on a device |
| FX2 boards of 8 and 16 channels, WeAct Logic Analyzer V1, the first Saleae Logic | `sigrok:` (the release, 0.7.2) | on Windows the driver is changed with Zadig |
| Saleae Logic16 | the same | firmware extracted from an old Saleae application |
| Saleae Logic Pro 16, without the vendor's software | the same ("experimental" in sigrok) | the same; whether units made since 2022 work is not known |
| DSLogic (first), Pro, Basic, the older Plus | the same | files fetched by sigrok's script |
| Hantek 4032L, Sysclk LWLA / SLA5032, ASIX SIGMA, ZeroPlus LAP-C, Ikalogic ScanaPLUS, ChronoVu LA8 / LA16, LeCroy LogicStudio | the same | Sysclk and LeCroy: files extracted from the vendor's software (not for the LWLA1034) |
| What speaks SUMP: Openbench Logic Sniffer, Bus Pirate 5 / 6, SUMP firmware on an ESP32 or RP2040 | the same (driver `ols`, the serial port as `conn=`) | not the Openbench's 200 MHz mode, nor its compression |
| Sipeed SLogic Combo 8 / 16U3 / 32U3 | the vendor's sigrok-cli, added by its path (§5) | the 16U3 and 32U3 need firmware that matches it |
| WeAct Logic Analyzer V2 with its own firmware | the same (`u3logicanalyzer-cli`) | with OEP's firmware: `oep:` |
| Kingst LA1010 / 1016 / 2016 / 5016 / 5032 | a nightly sigrok-cli, added by its path | firmware extracted from KingstVIS for Linux. Trouble is reported with the LA1010 at low rates and the LA5016 at 500 MHz |
| sigrok-pico (Raspberry Pi Pico), GreatFET | a nightly sigrok-cli, added by its path | the Pico needs that firmware |

DSLogic U3Pro16 / U3Pro32 work the same way with a community libsigrok one builds oneself.

### 6.2 Not yet, but by something published

| Device | What is published | For a driver |
| --- | --- | --- |
| PicoScope 4444, 5203 and 5204 | PicoSDK | which of a 4444's ranges is how many volts depends on the probe, and is told only in a header that comes with PicoSDK (`PicoConnectProbes.h`), not in the guide. The guide of the 5203 and 5204 is no longer given out: what their values are out of is not known for sure |
| ADALM2000 | libm2k (LGPL) | it is for C++ and Python only, with nothing to call from C; what libiio alone would need (names of its devices and settings, how samples become volts) is not documented |
| Acute TravelLogic and others | the vendor's SDK, or gRPC to the running application | whether raw data comes back is not confirmed |
| Hantek DSO2D20 series | SCPI in its programming manual | the samples' form is there, but no way to know that the scope has stopped, so a new acquisition could be read half old |
| Other oscilloscopes (such as R&S's RTO and MXO, Keysight's Infiniium) | SCPI in their programming manuals | each series' commands differ, and are added to `scope:` one by one; the manuals of these three could not be had without signing in |

### 6.3 No direct way found

| Device | Instead |
| --- | --- |
| The newer DSLogic Plus (from about 2023: USB ID `2a0e:0030` or `2a0e:0034`) | the released sigrok-cli does not work with it; for `0034` a change is proposed to sigrok, not merged |
| DSLogic U2Basic / U2Pro16 | open a file saved by DSView |
| The digital lines of LeCroy scopes | its analog channels are read (§8); for the digital ones open a file saved on it |
| The digital lines of GW Instek scopes | their analog channels can be read by SCPI (§8) |

A file saved by any of them opens if it is in one of [the forms the app reads](app.md#4-opening-a-recording).

## 7. Saleae, through its automation server

`saleae:` (`crates/wireskein-sources/src/saleae.rs`) captures from a Saleae logic analyzer through the server Saleae publishes for this: WireSkein asks it over gRPC, by the interface definition Saleae publishes under Apache-2.0, and reads the binary files it writes. Nothing of Saleae's comes with WireSkein, and WireSkein does not start the server. Have one of these running on the same computer:

- **Logic 2**: open its preferences and turn on the automation server at the bottom (or start it with `--automation`);
- **the server without a window**: `pip install logic2-automation`, then run the `logic_automation_server` in it.

The device then shows in the list as `saleae:SERIAL`; `saleae:` alone takes the first one.

```bash
wireskein capture --list --source saleae
wireskein capture --source saleae: --channels SCL=D0,SDA=D1 --rate 10M --samples 1M --trigger SDA:fall -o i2c.wireskein
```

| | |
| --- | --- |
| Lines | `D0`... and, as voltages, `A0`... (`--analog V=A0 --analog-rate 1M`) |
| Rate | Only the rates Saleae's software offers for the lines chosen. With another, the capture is refused and Saleae's own message is shown |
| Trigger | `rise` or `fall` on a logic line, with samples kept before it. It is looked for at once, so one that comes early has fewer before it |
| Threshold (Pro) | `--threshold` 0.6, 0.9 or 1.65: Saleae's 1.2 V, 1.8 V and 3.3 V settings |
| Stream | `--mode stream --duration 10s`. The samples come once it has ended, so there is no live view and no software trigger |
| Memory | The samples are kept in Saleae's software while it captures. When its buffer fills, a capture of a set length ends there, and one that runs until stopped loses its beginning. Either way the capture counts as a failure and says so. The buffer's size is set by `buffer_mb` (*Buffer* in the app, in the device's settings) |
| Port | 10430, or `saleae:SERIAL?port=N`, or `WIRESKEIN_SALEAE_PORT` |
| Settings | After the serial, joined by `&`: `saleae:SERIAL?buffer_mb=4000` |

**Logic MSO** (only through the server without a window). Its inputs are taken as voltages, as logic lines, or both, beside the lines of the logic probes on its ports:

```bash
wireskein capture --source "saleae:SERIAL?range_v=5&offset_v=1.65" --channels SCL=P0.0,SDA=P0.1 --analog V=A0 --rate 100M --analog-rate 12.5M --samples 1M --trigger SDA:fall -o both.wireskein
```

| | |
| --- | --- |
| Lines | `A0` to `A3`: the inputs as voltages. `S0` to `S3`: the same inputs as logic lines. `P0.0`, `P0.1`, ...: line 0, 1, ... of the logic probe on port 0. The list shows the probes that are connected |
| Rate | `--rate` is how finely the changes of the logic lines are kept; the device takes them by its own clock. `--analog-rate` must be the device's fastest divided by a whole number. Up to 25 MS/s it streams (2.5 on USB 2); faster fits only as long as its memory holds, and it says how long |
| Threshold | `--threshold`, 1.65 V unless set, for the `S` lines and the probes of one wire a line. A probe of two wires a line compares them with each other |
| Trigger | `rise` or `fall` on a logic line, or a voltage: `--trigger V:rise:1.2` |
| Settings | `range_v` (10, the full height taken in), `offset_v` (2.5, the voltage at its middle), `probe` (10, how many times the probe divides), `ac`, `bandwidth_limit` |

**How far it is checked**: the MSO against a stand-in made from the published interface only. The others against Saleae's own server without a window (2.4.51), with the devices it simulates: a Logic 8, a Pro 8 and a Pro 16, one-shots, triggers with samples before them, streams, voltages, thresholds and the refusal of a rate. Not yet with Logic 2 or a real device. If something goes wrong, please report the message it shows.

## 8. Oscilloscopes, on the network or on USB

`scope:` (`crates/wireskein-sources/src/scope.rs`) reads an oscilloscope over the network or USB, by the commands (SCPI) in its maker's programming manual. The scope keeps its own settings: turn on the channels and set the volts per division, the time base, the memory and the trigger on the scope itself, as you would without a computer. WireSkein then starts one acquisition and reads it out of the scope's memory.

```bash
wireskein capture --source scope:192.168.1.50 -o wave.wireskein              # one new acquisition, every line that is on
wireskein capture --source "scope:192.168.1.50?read=held" -o wave.wireskein  # what the scope holds now
wireskein capture --source scope:192.168.1.50 --analog SCL=CH1,SDA=CH2 -o i2c.wireskein
wireskein capture --source scope:usb -o wave.wireskein                       # the one on USB
```

**On the network**, the address is the one the scope's own network menu shows. In the app, type the source (`scope:192.168.1.50`) as the device.

**On USB**, connect the scope's USB device port (the square one at the back; not the one for memory sticks). `scope:usb` is the scope when it is the only instrument there, `scope:usb:SERIAL` one of several; `wireskein capture --list --source scope` lists them, and the app has them in its list of devices. The list has every instrument that speaks USB's class for them (USBTMC), a power supply too; what is not a scope this reads is refused when opened. What carries the commands:

| | |
| --- | --- |
| Windows, macOS | a VISA library, which the makers of instruments give out: NI-VISA, Keysight's IO Libraries, R&S VISA or the like. One in a place of its own: its file in the environment variable `WIRESKEIN_VISA` |
| Linux | nothing to install: the kernel's driver, `usbtmc`. The files it makes (`/dev/usbtmc0`) are for root alone until a rule gives them to the user at the computer (below). A VISA library is used too, where one is installed |

```
# /etc/udev/rules.d/60-usbtmc.rules, then: sudo udevadm control --reload, and plug the scope in again
SUBSYSTEM=="usbmisc", KERNEL=="usbtmc*", TAG+="uaccess"
```

VISA's own names work as well, for what only it reaches (GPIB, say): `scope:GPIB0::7::INSTR`.

| | |
| --- | --- |
| Lines | `CH1`... as voltages (`--analog`), and `D0`... (`--channels`) on a scope with logic lines. Only those that are on |
| Rate and length | The scope's. Leave `--rate` and `--samples` out and its own are used, and said. `--samples` keeps only so many from the start |
| Trigger | The one set on the scope; `--timeout` says how long to wait for it. Its place is kept in the recording |
| Afterwards | The scope is left stopped, with the recording still in it |
| Voltages | 8 bits; every bit of a Siglent of more than 8 bits, of an R&S, of a LeCroy and of a Tektronix 4, 5 or 6 Series; what a GW Instek gives (25 steps to a division) |
| Port (network) | 5025, then 5555 (RIGOL), then 4000 (Tektronix), then 1861 (LeCroy); another as `scope:HOST:PORT`. A LeCroy on a port other than its own (through a tunnel) needs `?by=vicp`; a GW Instek's is the one set on it, and is always written |

The scopes it knows:

| Maker | Series | Notes |
| --- | --- | --- |
| RIGOL | DS1000Z / MSO1000Z, MSO5000, DHO800 / 900 | all 16 logic lines count as on when its logic analyzer is |
| Siglent | SDS800X HD, SDS1000X HD, SDS2000X Plus / HD and later; before them SDS1000X-E, SDS1000X, SDS2000X, SDS2000X-E | none |
| Keysight | InfiniiVision: 1000 X-, 2000 X-, 3000 X- and 4000 X-Series | the normal time mode (no zoom, no roll), and an acquisition other than peak detect |
| Rohde & Schwarz | RTB2000, RTM3000 | an acquisition without an envelope. What its screen shows is read, every sample of it |
| Tektronix | 2, 4, 5 and 6 Series MSO, 6 Series LPD, 3 Series MDO, MDO3000, MDO4000, MSO / DPO4000B | turn on *Socket Server* in its network settings, with the protocol *None*. On a 2 Series all 16 logic lines count as on when its digital channel is. On a 4, 5 or 6 Series a logic probe takes an input: the lines on input 1 are `D0` to `D7`, on input 2 `D8` to `D15`, and so on |
| Teledyne LeCroy | WaveSurfer, HDO, WaveRunner, WavePro and WaveMaster with the MAUI screen | set its remote control to *TCP/IP (VICP)*, real time sampling, and no sequence mode. Its logic lines cannot be read: save those to a file. It must have triggered once as it is set now. The T3DSO, WaveJet and WaveAce series are not known |
| GW Instek | GDS-1000B, and others that answer the same commands | turn on *Socket Server* in its interface settings and use the port set there (`scope:192.168.1.50:3000`). No command tells its rate: the one said beforehand is worked out from the time base and the memory's length, the recording has the true one |
| Hantek | MPO6000, DPO6000, HRDO2000 | Its time base is to be in YT mode, its acquisition anything but peak detection. The logic lines `D0` to `D3` are D10 to D13 on the scope, `D4` to `D7` D20 to D23, `D8` to `D11` D30 to D33, `D12` to `D15` D40 to D43; on an HRDO2000 they are POD1 to POD4 in order, four each. USB is the way to connect it. Where it cannot be reached on the network, install a VISA library and write `scope:TCPIP0::192.168.1.127::INSTR` |

Any other is refused with what it says it is: save its recording to a file and open that ([formats](app.md)).

A bus on analog channels is read as from any recording of voltages: the threshold is found from the samples.

**How far it is checked**: against stand-ins made from the programming manuals of these series, not yet on a real scope. If what it sends is not what the manual says, the capture fails with a message rather than giving a wrong waveform where that can be told. Please compare the first recording with the scope's screen.

The manual of Hantek's MPO6000 does not say clearly how its samples become volts. WireSkein takes the reading that gives the highest and lowest voltages the scope measures itself (VMAX, VMIN). Where none does, it fails, and shows both. There is no such check for the logic lines: compare their order with the scope's screen the first time.

If a scope cannot be read, or one not in the table is to be added, capture with `--report report.zip` and send the [report](device-report.md). What was said to the scope and its answers are in it, and it can be put right from that without the scope.

## 9. PicoScope, through PicoSDK

`picoscope:` (`crates/wireskein-sources/src/picoscope.rs`) captures from a PicoScope on USB by calling PicoSDK, the library Pico Technology gives out for this. It does not come with WireSkein: install it first from [the maker's downloads page](https://www.picotech.com/downloads) (the 64-bit one, as WireSkein is). The PicoScope application need not run; while it does it holds the scope, so close it before a capture.

```bash
wireskein capture --list --source picoscope
wireskein capture --source picoscope: --channels SCL=D0,SDA=D1 --rate 10M --samples 1M --trigger SDA:fall --pretrigger 1000 -o i2c.wireskein
wireskein capture --source "picoscope:?A=5&B=0.5" --analog TX=A,NOISE=B --rate 50M --samples 500k -o wave.wireskein
wireskein capture --source picoscope: --analog TX=A --rate 1M --mode stream --duration 10 -o long.wireskein
wireskein capture --source picoscope: --analog V=A --rate 10M --samples 2k --trigger V:rise:1.5 --pretrigger 500 --mode repeat --segments 100 -o each.wireskein
```

**The first time.** In this order, whatever does not work shows where:

1. Install PicoSDK, connect the scope and close the PicoScope application.
2. `wireskein capture --list --source picoscope` shows its series and its serial number, or says what may be missing.
3. With a signal on `A`: `wireskein capture --source picoscope: --analog TX=A --rate 1M --samples 5k -o first.wireskein`. If the probe's switch is at 10x, write `--source "picoscope:?probe=10"`: the scope cannot see the switch, and without it the voltages are recorded as a tenth of what they are.
4. Look at the same signal in the PicoScope application, and compare the voltages and the times.

| | |
| --- | --- |
| Lines | `A` to `D` (`H` on a scope of eight) as voltages (`--analog`), and `D0` to `D15` of an MSO as logic (`--channels`). On a 6000E these are the lines of its MSO pods: `D0` to `D7` are 1D0 to 1D7, `D8` to `D15` are 2D0 to 2D7. One clock samples them all, so their times agree |
| Models | By their numbers: 2104 to 2208, 3204 to 3206, 3224, 3424, 3425 and every later 3000, 4223 to 4227, 4262, 4423, 4424 and the 4000A but the 4444, the 5000 of letters (5242A and on), 6402 to 6407 and the 6000E. PicoSDK has a library for each generation, and `picoscope:` finds the right one itself |
| Range | ±5 V. `?range=10` changes every input's, `?A=0.5` one input's (0.01, 0.02, 0.05, 0.1, 0.2, 0.5, 1, 2, 5, 10, 20, 50, and 100 and 200 on some; not every model has every one). A 6407 has ±0.1 V alone. A voltage past the range is cut there, and the command line says so after the capture |
| Probe | 1x. `?probe=10` for a 10x probe on every input, `?probe_A=10` for one on that input (1, 10, 20, 100, 1000). The voltages are recorded, and a trigger's volts given, as they are at the probe's tip. The range stays the input's own: ±5 V is ±50 V at the tip of a 10x probe. For a 3.3 V or 5 V signal `?probe=10&range=1` (±10 V at the tip) is finer |
| Middle of the range | 0 V. `?offset=1.65` moves every input's range to lie around another voltage, `?offset_A=1.65` one input's. For a signal of 0 to 3.3 V, `?range=2&offset=1.65` takes -0.35 to 3.65 V, 2.5 times as finely as the ±5 V range. The voltages are recorded as they really are all the same. With a probe it is the voltage at the tip. How far the middle can go depends on the range and the model; past that the capture is refused with what it can be. Not on the 4000 series without an A, nor on a 2104 to 2205A, 3204 to 3206, 3224, 3424 or 3425 |
| Bandwidth limit | `?bandwidth_limit` turns on the scope's own filter, which takes out what is faster than 20 MHz: the fine noise on a bus's signals. Leave it off to look at how fast an edge is, or at ringing. On a 5000, 3400, 3000D, 3000E and 6000E |
| Coupling | DC. `?coupling=ac` takes out the steady part. On a 3000E, a 6000 and a 6000E `?coupling=dc50` is DC into 50 Ω (up to ±5 V on a 6000; a 6407 has nothing else) |
| Bits a value | What the model has (8, or 12 to 16 on the high-resolution ones). On some, more with `?bits=12`, at a lower rate and with fewer inputs at once: a 5000 takes 12, 14, 15 (on two inputs) and 16 (on one), a 6000E 10 and 12, a 3000E 10 |
| Threshold (logic lines) | `--threshold`, -5 to 5 V. Without it 1.5 V, which suits both 3.3 V and 5 V logic |
| Rate | The nearest of the scope's own clock settings, said after the capture. The more lines are on, the lower the limit |
| Length of a one-shot | What the scope's memory holds; more is refused with how many it does. A 2204A or 2205A holds only thousands of samples, the others millions |
| One capture at each trigger | `--mode repeat --segments 100` takes 100 of them into one recording, lines and voltages alike, with next to no time between one and the next (microseconds, by the model): for something short that comes rarely. The scope's memory is shared among them. A 5000, a 6000E and a 3000E tell how long it was from one trigger to the next, and the recording has it; the others (a 3405D among them) do not, and the command line says so. If no trigger comes for `--timeout`, or you stop it, what was taken until then is kept. Not on a 2104 to 2205A, 3204 to 3206, 3224, 3424 and 3425 |
| Stream | `--mode stream` sends the samples to the computer as they are taken. Logic lines go on as long as the disk has room; voltages up to 512 MB a recording (of one input, some 500 million samples of 8 bits or 260 million of a finer model). The highest rate is its generation's, shared by the inputs that are on. For one input: 31.25 MS/s on a 2000A, 125 MS/s on a 3000 or 5000, 160 MS/s on a 4000A, 1 MS/s on a 2204A or 2205A. What gets through may be less, by the model, USB and the computer: on USB 2.0, which is all a 5242A to 5444B has, about 31.25 MS/s for one input. It takes no `--trigger` and starts at once |
| Trigger | An edge or a level of one line. On a voltage, with its volts: `--trigger A:rise:1.5`. `--pretrigger` keeps samples before it. Of the 3000 series MSOs, only the 3000D triggers on a logic line. The 2104 to 2205A, 3204 to 3206, 3224, 3424 and 3425 trigger on edges only |
| Trigger from another device | A signal on the EXT connector starts the capture: `--trigger EXT:rise:1.5`. It takes no channel and is not recorded. The level is -5 to 5 V as it is at the connector: a probe's `?probe=` does not change it. With the trigger output of another device, or a pin the firmware raises at the point you want to see, this keeps every channel free for the signals. On the 3000D (3405D and the like), the 5000 (5243A and the like; not the MSOs) and the 2206 to 2208 (not the B) |

Samples a stream lost are reported. PicoSDK tells little of them, so WireSkein compares how many came with the time that went by: a small loss (up to a quarter of a second and 0.1 % of the length) may go unseen, and where one was cannot always be said. If samples are lost, lower the rate or use fewer inputs.

One with four inputs (a 3405D) may have no `C` and `D` on USB power alone: connect the power supply that came with it to use all four.

In the app the scope is in the list of devices, and the range and its middle, the probe, the coupling, the bandwidth limit and the bits are among *The device's settings*. Where PicoSDK is installed in a place of its own, give the directory of its libraries in the environment variable `WIRESKEIN_PICOSDK`.

**How far it is checked**: against stand-in libraries made from the published programmer's guides (for the 3000E, whose guide could not be had, from [the Python wrappers Pico publishes](https://github.com/picotech/pyPicoSDK)), not yet with a real scope or PicoSDK itself.

## 10. Digilent, through WaveForms

`digilent:` (`crates/wireskein-sources/src/digilent.rs`) captures from an Analog Discovery, a Digital Discovery or an Analog Discovery Pro by calling `dwf`, the library that is installed with Digilent's WaveForms. Install [WaveForms](https://digilent.com/shop/software/digilent-waveforms/) first (the 64-bit one, as WireSkein is). WaveForms need not run; while it does it holds the device, so close it before a capture.

```bash
wireskein capture --list --source digilent
wireskein capture --source digilent: --channels SCL=D0,SDA=D1 --rate 10M --samples 4096 --trigger SDA:fall --pretrigger 200 -o i2c.wireskein
wireskein capture --source "digilent:?CH1=2.5" --channels TX=D0 --analog TX_V=CH1 --rate 5M --samples 4096 -o tx.wireskein
wireskein capture --source digilent: --channels TX=D0,RX=D1 --rate 1M --mode stream --duration 10 -o uart.wireskein
```

| | |
| --- | --- |
| Lines | `D0` to `D15` as logic (`--channels`): DIO0 to DIO15 on the device. On a Digital Discovery, `D0` to `D23` are DIN0 to DIN23 and `D24` to `D31` are DIO24 to DIO31. `CH1`, `CH2`, ... as voltages (`--analog`) |
| Range | The widest the device has: ±25 V on an Analog Discovery 2. `?range=2.5` changes every input's, `?CH1=2.5` one input's (volts to either side of 0). ±2.5 V is finer, but cuts a 3.3 V signal; the command line says so after the capture |
| Probe | 1x. `?probe=10` for a 10x probe on every input (on the BNC Adapter), `?probe_CH1=10` for one on that input (1, 10, 20, 100, 1000). The voltages are recorded, and a trigger's volts given, as they are at the probe's tip. The range stays the input's own: ±2.5 V is ±25 V at the tip of a 10x probe |
| Threshold | The device's own: there is none to set |
| Rate | A whole division of the device's clock (100 MHz on an Analog Discovery 2), the nearest to the rate asked for. A Digital Discovery takes 800 MS/s with `D0` to `D7`, 400 MS/s up to `D15`, 200 MS/s up to `D31` |
| Length of a one-shot | What the device's memory holds. It can share its memory out in several ways, and WireSkein picks one that holds the capture. More is refused with how many it holds |
| Stream | `--mode stream`, logic lines only: as long as the disk has room. What gets through depends on the computer and USB, some MS/s. Samples the computer was too late for are reported as lost |
| Trigger | One line's edge or level, or an edge of a voltage with its volts: `--trigger TX_V:rise:1.5`. Lines and voltages of one capture have the same trigger. `--pretrigger` keeps samples before it. A stream starts at once |
| Trigger from another device | An edge on the first trigger pin (Trigger 1, *T1*) starts the capture: `--trigger EXT:rise` or `EXT:fall`. It takes no channel and is not recorded. The pin has a level of its own, so no volts are given. With digital lines and voltages together, edges must leave a few milliseconds for both to be started; when they come too often, the capture fails and says so |

In the app the device is in the list of devices, and the ranges and probes are among *The device's settings*. Where the library is in a place of its own, give its directory or its file in the environment variable `WIRESKEIN_DWF`.

**How far it is checked**: against a stand-in library made from the library's header and Digilent's published examples, not yet with a real device or WaveForms itself. Please compare the first recording with what WaveForms shows.

## 11. Ikalogic, through ScanaStudio

`ikalogic:` (`crates/wireskein-sources/src/ikalogic.rs`) captures from an SP209, SP259, SP1000G or SQ series analyzer through the server of Ikalogic's ScanaStudio 6. Start ScanaStudio first, or its server alone (`scanastudio-server`, installed with it, for a computer without a screen). Nothing else is to be installed.

```bash
wireskein capture --list --source ikalogic
wireskein capture --source ikalogic: --channels SCL=CH1,SDA=CH2 --rate 25M --samples 1M --trigger SDA:fall --pretrigger 1000 -o i2c.wireskein
wireskein capture --source ikalogic:se254 --channels CH1,CH2 --rate 25M --samples 100k -o demo.wireskein
```

The last one is a demo device of ScanaStudio's own: it needs no hardware, and shows whether WireSkein reaches the server.

| | |
| --- | --- |
| Lines | By the names on the device, without their spaces: `CH1`, `CHB3` |
| Rate | One of the rates the device offers; another is refused with those there are |
| Length | What the device takes at most is asked of the server; more is refused. Samples come once the capture has ended: there is no streaming |
| Threshold | `--threshold` in volts. On a model with logic levels in steps, half of each level (0.9 V for 1.8 V logic). Without it, the device's default. It is the same for every line |
| Trigger | A rising or falling edge of one line. `--pretrigger` keeps up to nine tenths of the capture before it |
| Trigger from another device | On the models with a TRIG IN connector, an edge on it starts the capture: `--trigger EXT:rise` or `EXT:fall`. It takes no channel and is not recorded. Where the input's threshold can be set (ScanaStudio's server says so), give its volts too: `--trigger EXT:rise:1.5`; without them the capture is refused with that said. The input is the 100 kΩ one, not the 50 Ω one |

A capture is taken in a workspace (a tab of ScanaStudio's) made for it, which is closed afterwards. Workspaces of yours are not touched.

The server is looked for on this computer, at port 4911. For one elsewhere, write `?at=HOST:PORT` in the source or `HOST:PORT` in the environment variable `WIRESKEIN_SCANASTUDIO`. That server asks for no password: whoever reaches its port can use the device, so open it only to a network you trust.

**How far it is checked**: against a stand-in made from the protocol Ikalogic publishes (version 11, ScanaStudio 6.0.36), not yet with ScanaStudio itself or a device. A server of another version of the protocol is refused with a message that says so. Please compare the first recording with what ScanaStudio shows.

## 12. Power Profiler Kit II

`ppk2:` (`crates/wireskein-sources/src/ppk2.rs`) captures from Nordic's Power Profiler Kit II (PPK2): the current a board draws, 100 000 samples a second, and the eight lines of its logic port, all by one clock. It is a USB serial port, so nothing has to be installed. Close Nordic's Power Profiler app first: only one program can have it open.

```bash
wireskein capture --list --source ppk2
wireskein capture --source ppk2: --analog Current=I --channels BUSY=D0 --rate 100k --samples 1M -o sleep.wireskein
wireskein capture --source ppk2: --analog Current=I --analog-rate 1000 --mode stream --rate 100k --duration 1h --channels BUSY=D0 -o hour.wireskein
wireskein capture --source 'ppk2:?source_v=3.3' --analog Current=I --channels BUSY=D0 --rate 100k --samples 300k -o start.wireskein
```

**The board's supply.** The PPK2 either measures a supply that flows through it, or is the supply:

| | Wiring | Setting |
| --- | --- | --- |
| Measure (the default) | the board's own supply into VIN, out of VOUT to the board | none. The supply is let through, and stays on after the capture |
| Feed the board | VOUT to the board, nothing on VIN | `source_v`: 0.8 to 5.0 V. The voltage is on during the capture only; with `leave_on=true` it stays on |

Settings go after a `?` in the source, joined with `&`: `ppk2:SERIAL?source_v=3.3&leave_on=true`.

**A voltage the board does not take can destroy it.** WireSkein feeds a board only when `source_v` is given in the source or the app's form, and never takes the last one by itself. The device starts to measure before it switches the supply on, so what the board draws as it starts is in the recording.

| | |
| --- | --- |
| Lines | `I`, the current, given to `--analog`; `D0` to `D7`, given to `--channels`. The logic port needs the board's I/O voltage on its own VCC pin, or its lines read nothing |
| Rate | 100 kS/s, no other. `--analog-rate` gives fewer values of the current (a rate that divides 100 000), each the mean of its samples; the lines stay at 100 kS/s |
| Length | up to 60 million values of the current in one recording: 10 minutes at the full rate, 16 hours at 1000 a second |
| Range | from under 1 µA to 1 A, in five ranges the device changes by itself. The three readings after a change are not settled yet, and an average that follows the current is recorded for them, as Nordic's app shows it; `settle=false` keeps them as they are |

A trigger on a line is a software one (`--soft-trigger`, for example `BUSY:rise`): the device has none of its own.

**With a logic analyzer.** The PPK2's lines are too slow for a bus, but good for a flag. Let the board raise a GPIO while it does what you want to know the current of, wire it to `D0` and to the logic analyzer too, and the two recordings can be lined up by it.

**Losses.** Each sample carries a count up to 63, so a loss is seen, and the recording is cut there. A loss of exactly 64 samples, or a multiple of them, cannot be told.

**How far it is checked**: against a stand-in that sends known currents, not yet with a device. The first time, compare a reading with Nordic's app.

## 13. Meters: multimeters, supplies, loads

`meter:` (`crates/wireskein-sources/src/meter.rs`) records devices that give a reading now and then by a serial port: a multimeter, a bench supply, an electronic load. What a device says and how it is asked is a small text file, its **definition**. A device of a kind already known is added with such a file, without a program ([how to write one](extending.md#6-a-meter-of-your-own)). One that such a file cannot describe can still be read by a program of yours that prints its readings ([`readings:`](extending.md#7-readings-from-a-program-of-your-own)).

```bash
wireskein capture --source meter:xy-fz25@/dev/ttyUSB0 --samples 6000 -o load.wireskein
wireskein capture --source meter:owon-xdm@COM5 --analog Voltage --mode stream --rate 100 --duration 10m -o volts.wireskein
wireskein capture --source meter:rd6006@tcp:192.168.1.20:4001 --mode stream --rate 100 --duration 1h -o supply.wireskein
wireskein capture --source meter:./mine.toml@/dev/ttyUSB1 --samples 6000 -o mine.wireskein
```

The source is `meter:DEFINITION@PORT`. The port is a serial port, or `tcp:HOST:PORT` for one carried over the network (`ser2net`, a Wi-Fi serial bridge: the bytes as they are, not Modbus TCP).

| Definition | Device | Lines | A reading every |
| --- | --- | --- | --- |
| `xy-fz25` | XY-FZ25 and XY-FZ35 electronic loads | `Voltage`, `Current`, `Charge` | 1 s |
| `owon-xdm` | OWON XDM1041, XDM1241, XDM2041 | the quantity its knob is at: `Voltage`, `Voltage_AC`, `Current`, `Resistance` and so on | about 0.3 s |
| `metex-14` | multimeters of Metex, and those of other names that send the same 14 characters | the same | 1 s |
| `rd6006` | Riden RD6006 bench supply | `Voltage`, `Current`, `Power`, `Input` | 0.25 s |
| `ut61e` | UNI-T UT61E, by its RS-232 cable or one with a serial chip (not the HID cable, nor the UT61E+) | the quantity its knob is at | 0.5 s |
| `fs9721` | multimeters with the FS9721_LP3 chip: Voltcraft VC-820, UNI-T UT60E, TekPower TP4000ZC and others | the same, but no temperature | 0.5 s |
| `dtm0660` | multimeters with the DTM0660 chip: PeakTech 3415 and others | the same | 0.5 s |

- **A reading is held until the next one**, as on the device's own display. The recording has 100 values a second (`--rate`: up to 1000), so the time a reading came is kept to 10 ms. It does not make the device measure more often.
- **No reading, no value.** When none has come for three times as long as it should take, or the display showed over range (`OL`), the line has a gap.
- **Each quantity has its own line.** Turn the knob while it records and the next line goes on. Lines that were never measured are left out of the file.
- **The time of a reading** is when it came to this computer. The device measured it a little earlier, up to one interval. Beside a logic analyzer it shows which reading belongs to which second, not which one belongs to a pulse.
- **Alarms** a definition knows (the load's `OCP`, `LVP` and so on) are kept in the recording's facts with their time.
- Settings go after a `?`: `?baud=600` for a device set to another speed, `?unit=7` for a Modbus device's address.

Ports are not searched: a serial port does not say what is connected to it, so none is opened to find out. `--source` with a definition but no port says what is missing.

**XY-FZ25 and XY-FZ35.** Connect the serial pins on the board (3.3 V, 9600 baud) through a USB serial adapter. The definition turns the sending of readings on and off, never the load. Some units, those sold on amazon.co.jp among them, are reported to speak another protocol that is not written down anywhere. With those the capture ends with an error that shows what came.

**How far it is checked**: against stand-ins that say what the documents say, not yet with a device. The first time, compare a reading with the display.

## 14. A report received

A [report](device-report.md) sent by someone whose device could not be used (`--report`, or one kept by itself) holds what was said to and by the device. A fault with a device that is not here is put right from it.

1. **Read it.** `python tools/device_report.py show report.zip` prints the error and what was said around it. A report is a file from a stranger: read it with this tool rather than unpacking it.
2. **Have the same failure.** `python tools/device_report.py replay report.zip` stands in for the device on `127.0.0.1` and gives the same answers to the same questions. Capture from the `--source` it prints, and it fails as it did. A question that is not in the report is printed. After a correction those are what nobody knows the device's answer to: it has to be tried again by its owner.
3. **Put it right, and keep it as a test.** Add the report's answers to the stand-in's tests (the `*_tests.rs` in `crates/wireskein-sources/src/`), only after the sender has agreed to have them published.

| Kind | What the report holds | To have it again |
| --- | --- | --- |
| `scope:`, `ppk2:`, `meter:`, `readings:` | The bytes sent, and those that came | `replay` (for `meter:`, put the name of the report's definition for the `DEFINITION` it prints) |
| `picoscope:`, `digilent:` | The functions called, their arguments, what they wrote and gave, the samples read, where the library was looked for | Have the tests' stand-in give those values |
| `saleae:`, `ikalogic:` | The messages to and from the maker's server | The same |
| `sigrok:` | The commands run, their output and messages | A stand-in `sigrok-cli` with that output |
| `oep:` | The frames of requests and answers (not a stream's data) | The same |

One made with `--report` holds every byte that came, up to 64 MB. One kept by itself holds the first 1024 bytes of each answer, and `replay` fills the rest with zeros.

**A new driver** hands what it says to `wireskein_capture::talk` (`sent`, `came`, `call`, `note`). `Transport::noted("kind")` does it for a serial port or TCP, and `Args` in `library.rs` for the functions of a library. Give a serial number to `talk::secret` where it becomes known, or it stays in the report. Keeping a report when a device fails is `Registry`'s work.
