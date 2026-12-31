# When a device cannot be used: sending a report

[日本語](device-report.ja.md)

Only OEP probes and FX2 boards have been tried for real with WireSkein. The other devices it supports are tested against stand-ins, made from their makers' documents for the most part. If yours does not work, please send a **report**: a file with what WireSkein and the device said to each other. With it the cause can be found and put right by someone who does not have the device.

## 1. What to do

1. **Check first.** See whether it is one of the usual causes in the [table](#2-what-to-check-first) below.
2. **Make a report.** Run the same capture again with `--report`.

   ```bash
   wireskein capture --source picoscope: --analog TX=A --rate 1M --samples 5k -o first.wireskein --report report.zip
   ```

   If the device is not found, add it to the command that lists devices.

   ```bash
   wireskein capture --list --source picoscope --report report.zip
   ```

3. **Send it.** Open the issue form [*A device does not work*](https://github.com/Open-Embedded-Probe/wireskein/issues/new?template=device.yml) and attach `report.zip`. Anyone can read an issue, so look at [what is in the report](#3-what-is-in-a-report) before you send it.

Without `--report`, WireSkein still keeps a report by itself when talking to a device fails. Where it is, is said below the error, in the app too. If the failure does not happen again, send that one.

**If it captures but the values are wrong** (volts ten times off, lines in another order, times that do not match), capture again with `--report` and send that. In the app, press *Save what the device said…* below the result of the capture. Say too what the right values are, as the device's own screen or the maker's application shows them.

**If it works**, that is worth telling as well: the model, and what you compared (volts, times, the order of the lines).

## 2. What to check first

| Device | Check |
| --- | --- |
| Any | The USB cable and the power supply. Does it work with the maker's application? If so, was that closed before you tried? |
| `picoscope:` | The 64-bit [PicoSDK](https://www.picotech.com/downloads) is installed (it is not the PicoScope application). For `C` and `D` of a model with four channels, its own power supply is connected |
| `digilent:` | WaveForms is installed |
| `scope:` on the network | Remote control over the LAN is on. The IP address is the one on its screen. It is on the same network as the computer |
| `scope:usb` | On Windows and macOS a VISA library is installed. On Linux you may open `/dev/usbtmc0` ([oscilloscopes](devices.md#8-oscilloscopes-on-the-network-or-on-usb)) |
| `saleae:`, `ikalogic:` | The maker's application is running (these two are captured through it) |
| `sigrok:` | `sigrok-cli --scan` finds it |
| `ppk2:`, `meter:` | The port's name and speed are right. On Linux you may open the serial port |

How each is used is in [adding a capture device](devices.md), sections 7 to 13.

## 3. What is in a report

A report is a zip file. Unpack it and open `report.txt` to read it.

| File | What it holds |
| --- | --- |
| `report.txt` | WireSkein's version, the operating system, the command, the error, and what was said to and by the device |
| `report.json`, `talk.jsonl` | The same for a program to read |
| `data/` | Long data the device sent (with `--report`) |

What was said is: the commands sent to the device and its answers, the functions of the maker's library that were called and what they gave, and where files were looked for.

**Replaced by other characters**: the device's serial number, the place of your home folder, your user name, your computer's name.

**Left as it is**: the device's model and firmware version, the names you gave to lines and files, an oscilloscope's IP address. With `--report`, **the captured signal itself** is in it too. If the lines carry something others must not see, capture another signal. A report kept by itself, or saved from the app, holds only the first 1024 bytes of each answer: the beginning of the signal.

Only names and numbers WireSkein recognised are replaced. Read `report.txt` once before you send it.

## 4. What to write in the issue

Fill in the form, in English or Japanese:

- the device's maker and model;
- what you did and what happened. If values are wrong, the right ones and how you know them;
- whether it works with the maker's application.

You will be told in the issue when a corrected version is there. Only you can try it on that device, so trying once more is a great help.

## 5. If something else goes wrong

- **It hung, or WireSkein ended with it.** With `--report report.zip`, a half-written `report.zip.txt` is left in the same place. Send that. In this file **nothing is replaced**: take out serial numbers and the like yourself.
- **Where the reports kept by themselves are.** In `reports` in WireSkein's settings folder: `~/.config/wireskein/reports` on Linux, `~/Library/Application Support/wireskein/reports` on macOS, `%APPDATA%\wireskein\reports` on Windows. The newest 10 are kept.
- **You want none kept.** Set the environment variable `WIRESKEIN_REPORTS` to `off`. With the name of a folder they are kept there. WireSkein never sends a report anywhere by itself.

How a device is stood in for from a report, and put right, is in [adding a capture device, section 14](devices.md#14-a-report-received).
