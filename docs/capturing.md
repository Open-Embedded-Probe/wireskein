# Capturing well

[日本語](capturing.ja.md)

What WireSkein reads is only as good as the capture. When a bus does not read well, the cause is nearly always one
of two: the sample rate is too low for the clock (§2), or the lines carry noise (§3). They call for different
remedies, and the analysis tells which one it is.

## In short

1. **Join the grounds**: the probe's GND to the circuit's, near the signals.
2. **Take the rate from the table**: ten times the clock's frequency at least and twenty to be sure; for a UART, five
   times the baud and ten.

   | Signal | At least | To be sure |
   | --- | --- | --- |
   | UART 9600 | 50 kS/s | 100 kS/s |
   | UART 115200 | 600 kS/s | 1.2 MS/s |
   | UART 1 Mbaud | 5 MS/s | 10 MS/s |
   | I2C 100 kHz | 1 MS/s | 2 MS/s |
   | I2C 400 kHz (its high is short) | 8 MS/s | 16 MS/s |
   | SPI 1 MHz | 10 MS/s | 20 MS/s |
   | SPI 10 MHz | 100 MS/s | 200 MS/s |
   | SWD 4 MHz | 40 MS/s | 80 MS/s |
   | WS2812B (its short high is 0.35 µs) | 15 MS/s | 30 MS/s |
3. **Name the lines** by what they are (`--channels TX=D0,RX=D1`): every result uses the names.
4. **Begin before the traffic does**: the idle line before it tells a bus's start for certain.
5. **Capture, then see what the analysis says of the capture**: `speed:` means a rate too low, `noise:` the wiring.

The table takes a clock high for half of its period unless it says so; one whose high is much shorter than its low wants
more (§2). "5 to 10 times the clock" is often said too, and is enough to read what a bus says; the table has 10 to 20
times, so that times can be measured as well. The rest of this page says where the numbers come from and what to do when a bus still does not read.

## 1. The flow

1. **Capture, then decode or analyze.** After each bus, `decode` and `analyze` print how it read, on stderr:

   ```
   rvswd(clk=SWCLK, dio=SWDIO): 1736 frames read, 1323 ok, 404 unanswered, 33 with a lost clock restored
     speed: 1110 frames at a clock too fast for 50 MS/s (period 100 ns, high 20 ns, low 80 ns): ...
            capture at 250 MS/s at least, 500 MS/s best
       10 MHz (high 20 ns, low 80 ns): 427 frames, ticks 6162091..8073310, too fast
       0.325 MHz (high 1020 ns, low 2060 ns): 404 frames, ticks 2978224..10420978
     noise: 1.8% of the clock's changes are glitches, 3.6% of SWDIO's are ringing (...)
   ```

   The same is in the document: each bus's `reading`, `clock_speeds` and `undersampled`
   ([analysis-format](analysis-format.md) §3.1); each frame carries its clock (`period_ns`, `high_ns`).
2. **`speed:`** — capture again faster (§2): up to the probe's limit, at least the rate given.
3. **`noise:`** — look at the wiring (§3). The analysis reads past what it can (§4), but a cleaner capture reads
   more, and surely.
4. **Still short of the rate** (the probe's limit is below it): what can be read is read, frames a clock short only
   where that leaves one reading (`restored`); the rest stays unread, never guessed.

## 2. Speed

What a rate is enough for depends on **T, the shortest length the question looks at**:

- decoding a bus: the clock's shorter half (high or low) where it runs fastest, or a bit. A debugger's clock is often
  far from even (a WCH-LinkE at 10 MHz: high 20-25 ns, low 75-80 ns), so it is the half, not the frequency.
- a time a check bounds (a setup, a hold, a delay, a pulse's width): that time, or its tolerance.
- spikes (the `i2c` check's `spike_max_s`, 50 ns): the shortest pulse to tell.

Count the samples in T. Measured on synthetic captures (`eval/rates.py`: 100 each at a random phase of the sample grid,
read through the checks a test uses):

| Samples in T | What holds |
| --- | --- |
| under 1 | A pulse of T may fall between two samples, or show a whole sample long: at half a sample, none of 100 was told right |
| 2 to 4 | Clean lines decode (I2C, SPI, UART: all 100 from 2). With edges jittering by T/20, readings fail: UART 70 of 100 at 2, 92 at 3, 99 at 4; I2C 57 at 2, 79 at 2.5. A time is sure to 1 / k of T: 48 % of T at 2, 25 % at 4 |
| **5: the least** | Every reading held, with the jitter too; a time is sure to 19 % of T. Checks answer from here (capture-test-guide §4.11) |
| **10: the norm** | A time to 9 % of T |
| 20: plenty | A time to 4.5 % of T |

So capture at **10 / T, at least 5 / T**; 20 / T is plenty. Several questions on one capture: the shortest T sets the
rate. A slower capture is still read as far as it goes, and every check still made; what was read under 5 samples
is told (the notice `under_rate`, with the rate to take), never passed silently. `decode` and `analyze` say the same of a clock (`speed:`, `undersampled` with
`least_rate_hz` and `best_rate_hz`).

Spikes need their own T. I2C at 100 kHz with three pulses of 20 ns on each line, read through the check's spike filter
(50 ns): at 5 to 20 MS/s 83 to 87 of 100 read right (a pulse seen a whole sample long is taken for the signal), at
40 MS/s and over all 100. The bus itself (halves of 5 us) needs only 1 MS/s; the spikes ask for 100 MS/s (5 / 50 ns).
A probe's glitch filter (`glitch_filter_ns`, the ESP32-P4's: the pin's fixed 25 ns) drops spikes shorter than its
width, and so hides them: spikes are told only above the filter's width. It does nothing for a slow edge's wobble.
The probe's input hysteresis (`input_hysteresis`, off by default, `meta.probe.input_hysteresis`) steadies a slow
edge: through 45 kOhm pull-ups it brought SCL's changes from 1108-1142 to 1008-1014 for 1000 clock edges. It raises
the threshold a short high must cross, though, so a short real pulse may not show at all (twice as many clocks went
uncaptured with it): turn it on where a wobbling edge misleads a trigger. The analysis reads I2C right either way
(below). Older ESP32-P4 firmware had a flex
glitch filter that locked up or oscillated on slow, noisy edges, leaving SCL silent from some point on or swinging a
million times; the analysis tells a line that stops or oscillates (`reading.stopped`, `oscillating`) in such
captures.

**I2C through weak pull-ups.** A released line takes long to rise through a weak pull-up (about 5 us through
45 kOhm), and a controller counts its high from releasing SCL, so a clock can be on the line for a moment only (20-40
ns), or shorter than a sample and not in the capture at all; the devices on the bus still take it as a clock. The
analysis keeps such a clipped clock (an SCL high between whole lows), and restores one that is not captured where
one reading is left (`clock_restored`, `restored` on the transaction). Checked against the waveform the transactions
must have made (`eval/i2c_vs_truth.py`, 1200 transactions of oep's CH32H417 captures at 20-100 MS/s, with and without
hysteresis and the pin's filter), 1172 read exactly right; as sampled, 0 to 38 of each 50 showed the right changes.
A stronger pull-up (a few kOhm) is still the cure for the bus itself. **Take slow I2C with neither a glitch filter
nor hysteresis**: a clock clipped to 10-70 ns is about as short as the filter's 25 ns, and a filter can drop it
(with the pin's filter, 48 and 49 of 50 read exactly right at 100 and 50 MS/s, against 50 and 50 without), and
hysteresis leaves more of them uncaptured (at 50 and 100 MS/s, 6 and 8 restored with it, 2 and 4 without). Even at
20 kHz, 45 to 47 of some 500 clocks were clipped to 10-70 ns; 48 to 50 of 50 transactions read right.

Measured on a WCH-LinkE at its fastest (highs of 20-25 ns): at 50 MS/s a third of its frames lost a clock, at
100 MS/s some still did, at 160 MS/s (3 to 4 samples) none, and that is still under the least: told.

- **A debugger changes speed on the way.** A LinkE connects at 0.33 MHz and reads at 10 MHz: the start may read well
  and the rest not. `clock_speeds` gives each speed with where its frames are.
- **Rate the probe up.** Many probes go faster with fewer channels: take only the bus's lines (and a ground).
- **A clock or a fast line at every sample.** A reduced mode (`sample`, `any_high`, ... at D) is for slow lines
  beside a fast bus, never for its clock ([wireskein-format](wireskein-format.md) §4.5).
- **A long capture at a high rate** is no problem for the analysis ([long captures](long-captures.md)).

## 3. Noise

Noise is pulses that are no signal: a sample or two on a line, at edges or anywhere. The analysis counts two kinds
(`reading`), where they cannot be signal, and judges by their share of the line's changes (`glitch_share`,
`ringing_share`; over 1 % is told as `noise:`), since a count grows with the capture's length:

| Seen | What | Usual causes |
| --- | --- | --- |
| `glitches` | The clock's pulses of a sample where the clock runs slow enough that no half of it is that short | A reflection; a neighbouring line's edge picked up; a ground far away |
| `ringing` | A data line's pulses under 3 samples at a clock slow enough that no bit is that short | A reflection at the edges; a target and a host both driving at a turnaround |

The usual causes, and what to do:

- **Ground far away.** Each signal's current returns through ground; a long ground lead makes a loop that turns every
  edge into a spike. Take ground **at the tap**, as close to the signals as can be: a ground wire beside each signal
  (or every other wire of a ribbon), not one ground clip a hand away.
- **A neighbouring line picked up (crosstalk).** Wires side by side couple: a fast data edge shows on the clock. Keep
  the clock apart from data, or a ground wire between them; shorter wires; twisted pairs (signal with ground).
- **Reflection.** A wire long enough that the trip there and back is not short beside the edge (from a few cm for edges of 1 ns) reflects at an end it does not match, and the
  line rings after each edge. Tap near the receiver (the target's pin), keep wires short; a series resistor
  (22-100 ohms) at the driver damps it, where the design allows.
- **A floating or slow line.** An input left floating trembles; an open-drain line (I2C) rising slowly through the
  threshold may cross it more than once (told as `slow_edge`; a slow rise can also leave a whole high under the
  probe's threshold, which nothing reads back). Pull it up or down; a stronger pull-up for a faster rise. A line
  nothing to do with the bus: leave it out ([long captures](long-captures.md) §5).
- **The threshold.** A probe's logic threshold should sit midway in the signal's swing (1.8 V logic read with a 3.3 V
  threshold crosses it late and noisily).

## 4. What the analysis does

Nothing it does is a guess: each is told where it was done, and anything else is left unread.

| Seen | Done | Told |
| --- | --- | --- |
| Ringing on data at a slow clock | Read as it settles | `ringing` |
| Glitch clocks in a frame of a length no form has | Dropped when that gives a known length and the checks hold | `repaired` (the ticks) |
| A clock lost between samples (a frame a clock short) | Restored only where every likely place gives the same bits and they pass the checks | `restored` (the tick), `undersampled` |
| A clock too fast for the rate | — | `undersampled`, `clock_speeds` |
| I2C: a pulse shorter than 50 ns (t_SP), but an SCL high where a clock is due with whole lows around it (a clock a slow rise clipped short: kept); an edge crossing the threshold more than once within a third of SCL's half and 1000 ns (t_r; from 5 MS/s) | Left out; read as one at its last change, as an I2C input does (its spike filter, its hysteresis) | `params.deglitch: i2c_input`; the `i2c` check's `bus_glitch`, `slow_edge` |
| A lone line's or a pair's pulses far shorter than its usual runs (spikes, bounces at its edges), for the pulse-width protocols (CEC, S/PDIF, DALI, DCC, SENT, J1850, SWIM, USB PD, DHT, Wiegand, USB, cJTAG) | Read as it is and with pulses under a quarter of its median run (2-64 samples) left out; the reading that holds wins | `params.deglitch` (the width left out, in samples) |
| Activity no frame reads | — | `uninterpreted` |

On 4 KiB flashed by a LinkE at 50 MS/s, 3026 frames were a clock short and 174 of them were restored so, each one as a
160 MS/s capture of the same writes reads it; restoring at the most likely place alone misread 15 % of them. Capture fast enough instead.

## 5. A trigger decided on the host

A device's own trigger is an edge or a level on one line. A device that **streams** sends every sample to the host,
so the host can look for more and keep only the samples around what it finds: a **software trigger**
(`--soft-trigger`). It works for every device that streams (the demo device, an OEP probe's stream), with nothing
of the device's own; a device that keeps its samples in its memory has no stream to look at, and is refused.

```
wireskein-rs capture --source demo:?lines=8 --channels A=D3,B=D6 --rate 1M \
    --soft-trigger 'A=rise,B=1' --pretrigger 20us --post 100 --segments 3 --duration 10s -o t.wireskein
wireskein capture --source oep:oep://30eda0123456 --channels RX=GPIO30 --rate 10M \
    --soft-trigger 'uart(RX,115200)=0x55' --pretrigger 1ms --post 5ms -o byte.wireskein
```

**What it looks for** (the spec):

| Spec | Where it triggers |
| --- | --- |
| `A=rise,B=1` | A pattern over lines, as the pattern search finds it: each term `LINE=0`, `1`, `x`, `rise`, `fall` or `edge`. With an edge, where every edge asked for comes with the levels asked for; levels alone, where the lines become as asked |
| `A=fall,pulse(A)>10us` | A width: `pulse(LINE)>T`, `<T` or `=T..T` (the pulse of the line that ends at the hit: falling, a high pulse), `gap>T` (the time since the last change on the pattern's lines), `period(LINE)>T` (the line's period that ends at the hit: from its edge of the same direction before) |
| `A=0,idle>5ms` | A dropout: the pattern's lines (every line when it names none) still for longer than T, at the levels asked all the while; it triggers T after their last change, not waiting for the next one (levels only, `>` only) |
| `A=rise; B=fall,within=5us` | Stages one after another (`;`): each stage's hit after the one before, within its time when it has one (`within=T`). A newer hit of the first stage while the second is awaited starts it again from there; a stage whose time runs out starts it over |
| `uart(RX,115200)=0x55` | A UART byte at its stop bit (LSB first, idle high; `uart(RX,9600,7e1,inv)` for other framing or an inverted line) |
| `i2c(SCL,SDA)=0x50/w` | An I2C address after a start, at its acknowledge clock (`/r`, `/w`: the R/W bit; none: either) |
| `spi(CLK,MOSI,CS)=0xa5` | An SPI word shifted in on its clock's sampling edge while CS is low, at its last clock (`mode=0..3`, `bits=N`, `lsb`; words counted from each transfer's start: CS, or a pause in the clock without one) |

A value is `0x55`, `85` or `'U'`; `V&MASK` compares some bits only (`0x40&0xf0`). Times are `ns`, `us`, `ms` or `s`.
A decoded value is read by the same decoders as the analysis (`decode` and the apps' decode with the roles given), so
it is found where a decode of the recording reads it. The bus is read when it rests (or every few thousand changes,
or every 50 ms), with its items before: a trigger comes a little after its samples (the ring keeps them). The
condition's settings (the UART's baud and `8n1`, the SPI's mode and bits) are the decoders' settings as a spec's are:
the bus is read under them however little came before, so the stream's very first byte, word or address fires.
The lines are the names the capture records (`--channels NAME=ID`).

**What it keeps**: for each trigger, `--pretrigger` before it and `--post` after it (samples, or a time: `20us`); or
`--samples` in all with the pretrigger in it. `--segments K` windows (1 by default; `0`: until `--duration` or a
stop), the next one looked for after the last one's end. `--duration` is then the longest it runs: the capture ends
when its windows are taken. Without it the wait has no end but a trigger or Ctrl-C (what was taken till then is
written). Each window is a part of the recording (`layout: "segments"`), at its place in the stream
(`tick0`), its trigger in the part's ticks (`meta.trigger_tick`); a window that the end or a stop cut short is kept
and marked (`meta.cut_short`). The capture's `meta.soft_trigger` records the spec, the window, how many samples were
evaluated and skipped, the triggers found and kept, and that the trigger was the host's (`software: true`).

**It never costs data.** The samples before a trigger wait in a ring of bounded bytes (64 MiB), the evaluator runs
on a thread of its own and is never waited for. When it is slower than the stream (a fast rate, a busy host), the
ring lets go of what it had not reached yet: those samples are **not evaluated** (`skipped_samples`, a note on
stderr), never lost - the stream is put together and checked for losses as any stream. A pretrigger takes at most half
the ring (so many samples of so many lines; more is refused before anything starts). A pattern costs a few
operations a change of its lines: lines that change every sample at tens of MS/s may outrun it; a decoder is the
same.

Python: `sources.Request(..., mode="stream", soft_trigger={"spec": "A=rise,B=1", "pretrigger": 20, "post": 100,
"count": 3})` (`"20us"` for a time; `count` None: until `duration_s` or a stop). The desktop app: *Capture* in
stream mode, *More settings*, *Software trigger*: a pattern with the pattern search's pieces (or taken from it), a decoded value, or a
spec written.

**Trigger now**: while a capture waits for its trigger, *Trigger now* in *Capture* (the command
`capture.force`) takes its samples from where it is, as if the trigger came there: a software trigger opens a window
at the newest sample (counted in `meta.soft_trigger.forced`); a device's own trigger where the device can
(`force_trigger` in its caps' extra: the demo device's memory type, and an OEP probe whose capture declares the
op force: a one-shot, the segment a repeat waits for, and an analog capture's group event). In code:
`Ctl::force_trigger`.

**A ring** (the spec `end`): nothing is looked for while the stream runs; when it ends (its `--duration`, or a stop)
one window of the last `--pretrigger` samples is kept, its trigger (`meta.trigger_tick`) at the end - the last
seconds before whatever made you stop. `wireskein-rs capture ... --soft-trigger end --pretrigger 5s` (no
`--duration`: until stopped). The ring holds that much in memory (half of a 64 MiB ring from the CLI, so many samples of so many lines;
Python's `ring_bytes` for more; the desktop app sizes it from the length). The desktop app's *Capture* has it as the mode *Ring (the last kept)*: a stream until
stopped of which the length asked is kept. While it runs the stream is drawn as it comes, as a stream's (a watcher, `Ctl::watching`, is told the stream, not the window); when it stops the recording is the window kept. Over the stream a line marks where the window would start if stopped now (its last length's worth), and what would go before it is shaded, on the waveform and on the overview above it (`Session::ring_kept`, `Scene::ring_kept`, `Overview::ring_kept`).

## 6. Several devices at the same time

One recording holds what one device took. To see a board's current beside its buses, take both at once: give each device its own options, with `--and` between them.

```sh
wireskein capture --source oep:oep://30eda0123456 --channels SCL=GPIO1,SDA=GPIO2,BUSY=GPIO3 --rate 10M --samples 20M -o run.wireskein \
  --and --source "ppk2:?source_v=3.3" --analog Current=I --channels BUSY=D0 --rate 100k --mode stream
```

- **All are opened first, then started together.** One that does not open stops the command before anything is taken.
- **Each device has its own file.** The second one here is `run.ppk2.wireskein`; `-o` after its `--and` names it otherwise.
- **A stream without `--duration` runs until the others are done.** At least one device must end by itself.
- **One that fails does not take the others with it.** Their recordings are written, and the command exits with 1.

The later files are lined up onto the first by the computer's clock, and the result is kept in them (`attach/alignment.json`). The command says how far off it may be:

```
run.ppk2.wireskein onto run.wireskein: tick 0 at -1874.210 us, by this computer's clock, to +-2310.500 us
```

A computer's clock is good to a few milliseconds here on a quiet computer, tens of them on a busy one: it sees when a device was told to start and when its samples came, not when it started. That is enough to see which transfer a rise in current belongs to when they are far apart, not when they are microseconds apart. To put it right afterwards, from the nearest to the roughest:

| How | Command | Good to |
| --- | --- | --- |
| **A signal wired to both** (a pin the board raises: `BUSY` above) | `align run.ppk2.wireskein --to run.wireskein --reference BUSY --via BUSY --save` | a sample of the slower device |
| **A signal on one, its effect on the other** (the current rises as `BUSY` does) | the same with `--via Current --threshold 0.02` (amperes) | as sharp as the rise is |
| **By eye** (a peak in both) | `align run.ppk2.wireskein --to run.wireskein --move -1.2ms --save` | what you can see |

`--move` shifts the whole recording from where it is now, `--offset` puts its start at a time of the other's, and `--clock` goes back to the clock. No sample is changed: only the alignment is written again.

The desktop app does it too, with devices kept as presets ([the app](app.md) §3.3).

From Python, the same with `capture_together`: a device's source, its request and its file each.

```python
from wireskein import sources

buses = sources.Request([("SCL", "GPIO1"), ("SDA", "GPIO2")], rate_hz=10_000_000, samples=20_000_000)
current = sources.Request([("BUSY", "D0")], 100_000, 0, mode="stream", duration_s=sources.UNTIL_THE_OTHERS,
                          analog=[("Current", "I", None)])
sources.capture_together([("oep:oep://30eda0123456", buses, "run.wireskein"),
                          ("ppk2:?source_v=3.3", current, "run.ppk2.wireskein")])
```

Open the first file in the desktop app, and the recordings of the other devices beside it come with it, all of them under the first on the same time axis. The band with a recording's name can be dragged to line it up, and Ctrl+S keeps that in its file. Those shown are the files whose name begins with the first one's (`run.ppk2.wireskein` for `run.wireskein`). Where one was given another name with `-o`, and in the web app, open or drop all the files together, and they are shown the same way.

## 7. Still read wrongly: send the recording

Where the rate is enough and the lines are clean, and a bus is still not found, taken for another or read with wrong contents, the fault is WireSkein's. The recording is what mends it.

1. **Cut out the part that matters.** A second or less, and only the lines of the bus:

   ```sh
   wireskein convert whole.wireskein part.wireskein --from 0.1 --to 0.5 --pins SCL,SDA
   wireskein summary part.wireskein        # is it still read wrongly?
   ```

   In the app: select the range, then *More ▾* → *Keep the range only*, and save under another name.
2. **Look at what goes along.** The lines' names and the notes are in the file (`wireskein info part.wireskein`), and so is everything that was sent on the lines. Record something else where that is not for others to see.
3. **Send it.** Open the issue form [*A recording is read wrongly*](https://github.com/Open-Embedded-Probe/wireskein/issues/new?template=reading.yml). GitHub does not take a `.wireskein`: add `.zip` to its name, as it is a zip inside. Say what is really on the lines, as far as you know.

Until it is mended, name the bus and its lines yourself: *Add a bus* in the app, `--hint 'i2c(SCL,SDA)'` on the command line.

## 7. Still read wrongly: send the recording

Where the rate is enough and the lines are clean, and a bus is still not found, taken for another or read with wrong contents, the fault is WireSkein's. The recording is what mends it.

1. **Cut out the part that matters.** A second or less, and only the lines of the bus:

   ```sh
   wireskein convert whole.wireskein part.wireskein --from 0.1 --to 0.5 --pins SCL,SDA
   wireskein summary part.wireskein        # is it still read wrongly?
   ```

   In the app: select the range, then *Range* → *More ▾* → *Save as…* under the *View* tab ([Using the app](app.md#7-tidying-a-long-recording), D).
2. **Look at what goes along.** The lines' names and the notes are in the file (`wireskein info part.wireskein`), and so is everything that was sent on the lines. Record something else where that is not for others to see.
3. **Send it.** Open the issue form [*A recording is read wrongly*](https://github.com/Open-Embedded-Probe/wireskein/issues/new?template=reading.yml). GitHub does not take a `.wireskein`: add `.zip` to its name, as it is a zip inside. Say what is really on the lines, as far as you know.

Until it is mended, name the bus and its lines yourself: *Add a bus* in the app, `--hint 'i2c(SCL,SDA)'` on the command line.
