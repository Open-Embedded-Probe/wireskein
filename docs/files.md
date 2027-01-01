# Recordings as files: reading, writing, converting

[日本語](files.ja.md)

For those who handle recordings outside the app: converting them, adding notes, lining two up, and reading or making one in Python. The app does most of it too ([Using the app](app.md)). Every key of the format is in [the file format](wireskein-format.md).

| To | Section |
| --- | --- |
| See what a file holds, add a note or a file to it | [§1](#1-what-a-file-holds-and-what-goes-with-it) |
| Convert, or keep a part | [§2](#2-converting) |
| Line up two recordings, or a voltage and the logic | [§3](#3-lining-up) |
| Read and write in Python | [§4](#4-in-python) |

## 1. What a file holds, and what goes with it

A `.wireskein` is a zip. It holds the lines' samples, and what belongs to them: notes, attached files, markers, what was read. Each line keeps its own rate, and only the samples that were taken are in it. A tool tells the file by its content, not by its name.

```sh
wireskein info c.wireskein                                  # channels and rates, metadata, attachments, notes
wireskein states c.wireskein --pin PB6                      # each line as levels, waves and the odd pulses between
wireskein note c.wireskein "re-captured after reflow"
wireskein attach c.wireskein setup.txt --text "10k pull-ups on SDA/SCL"
wireskein attach c.wireskein scope.png scope.png            # any file
```

- **Notes** are a log: each call adds one, with its time. None is changed afterwards.
- **Attached files** have a name. A name already taken is refused; `--replace` puts the new file in its place.
- A note or a new file is added at the end of the recording, so it is quick on a long one too.

## 2. Converting

The format written follows the extension:

```sh
wireskein convert c0001.wireskein c0001.sr     # for PulseView: one rate, slow channels repeated
wireskein convert c0001.sr c0001.wireskein     # back: channels get their real rate again
wireskein convert c0001.wireskein c0001.vcd    # GTKWave etc.: only the changes, each channel at its own rate
wireskein convert c0001.wireskein c0001.csv    # a table: a row for each change
wireskein convert saleae.vcd s.wireskein       # a VCD from elsewhere: the tick is the common divisor of its times
wireskein convert long.sr part.wireskein --from 0.1 --to 0.5   # an excerpt, seconds from the start (meta.excerpt)
```

- **`.sr`** has one rate for all lines. A slower line is repeated up to the fastest rate, and in PulseView the repeated samples look like real ones. The real rates, the notes and the attached files go along in entries sigrok ignores, and WireSkein reads them back.
- **`.vcd`** and **`.csv`** have no room for notes and attached files: `convert` says what was left out.
- A long `.sr` is converted a block at a time, so its length does not matter to the memory.

What each format keeps, in detail: [the file format](wireskein-format.md#6-relation-to-other-formats).

## 3. Lining up

### 3.1 A voltage and the logic of one recording

A probe starts its ADC and its logic capture together, but not to the microsecond, and the ADC may run a little fast or slow. Where one signal is on a logic line and on an analog line, `align` finds the offset and the scale from its edges:

```sh
wireskein align m.wireskein --reference SYNC --via SYNC_A --threshold 1.0,2.3 --save
# SYNC_A against SYNC: start +197.890 us, scale +1490.7 ppm, 166/166 edges matched, residual 5.665 us
```

`--save` keeps the result in the file (`attach/alignment.json`), where the app and the other commands find it. The samples and the times recorded are not changed.

A signal that repeats evenly fits at more than one place when the start may be off by more than its period. Give `--max-offset`, or use a signal with pulses that are not even.

### 3.2 Two recordings

Two recordings taken at the same time line up by a signal both of them have:

```sh
wireskein align B.wireskein --to A.wireskein --reference SYNC --via SYNC --save
# B.wireskein onto A.wireskein: tick 0 at +3699.999 us, clock -79.98 +- 0.02 ppm, 264/264 edges matched, residual 0.031 us
```

The result goes into B. Opened under A in the app (*With another recording…*, [§5.8](app.md#58-comparing-with-another-recording)), B's lines are then drawn on A's time. In Python, `wireskein.align.between()` gives the same.

`capture` can also take several devices at once, lined up by the computer's clock; `align --move` shifts one afterwards ([Capturing well](capturing.md#6-several-devices-at-the-same-time)).

## 4. In Python

`wireskein.capture` reads and writes recordings with the standard library alone (numpy only to turn a line into its changes).

### 4.1 Reading

```python
from wireskein import capture as wc

cap = wc.read("c.wireskein")                                     # or a .sr, a .vcd, a .csv; what was lost is in cap.lost
initial, edges = cap.parts[0].channel("PA5").changes()           # ticks from the part's tick 0
seconds = [t / float(cap.tick_hz) for t in edges]
```

To read what is *on* the lines, have the file analysed:

```python
from wireskein.decode import analyze_file

doc = analyze_file("c.wireskein")                                # the document `wireskein analyze` writes
for c in doc["parts"][0]["claims"]:
    print(c["protocol"], c["verdict"], c["roles"])
```

### 4.2 Writing logic

```python
from wireskein import capture as wc

part = wc.Part(n, [
    wc.Channel("PA5", wc.pack(pa5_samples), n),                 # samples: one byte per sample, 0 or 1
    wc.Channel("PB0", wc.pack(pb0_samples), n // 32, step=32),  # a channel kept at 1/32 of the rate
])
wc.write("c.wireskein", wc.Capture(100_000_000, [part]))         # the rate in Hz, and the parts
channels = wc.from_interleaved(data, ["PA5", "PA7"], width=8)    # a device's stream: width bits per sample, bit k = channel k
```

Where a line was sampled less often than the others, say so with `step`. Do not repeat its samples to fill the gaps: a reader is then told of times nobody looked at.

### 4.3 Writing voltages

Each analog line has its own rate and start (`t0_ticks`), so an ADC whose rate is no whole part of the logic's keeps its true times:

```python
from fractions import Fraction
from wireskein import capture as wc

wc.write("m.wireskein", wc.Capture(20_000_000, [wc.Part(n, [
    wc.Channel("CLK", wc.pack(clk_samples), n),
    wc.analog_volts("SINE", volts, 1_000_000),                     # volts, as they are
    wc.analog_raw("VBUS", raw_values, Fraction(80_000_000, 1667), width=16, value_bits=12, zero=0, scale_nv=805_860,
                  pin=22, attenuation_db=12),                      # an ADC's numbers, and how they become volts
])], meta={"probe": {"chip": "ESP32-P4"}}))
```

Keep an ADC's numbers raw where you can: `zero` and `scale_nv` (nanovolts a step) turn them into volts, and how they were taken (the pin, the attenuation, the reference) goes along for whoever asks later.

### 4.4 Notes and attached files

```python
wc.attach("c.wireskein", "probe.json", {"fw": "1.2", "plan": plan})   # dict / list -> JSON, str -> text, bytes as is
wc.note("c.wireskein", "PA5 looked noisy; shorter wire next time")
wc.attachments("c.wireskein"), wc.notes("c.wireskein")
```

A recorded test run takes the same lines and files: `rec.capture(t, tick_hz, channels=[...], attachments={...})` ([Testing with captures](capture-test-guide.md#2-making-a-run)).
