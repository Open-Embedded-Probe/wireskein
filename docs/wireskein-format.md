# WireSkein file format `.wireskein` (`wireskein/1`)

[日本語](wireskein-format.ja.md)

This is the specification of the WireSkein file. Any language may read and write it, as long as it follows this specification.

In this document, rules marked MUST / MUST NOT apply to both readers and writers.

## 1. Principles

- **WireSkein has its own format.** Existing formats (such as sigrok's `.sr`) use one rate for all channels, so they cannot hold, at the resolution it was taken, a capture from a probe that decimates some channels to fit its bandwidth (§6). `.sr` and VCD are treated as export targets for viewing and as import paths.
- **WireSkein data goes into one container of one format.** It holds waveforms (captures), attachments, notes, markers and decode annotations. Hand over one file, and the waveform and the findings travel together.
- **The container is zip.** Many languages can read and write it with standard features, without special libraries. Adding an entry does not require rewriting the channel data.
- **Identify by content, not by extension.** The extension is `.wireskein`. However, readers do not use the extension to decide (§2.3).
- **Each channel is stored at its own sample rate.** A probe that decimates some channels to fit its bandwidth stores only the samples it took. No padding fills the gaps.
  - Reason: padding does not change the analysis results (edge times), but it loses the channel's true resolution (an edge happened somewhere within up to `step` ticks before), and a viewer would show values that were not taken as points identical to values that were taken. The goal is not to make data that does not exist look as if it exists. The size difference (about 2×) is not the deciding factor.
- **The time base is one tick per capture.** Each channel has "how many ticks per sample" (`step`) and "the tick of the first sample" (`phase`).
- **There is no limit on the number of channels.** Each channel is stored in its own entry.
- **Channels of different kinds can coexist.** Even if logic and analog are in the same file, a reader that reads only logic can read the logic (§3.2).
- **A capture may come in parts.** A run of segments taken at each trigger (segmented), or a streamed capture with a stretch lost in the middle, is one file: the acquisition settings are shared, so it is not split into separate files. Parts hold only the samples taken; nothing fills the time between them (§3.4).
- **A capture that lost data says so.** What was taken is kept, but the file always records the loss (`complete`, `lost`), and readers and checks show it to the user as a failure (§3.4).
- **Do not break unknown parts.** Readers ignore unknown parts, and carry them over when rewriting (§2.2).
- **ADC values are stored raw.** The conversion to voltage (a linear formula declared by the probe) is attached as a way of viewing; factory calibration curves and the like are chosen at analysis time (§4.2). Some calibrations, such as the one for the ESP32 internal ADC, cut off a large part of the measurable range at the top and bottom, so they are not forced at the storage stage.
- **Times returned by the probe are recorded as estimates; alignment derived by analysis is kept separately.** The probe's start time has delays inside the driver and hardware (which the probe itself does not know exactly), rate errors and jitter. Corrections derived by matching edges of the same signal go into an attachment (§5.1); the channel data and the recorded times are not rewritten. The reader can choose which to use.

## 2. Container

A zip file. The extension is `.wireskein`. Its contents are:

| Entry | Required | Contents |
| --- | --- | --- |
| `wireskein.json` | Required | Format name (§2.1) |
| `capture.json` | When the file has a capture | Tick, the parts and their channel lists, losses, capture metadata (§3) |
| Channel data (e.g. `part/0/ch/0.bits`) | Per channel of a part | The entry pointed to by the channel's `file` in `capture.json` (§4) |
| `attach/<name>` | Optional | Free-form attachments (§5) |
| `notes/<number>.json` | Optional | Append-only notes (§5) |
| `markers/markers.json` | Optional | Markers (§5.2) |
| `decode/annotations.json` | Optional | Decode annotations (§5.3) |
| `view/layout.json` | Optional | A viewer's channel layout (§5.5) |
| `view/hints.json` | Optional | The hints a viewer steered the analysis with (§5.6) |
| `view/measures.json` | Optional | The measurements a viewer shows of each channel and their pass / fail limits (§5.7) |
| `view/analysis.json` | Optional | The range of each part a viewer analyzes alone (§5.9) |
| `view/callouts.json` | Optional | Boxes of text a viewer put over the waves, with an arrow to a time on a channel (§5.10) |
| `view/mask.json` | Optional | The mask a viewer tests an analog line's sweeps against: polygons drawn by hand and a band kept (§5.11) |
| `view/conditions.json` | Optional | The pass conditions the capture was asked to meet (§5.12) |
| `verify/verdicts.json` | Optional | A test run's verdicts on the capture (§5.8) |
| the rest of `verify/` and `view/` | — | Reserved (§2.4) |

- Compression is zip deflate or stored, per entry; readers MUST read both. Writers store `wireskein.json` as stored. A channel's data is deflated unless it does not shrink (writers try its first MiB and store data that does not shrink by a tenth: a noisy or floating line), and the other entries are deflated.
- An entry of 2 GiB or more is written with the zip64 extensions (a long stream's channel); readers MUST read zip64.
- Writers name a part's channel data `part/<part>/ch/<k>.<ext>` (k from 0 in the part's channel order; ext `bits`, `events`, `any_high`, `any_low`, `change_latch`, `raw` for `analog`, `f32` for `analog-f32`). Readers MUST find the data by the channel's `file` (§3), not by this name.
- Writers always include a capture (`capture.json`). Readers treat a file without `capture.json` as "containing no capture" (operations that need a waveform refuse, saying so).

### 2.1 `wireskein.json`

A UTF-8 JSON object.

| Key | Type | Meaning |
| --- | --- | --- |
| `format` | string | `"wireskein/1"`. Readers MUST NOT read a file with an unknown value |

- Writers place `wireskein.json` as the **first entry** of the zip, uncompressed (stored). The name `wireskein.json` then appears at a fixed position at the start of the file (from byte 30), so the file can be identified without extracting the zip (the same trick as `mimetype` in ODF and EPUB).
- Readers MUST NOT rely on this position (in a zip repacked by other tools, the order may change). Identification follows the procedure in §2.3.

### 2.2 Unknown entries

- Readers MUST ignore entries not in this specification (for future additions).
- Operations that rewrite the file (such as replacing an attachment) MUST **carry over unknown entries as they are**.
- Conversion to sigrok `.sr` also puts unknown entries into the `.sr` under the same names, and carries them over when reading back (§6). If a name collides with an `.sr` entry, the conversion refuses.
- Channels in the capture with an unknown `encoding` are different. They are the data itself, so rewriting is refused (§3.2).

### 2.3 Identification

Readers decide the format by content, not by extension.

1. A zip that has `wireskein.json` whose `format` starts with `"wireskein/"`: a WireSkein file. If `format` is not a version the reader supports, refuse, showing that version.
2. A zip that has `version` and `metadata`: a sigrok `.sr` (§6).
3. Neither: not a file of this document. A reader may know other formats by their own contents (a VCD, a CSV of times and values, an instrument's own file: `convert` in interface.md); what it does not know it refuses as an unreadable file.

Writers choose the output format by extension (`.sr` for sigrok, anything else for WireSkein).

### 2.4 Defined and reserved parts

| Name | Status | Contents |
| --- | --- | --- |
| `markers/markers.json` | Defined (§5.2) | Time markers and segments |
| `decode/annotations.json` | Defined (§5.3) | Decode results turned into rows and segments for display |
| `verify/verdicts.json` | Defined (§5.8) | A test run's verdicts on the capture: each section's span, status and checks |
| `verify/` (other names) | Reserved | Check results (expected and actual, pass/fail) |
| `view/layout.json` | Defined (§5.5) | A viewer's channel layout (names, colours, order, groups, buses) |
| `view/hints.json` | Defined (§5.6) | The hints a viewer steered the analysis with |
| `view/measures.json` | Defined (§5.7) | The measurements a viewer shows and their pass / fail limits |
| `view/analysis.json` | Defined (§5.9) | The range of each part a viewer analyzes alone |
| `view/callouts.json` | Defined (§5.10) | Boxes of text over the waves with an arrow to a time on a channel |
| `view/mask.json` | Defined (§5.11) | The mask an analog line's sweeps are tested against |
| `view/conditions.json` | Defined (§5.12) | The pass conditions the capture was asked to meet |
| `view/` (other names) | Reserved | Viewer display state |

- The contents of a reserved name are decided when it is defined. Writers MUST NOT use these names before they are defined.
- Defining a new part does not change `format` (old readers ignore it and carry it over, as in §2.2).
- Names inside `markers/` and `decode/` that are not in this table are also reserved.

## 3. `capture.json`

A UTF-8 JSON object.

The format name is held by `wireskein.json` (§2.1).

| Key | Type | Meaning |
| --- | --- | --- |
| `id` | string | ID of this capture. A 128-bit random number generated by the writer when the capture is taken, written as 32 lowercase hex characters. Carried over through format conversion (including round trips via `.sr` and VCD). Used to refer to this capture from other files (§5.1.1). Writers always write it; a reader of a file without it takes the capture as having no id |
| `tick_hz` | [integer, integer] | Tick rate as numerator and denominator (e.g. `[160000000, 3]`). The denominator is 1 or more. Shared by all parts |
| `layout` | string | How the parts are laid out (§3.4): `"timeline"` (one acquisition cut by gaps) or `"segments"` (separate acquisitions in a row) |
| `complete` | boolean | `true`: no data was lost while capturing. `false`: some was (§3.4). Required |
| `lost` | array | What was lost (§3.4). One or more when `complete` is `false` |
| `parts` | array | The parts (table below). One or more, in time order |
| `meta` | object | Small facts about the whole capture (the acquisition settings and such, §3.3) |

Each element of `parts`:

| Key | Type | Meaning |
| --- | --- | --- |
| `ticks` | integer | Length of the part (number of ticks). The maximum of the ends of the part's channels: for logic, `phase + n × step`; for analog, `t0_ticks + n × tick_hz / rate_hz` rounded up. A logic channel at a `step` of 2 or more may run past it when its last sample or interval is cut at the part's end (§4.1, §4.5): then the part's own length, and no logic sample or interval begins at or after it |
| `tick0` | integer (optional) | How many ticks after the first part's tick 0 this part's tick 0 is. Required for `timeline` (the gaps follow from it); for `segments`, only when known |
| `channels` | array | The part's channel list (table below). The order has no meaning (it is the default display order) |
| `meta` | object | Small facts about the part (its time, the trigger position, §3.3) |

- The numerators and denominators of fractions (`tick_hz`, `rate_hz`, `t0_ticks`) are integers with absolute value at most 2⁵³ − 1 (the range exactly representable by a JavaScript number). When a writer builds a fraction from a floating-point number, the denominator is at most 10⁹.

Each element of `channels`:

| Key | Type | Meaning |
| --- | --- | --- |
| `name` | string | Channel name (e.g. `PA5`). MUST NOT be duplicated within a part. Every part has the same set of channel names |
| `file` | string | Name of the data entry (e.g. `part/0/ch/0.bits`) |
| `encoding` | string | How the data is stored (§4). Handling of unknown values: §3.2 |
| `n` | integer | Number of samples |
| `step` | integer (1 or more) | How many ticks per sample (required for `bits`, `events` and the reductions of §4.5; for `events`, the ticks of one quantum, for a reduction those of one interval) |
| `phase` | integer (0 or more) | Tick of the first sample. Sample k is at tick `phase + k × step` (required for `bits`, `events` and the reductions; for `events`, the start of the first quantum, for a reduction that of the first interval) |

### 3.1 Time of channels other than `bits`

An `encoding` other than `bits` may define its own way of expressing sample times. This is because the actual ADC rate is often not an integer multiple of the logic tick. Analog (§4.2, §4.3) uses the following keys.

| Key | Type | Meaning |
| --- | --- | --- |
| `rate_hz` | [integer, integer] | Sample rate of the channel (fraction; the denominator is 1 or more) |
| `t0_ticks` | [integer, integer] | Time of the first sample, in ticks (fraction; may be negative) |

The time of sample k, in ticks, is `t0_ticks + k × tick_hz / rate_hz`.

- `t0_ticks` is the estimate returned by the probe (the track's start offset combined with the offset `skew_ns` of the sequentially switched ADC channel).
- Alignment derived by analysis (offset and time scale) is not written back here; it goes into an attachment (§1, §5.1).

### 3.1.1 Channel acquisition (`acquisition`)

A channel of any `encoding` may have the optional key `acquisition` (an object). It records how the channel was acquired, whether or not analysis uses it. The keys whose meaning WireSkein defines are below. Other keys may be added freely.

| Key | Meaning |
| --- | --- |
| `pin` | The probe's channel number (the channel in the OEP plan). The ADC unit and number can be looked up from the chip in `meta.probe` and this number |
| `attenuation_db` | ADC attenuation (such as 0 / 2.5 / 6 / 11 dB on ESP32). Without it, the meaning of the raw value is undetermined |
| `reference` | ADC reference voltage (an object): `source` (`"vdd"`, `"internal"`, `"external"`), `mv` (that voltage, in mV), and `measured` (`true`: measured; `false` / absent: nominal). On MCUs whose reference voltage is the supply (such as CH32V003 and CH32X035, which run at either 3.3 V or 5 V), the meaning of the raw value is undetermined without it |
| `vrefint_raw` | Raw value of the internal reference voltage (Vrefint), measured at the same time. When the reference is the supply, it can be used to back-calculate the actual supply voltage |
| `vrefint_nominal_mv` | Nominal Vrefint voltage (mV; calibration information from OEP v1). Used together with `vrefint_raw` to back-calculate the supply voltage |
| `start_uncertainty_ns` | Uncertainty (±ns) of the time of the first sample of this channel (track). When several tracks are acquired together, it differs per track |
| `frontend` | The selected input front end (OEP's `frontend_used` and describe's `frontend`: number, measurable range `range_min_mv` / `range_max_mv`, attenuation) |

### 3.2 Unknown `encoding`

- Readers **MUST NOT read a channel with an unknown `encoding` as another `encoding`.**
- A reader that reads for analysis skips that channel and shows the user the names and `encoding` of the skipped channels. The other channels can be used as they are (the case of a logic-only reader reading a file where logic and analog coexist).
- Operations that rewrite the file (format conversion, saving to another file) MUST refuse if any channel was skipped, because data would be lost. Operations that only add entries to the file (attachments, notes) can proceed even if channels were skipped.

### 3.3 `meta` keys

There is the capture's `meta` (the whole) and each part's `meta`. Any keys may be included. The keys whose meaning WireSkein defines are below. `start_ns`, `start_uncertainty_ns`, `trigger_tick` and `time_base_slipped` go in the **part's** `meta`, as do `start_unix_ns` and `start_unix_uncertainty_ns` (that part's tick 0, in that part's ticks); `probe` goes in the capture's `meta` (what differs per part, such as `generation`, may also go in the part's `meta.probe`).

| Key | Meaning |
| --- | --- |
| `start_ns` | Time of tick 0 on the probe's clock (ns since boot, integer) (OEP section's `start_ns`; an estimate) |
| `start_uncertainty_ns` | Uncertainty of `start_ns` (±ns; OEP section's `start_uncertainty_ns`; a guide, not a guarantee) |
| `start_unix_ns` | Time of tick 0 on the computer's clock (ns since the Unix epoch, integer), of a device that has no clock of its own to tell it by (`start_ns` is not there then). Worked out from what the computer saw of the capture: when it told the device to start, when its samples came |
| `start_unix_uncertainty_ns` | Uncertainty of `start_unix_ns` (±ns): half the time the start can lie in by what was seen. Up to a few milliseconds for a device that streams, more for one that waits for a trigger |
| `trigger_tick` | Trigger position, in ticks (integer). In OEP, the logic section's `trigger_index` (tick 0 is the section's sample 0, so it is the tick as is). When there is no trigger, the key itself is omitted. The trigger position of an analog track is that channel's `acquisition.trigger_index` (a sample number of that channel) |
| `time_base_slipped` | `true`: the probe knows that sample times were delayed (OEP section flags bit 2). When there is no delay, the key itself is omitted |
| `boot_id` | The boot of `start_ns`'s clock (OEP core §7.7), to match lines on the probe's clock ([Run format](run-format.md) §2.4) when there is no `probe.clock` |
| `source` | Where it was taken from (e.g. `"oep:oep://30eda0123456?via=usb"`) |
| `probe` | Information about the acquiring device (an object). Keys are optional. The ones whose meaning WireSkein defines are: `address` (the probe's place: its OEP address without the route, which run-format §2.4 matches probe lines by), `model`, `firmware` (the probe), `chip`, `chip_revision` (the MCU acquired from), `clock` (correspondence between the probe clock and the host clock read before and after acquisition, OEP core §7.7: `before` / `after` with `host_ns` (host monotonic clock, midpoint of the round trip), `uptime_ns`, `boot_id`, `uncertainty_ns` (half the round trip), `unix_ns` (optional: the host's wall clock at that reading, ns since the Unix epoch, so a viewer can tell the date and time a capture was taken); for the same boot_id, `rate_ppm` (deviation of the probe clock speed relative to the host) and `rate_ppm_uncertainty`), `generation` (OEP v1 acquisition generation: `{"logic": n, "analog": n}`, to track which start an acquisition came from), `calibration` (factory calibration values; `scheme` holds the scheme name and `raw` the raw values, stored as is without applying them. Example: ESP32 eFuse ADC calibration values) |

Large information, or information added later, goes into an attachment or a note, not `meta` (§5).

### 3.4 Parts and losses

A **part** is a block of samples with contiguous ticks: inside a part, no channel has a gap. Between two parts is time not taken (or taken and lost).

- **`layout: "timeline"`**: one acquisition (streaming and such) cut by gaps. The parts are in time order and `tick0` places each from the first (gap = the next part's `tick0` − this part's `tick0` − this part's `ticks`; when the probe does not know where, `lost` has no `ticks`). A capture without a gap is one part; a writer may still start a new part with no gap before it, where its sample grid restarts (a part of `events` channels whose length is not a multiple of their step). Readers take parts that follow on as one stretch of time - with no gap, or with the last quantum of a part's `events` running past the next part's start by less than a quantum (the grid restarted there). `wireskein verify`, `states`, `analyze`, `decode` and `annotate` join them when they hold the same logic lines at the same steps and no line hides changes in a quantum (their results name the run's parts; markers and annotation rows are written back to the part each tick is in), and work part by part otherwise.
- **`layout: "segments"`**: separate acquisitions in a row (segments taken at each trigger, OEP's rearm). Each part has its own trigger position (`meta.trigger_tick`) and time (`meta.start_ns`). A viewer switches between them (tabs and such). The time between them was not taken; it is not a loss.
- **Analysis and checks never cross parts.** A part's first sample is a start, not a change (edge). Decoding is per part, and a transaction cut at a part's end is shown as cut. Check results are per part.
- **Losses**: when data is lost while capturing (the probe overflowed, the link was lost, the host could not take it), the writer sets `complete: false` and records each in `lost`:

  | Key | Type | Meaning |
  | --- | --- | --- |
  | `after_part` | integer | After which part it was lost (the part's number, from 0); −1 before the first part |
  | `ticks` | integer (optional) | How long was lost, in ticks; only when known |
  | `reason` | string | What happened (e.g. `"probe dropped a segment (no room)"`, `"link lost"`) |
  | `stopped` | boolean | `true`: the capture stopped there (no part follows). `false`: it went on. Writers always write it: `true` after the last part, else as the source says (`false` when it does not say) |

- **A capture with a loss is a failure.** Readers show the loss so that the user sees it (`wireskein info` prints it near the top). Checks report the capture as failed (NG, the reason from `lost`), with the results on the parts that were taken alongside, for reference. They MUST NOT pass a capture by looking only at what was taken.
- A writer does not put `lost` in a capture without a loss. `complete` is always written (a file without the key is wrong).
- **Readers refuse a capture.json that breaks these rules**, saying which: no `complete`, `complete` disagreeing with `lost`, a `layout` other than `timeline` / `segments`, no part, a part of a timeline without its `tick0`. A reader never takes a missing `complete` as complete, nor an unknown layout as a timeline.
- **Nor do readers take a number that cannot be**: a rate not above 0, a part longer than 2^56 ticks, a `step` below 1, a `phase` below 0, a line that starts at another level than 0 or 1, a change outside its part or not after the one before. They refuse the file, saying which channel and what, and never read around it.

## 4. Channel data (`encoding`)

### 4.1 `bits` (logic)

- One bit per sample. Sample i is in bit `i mod 8` of byte `floor(i / 8)` (bit 0 = LSB).
- The length is `ceil(n / 8)` bytes. Bits beyond n in the last byte are 0 (readers ignore them).
- The value of sample k is treated as unchanged from tick `phase + k × step` until the tick of the next sample. Therefore a change of value (an edge) happened somewhere within the `step` ticks before that sample's tick. This is the channel's time resolution.

### 4.2 `analog` (analog, raw value)

A form that holds raw ADC values losslessly. Values of OEP's `oep.fixture.analog` are stored in this form.

| Key | Type | Meaning |
| --- | --- | --- |
| `width` | 8, 16, 32 | Bytes per sample × 8. Unsigned little-endian integer |
| `value_bits` | integer (optional) | Number of valid bits in the value (e.g. 12 for a 12-bit ADC). Values are 0 to 2^value_bits − 1 |
| `zero` | number (optional) | Raw value corresponding to 0 V |
| `scale_nv` | number (optional) | Quantity per raw value step (10⁻⁹ of the unit `unit`; nV for voltage) |
| `unit` | string (optional) | Unit of the converted value. Default `"V"` (e.g. `"A"` for a current sensor) |
| `rate_hz`, `t0_ticks` | §3.1 | Required |

- The data length is `n × width / 8` bytes.
- The converted value is `(value − zero) × scale_nv × 10⁻⁹` (in unit `unit`) (OEP's linear formula).
- **Clipped values**: when `value_bits` is present, values 0 and 2^value_bits − 1 only indicate that the input was at or below the lower end, or at or above the upper end, of the range respectively; they are not voltages (OEP capture §1.2 rule 6). If `scale_nv` is negative (an inverting front end), value 0 is the upper end. The file keeps the raw values, and readers treat them as "≤ lower end" and "≥ upper end" (checks mark as unchecked whatever this leaves undetermined; viewers show them with a mark). For voltage, it is **the voltage at the probe pin** (including ADC attenuation, but not external dividers outside the probe). Values with external dividers undone are derived at analysis time from the `acquisition` information. Without `zero` and `scale_nv`, the conversion to voltage is unknown (raw values only).
- **Values are stored raw.** Other conversions such as factory calibration (`meta.probe.calibration`) are not applied at the storage stage. They are chosen at analysis time (§1).
- The value of sample k is the value at the instant given by the time in §3.1 (it does not carry the "same until the next sample" meaning of logic `bits`).

### 4.3 `analog-f32` (analog, voltage)

float32 voltages (little endian). A form for importing data where only voltages are known, such as sigrok `.sr` or Saleae exports.

| Key | Type | Meaning |
| --- | --- | --- |
| `unit` | string (optional) | Unit of the values. Default `"V"` |
| `rate_hz`, `t0_ticks` | §3.1 | Required |

- The data length is `n × 4` bytes. NaN means "no value".

### 4.4 `events` (logic kept as its changes)

A form that holds a logic line not as a run of samples but as its **changes**, so a line that changes little is kept small.
The time resolution is `step` ticks: **quantum** k is ticks `[phase + k × step, phase + (k + 1) × step)`.

| Key | Type | Meaning |
| --- | --- | --- |
| `n` | integer | Number of quanta (the channel runs to tick `phase + n × step`) |
| `step`, `phase` | §3 | Required. Quantum length and start of the first quantum |
| `start_level` | 0 or 1 | The line's level **before** the first quantum. Required. At the start of an acquisition, the first sample's level (so there is no change at tick `phase`); in a part that follows on from the one before without a gap (§3.4), that part's last level, and a change at tick `phase` is counted in quantum 0 |
| `events` | integer | Number of events. Required |

- **Events**: one per quantum in which the line changed at least once, in quantum order. A quantum without a change has no event.
- The data is, per event:
  1. The quantum number's gap: unsigned LEB128 (7 bits at a time, low first, bit 7 set when more follow). The value is "this event's quantum − the previous event's quantum − 1"; for the first event, the quantum number itself.
  2. One byte: bit 7 the level at the quantum's last tick, bits 0-6 the number of changes in it (1-127; 127 means at least 127).
- Changes are counted against the tick before (the channel's first tick is compared with `start_level`). When the count is not 127, the level after a quantum follows from the level before and the count's parity (a file where it does not is wrong).
- **`step` 1**: every event is one change, at that tick. Lossless; it says the same as `bits` (§4.1), and a writer may choose the smaller.
- **`step` 2 or more**: what is sure is the level at each quantum boundary, whether the line changed, and how many times (a lower bound at 127). Where in the quantum it changed, and the levels in between (count 2 or more), are not known.
  - Checks follow this: `level()`, `ends()`, `only_moving()` and the count of `pulses()` are answered exactly; `starts()` (the level at tick `phase`) too, except when quantum 0 has an event and `step` is 2 or more (whether it changed at the first tick or later is not known), which is unchecked (rising edges from the level b before and count c: ceil(c/2) when b is 0, floor(c/2) when 1).
  - When no quantum holds more than one change, the line is known at a resolution of `step` ticks, so the other checks and the decoders read it at that resolution (each change happened somewhere in its quantum).
  - On a channel with a quantum of two or more changes, checks that need the time of every change (`square()`, periods, decoding) are unchecked.
- `.sr` and VCD: a channel with at most one change a quantum is written as samples at `step` ticks; one with a quantum of two or more changes has no form there, and is refused.

### 4.5 `any_high`, `any_low`, `change_latch` (logic reduced over intervals)

Forms that hold a logic line as one value per **interval** of `step` ticks, so a fast stream keeps a line that needs less than every sample at a fraction of the bits. OEP's capture format 1 reductions (capture §1.3) are stored in these forms, one to one (its `sample` reduction is `bits` with `step` D, §4.1). Interval k is ticks `[phase + k × step, phase + (k + 1) × step)`, the last one cut at the part's end (§3.4 `ticks`).

| Key | Type | Meaning |
| --- | --- | --- |
| `n` | integer | Number of intervals |
| `step`, `phase` | §3 | Required. The interval's length and the start of the first one |
| `start_level` | 0 or 1 | `change_latch` only, required: the line's level before interval 0. At the start of an acquisition, the first sample's level; in a part that follows on from the one before without a gap, that part's last level |

The data is the n values packed `b` bits each, LSB first: interval k's value at bit `k × b`, and bit j of the data at bit `j mod 8` of byte `floor(j / 8)`; the length is `ceil(n × b / 8)` bytes, the bits past the last value 0.

| `encoding` | b | Value of interval k |
| --- | --- | --- |
| `any_high` | 1 | 1 when the line was 1 at any tick of the interval (OR) |
| `any_low` | 1 | 0 when the line was 0 at any tick of the interval (AND) |
| `change_latch` | 2 | Bit 0: the level at the interval's last tick. Bit 1: 1 when the line changed in the interval, counted from the tick before (interval 0's first tick against `start_level`) |

- `change_latch`: a level other than the one before means an odd number of changes, so bit 1 is then 1 (a file where it is not is wrong); the same level with bit 1 set, an even number, 2 or more; bit 1 clear, no change.
- **What is sure.** `any_high`: an interval at 0 was 0 throughout; one at 1 held a 1 somewhere, and may hold 0s too. `any_low` the other way round. `change_latch`: the level at each interval's end and whether the line changed; not how many times (odd or even, at least 1 or 2), nor where.
- **Reading them.** `any_high` and `any_low` are read as a line of samples at `step` ticks, each interval's value at its first tick: a pulse at the reduced level (1 for `any_high`) shows as a run of whole intervals that holds it, and pulses at the other level shorter than an interval may vanish. `change_latch` is read as `events` (§4.4) whose counts are lower bounds (1 for an odd number, 2 for an even one).
  - Checks follow this. A level read at the reduced level (`level()`, `starts()`, `ends()`) is unchecked; at the other level it is sure. Counts of pulses are lower bounds (`pulses()`'s `rises_at_least`), and pulse widths are unchecked. An SPI CS reduced to its active level (`any_low` of an active-low CS) is active from the interval it became active in to the one it went idle in, so every clock inside CS is read.
  - A `change_latch` line with an interval of an even number of changes is read as `events` with a quantum of two or more (§4.4); without one, also at `step` ticks.
- `.sr` and VCD: `any_high` and `any_low` are written as samples at `step` ticks; `change_latch` as §4.4's `events` (refused with an interval of an even number of changes).

### 4.6 Values from a parallel-output ADC

An ADC with parallel output whose pins are captured as logic and turned back into values is held as `analog` (§4.2); it has no `encoding` of its own. The board's description goes in that channel's `acquisition` ([design decisions](design.md) §5.1).

## 5. Attachments and notes

- **Attachments** (`attach/<name>`): anything can go in, such as acquisition settings, wiring notes or analysis results (text, JSON, binary).
  - Names MUST NOT start with `/` and MUST NOT contain `..`.
  - The content type is indicated by the name's extension (e.g. `.json`, `.txt`, `.png`).
  - Replacing an attachment with the same name rewrites the whole file (a zip MUST NOT contain two entries with the same name).
- **Notes** (`notes/<number>.json`): append-only records.
  - The number is a decimal of 4 digits or more starting at 1 (`0001`), incremented by 1 for each addition (writers take the number of notes already there plus 1).
  - The content is a JSON object that MUST have `time` (ISO 8601, with time zone offset) and `content` (a string or a JSON value). Other keys (e.g. `kind`) are optional.
  - A written note MUST NOT be rewritten or deleted.
  - A note is withdrawn by a later note with `"kind": "withdraw"` and `"note": N` (the number of the note withdrawn; the viewers write it when a note added is undone). A withdrawal that is itself withdrawn no longer withdraws its note. Readers MAY show withdrawn notes as such; those that do not know `withdraw` read it as any note.
- Both can be added to an existing file just by adding entries to the zip. The channel data is not rewritten.

### 5.1 Time alignment (`attach/alignment.json`)

The track start times returned by the probe (`t0_ticks`) have limits (start offset, rate error; §1). Alignment derived by analysis goes into this attachment, without rewriting the channel data or `t0_ticks`. The reader can choose whether to use it.

A UTF-8 JSON object.

| Key | Type | Meaning |
| --- | --- | --- |
| `format` | string | `"wireskein-alignment/1"`. Readers MUST NOT use one with an unknown value |
| `channels` | object | From channel name to its correction (table below) |

Correction:

| Key | Type | Meaning |
| --- | --- | --- |
| `offset_ticks` | number | Offset a (ticks) |
| `scale` | number | Time scale b |
| `reference` | string | The logic channel used as reference |
| `via` | string | The channel matched against the reference (one that captured the same signal). It may be the corrected channel itself |
| `method` | string | How it was derived (`"edges"`: matching edge positions) |
| `matched` | integer | Number of matched edges |
| `residual_ticks` | number | Remaining error (root mean square over matched edges, in ticks) |
| Others | — | Conditions of the derivation (threshold, search range, etc.). Optional |

- For a time t (ticks) written in the file, the aligned time is `a + b × t`. For analog sample k, t is the time in §3.1.
- Channels taken by the same ADC run on the same track clock, so the correction derived from one channel (`via`) is written with the same values for the other channels too.
- The corrections in `channels` align analog channels to the logic tick within the same file. The reference is logic; logic channels are not corrected.
- When re-derived, the attachment is replaced (rewriting the whole file, per the rules in §5).

#### 5.1.1 Alignment to another file (`files`)

For viewing captures taken at the same time by different devices on one time axis. Each device's recording stays a file of its own. Neither original file is rewritten; a correspondence to the reference file is added to the `alignment.json` of the file being aligned.

| Key | Type | Meaning |
| --- | --- | --- |
| `files` | object (optional) | From the reference file's name (without path) to the correspondence in the table below |

Correspondence:

| Key | Type | Meaning |
| --- | --- | --- |
| `capture_id` | string | The `id` (§3) in the reference file's `capture.json`. To avoid confusing it with a different file of the same name |
| `offset_ticks` | number | a (ticks of the reference file) |
| `scale` | number | b (reference tick ÷ this file's tick; includes the drift between the two clocks) |
| `method` | string | How it was found: `"edges"` (the edges of a signal in both), `"clock"` (the computer's clock when each was taken: `start_unix_ns`, or `start_ns` with `probe.clock`, §3.3), `"manual"` (set by hand) |
| `reference` | string | The matched logic channel in the reference file (`edges`) |
| `via` | string | The channel in this file that captured the same signal (`edges`) |
| `uncertainty_us` | number (optional) | How far off the start may be (±µs, `clock`) |
| `matched`, `residual_ticks`, etc. | — | Same as §5.1 |

- Logic tick t of this file corresponds to tick `a + b × t` of the reference file.
- Analog channels of this file are first aligned to this file's logic tick with the `channels` correction (if any), and then this correspondence is applied.
- Readers MUST NOT use this correspondence if `capture_id` does not match (a different file that only shares the name). `id` is carried over through format conversion, so the correspondence still works even if the reference is converted to `.sr` or similar and back.

### 5.2 Markers (`markers/markers.json`)

Time marks and segments placed by users or tools. Markers placed in a viewer also go here.

A UTF-8 JSON object.

| Key | Type | Meaning |
| --- | --- | --- |
| `format` | string | `"wireskein-markers/1"`. Readers MUST NOT use one with an unknown value |
| `markers` | array | Markers (table below). The order has no meaning |

Marker:

| Key | Type | Meaning |
| --- | --- | --- |
| `t` | number | Time (ticks; the ticks of §3, the value before alignment) |
| `end` | number (optional) | End of the segment (ticks). If present, the segment `t` to `end` |
| `label` | string | Name |
| `note` | string (optional) | Description |
| `by` | string (optional) | Who placed it (`"viewer"`, a tool name, `"probe-log"` for lines on the probe's clock, etc.) |
| `uncertainty_ticks` | number (optional) | Uncertainty of `t` (and `end`), ±ticks |
| `time` | string (optional) | When it was placed (ISO 8601, with time zone offset) |
| `hidden` | boolean (optional) | `true`: a marker hidden in a viewer (not drawn, still listed). Absent: not hidden. A reader that does not know it may pass over it |
| `line` | string (optional) | The channel it is on (its name in `capture.json`): a viewer frames it on that channel alone. Absent: over every channel. A reader that does not know it, or has no such channel, may draw it over every one |
| `part` | integer (optional) | The part (§3.4, from 0) whose ticks these are. Absent: part 0. In a file of two parts or more, writers always give it |

- `t` and `end` are ticks of the `part` (from that part's tick 0). A viewer draws the marker while it shows that part.
- Readers refuse markers whose `part` the file does not have (writers refuse to write them). `convert` of one part or an excerpt keeps the markers of what it writes, at its ticks (§5.4).
- Unlike notes (§5), markers may be rewritten. Rewriting rewrites the whole file (the same as replacing an attachment in §5).

### 5.3 Decode annotations (`decode/annotations.json`)

Decode results turned into rows and segments for the viewer to draw. They carry no protocol-specific meaning, so the viewer can draw them without knowing the protocol. Even a viewer without a server can display decode results if this entry is present.

A UTF-8 JSON object.

| Key | Type | Meaning |
| --- | --- | --- |
| `format` | string | `"wireskein-annotations/1"`. Readers MUST NOT use one with an unknown value |
| `source` | string (optional) | What produced it (e.g. `"wireskein analyze"`) |
| `rows` | array | Rows (table below) |

Row:

| Key | Type | Meaning |
| --- | --- | --- |
| `name` | string | Row name (e.g. `"i2c transactions"`) |
| `near` | string (optional) | Name of the channel under which this row is placed (`null` is the same as absent) |
| `verdict`, `score` | string, number (optional) | Certainty of the judgment this row is based on (e.g. `"confirmed"`, `"likely"`, and a score from 0 to 1). Viewers show uncertain rows so that they are recognizable as such |
| `items` | array | Segments: `s` (start tick), `e` (end tick; optional, a point if absent), `text` (string to display), `level` (optional: `"ok"`, `"warn"`, `"error"`), `detail` (optional: the original value, JSON) |
| `part` | integer (optional) | The part (§3.4, from 0) the row decodes. Absent: part 0. In a file of two parts or more, writers always give it |
| `truncated` | integer (optional) | The row's items were cut to the first 50,000 (more would only draw noise): how many there were |

- Ticks are the ticks of §3, of the row's `part` (from that part's tick 0). Decoding never crosses parts (§3.4), so rows are per part.
- Readers refuse rows whose `part` the file does not have. `convert` of one part or an excerpt keeps the rows of what it writes, at its ticks (§5.4).
- When decoded again, the entry is replaced.

### 5.4 A part or an excerpt written on its own (`convert`)

`wireskein convert --part K`, `--from` / `--to` and `--pins` write one part of the source, ticks [s0, s1] of it (the whole part when there is no window: s0 = 0, s1 its ticks), as a file of one part. The other entries go with it as follows (both `wireskein` and `wireskein-rs`):

- **Markers** (§5.2): only those of part K. Their `part` becomes 0 (when they have one) and `t` and `end` become ticks from s0, so that each points at the same samples as in the source. A point (no `end`, or `end` equal to `t`) is kept when s0 ≤ `t` ≤ s1 (both ends included: tick s1 is the excerpt's end). A span is kept when it shares some of (s0, s1) and is cut to it (`t` at least s0, `end` at most s1); the marker has no key to say it was cut. Others are left out.
- **Verdicts** (§5.8): as markers' spans: only those of part K, `part` 0, cut to the window; those outside it left out.
- **The ranges analyzed alone** (§5.9): as markers' spans.
- **Callouts** (§5.10): as markers (a point, or with `end` a span), the arrows of `more` too; a `line` naming a channel not written (`--pins`) becomes null.
- **Annotation rows** (§5.3): only those of part K (an empty row is kept), `part` 0. An item is kept only when it lies wholly inside: s0 ≤ `s` (and `e`) ≤ s1, moved by s0. An item across the window's edge is left out, not cut: an item has no key to say it was cut, and a cut one would show a decoded thing starting or ending where it does not. `truncated` stays the source row's (the items past its first 50,000 are not in the source either, so the excerpt may lack some). A row whose `near` names a channel not written (`--pins`) gets `near: null`.
- **Time alignment** (§5.1): with s0 > 0, `attach/alignment.json`'s `offset_ticks` move to the new tick 0: a + (b − 1) × s0 for `channels`, a + b × s0 for `files`. The alignments of other files to this capture (in their own `files`) are not changed; they keep pointing at the source's ticks.
- **Notes and other attachments**: as they are. A note's layout has no part or ticks (§5); one whose content names ticks still names the source's.
- Entries of a `format` this version does not know, and unknown entries (§2.2), go as they are.
- **The viewer's layout, hints and measurements' limits** (§5.5, §5.6, §5.7): as they are (they name channels, not ticks).

### 5.5 A viewer's channel layout (`view/layout.json`)

How a viewer showed the recording's channels, kept with it so the next one who opens the file sees them the same way: their names, colours, order and heights, the hidden ones, groups, buses with a value lane, the radix. It is optional and only a viewer reads it: the capture's meaning does not depend on it, and readers that do not know it ignore it (§2.2). Defining it does not change `format` (§7).

A UTF-8 JSON object.

| Key | Type | Meaning |
| --- | --- | --- |
| `format` | string | `"wireskein-view-layout/1"`. Readers MUST NOT use one with an unknown value (they leave it alone, as an unknown entry) |
| `layout` | object | The layout, in the viewer's own terms (WireSkein's GUI: its `Layout` - `channels` with `key` (the channel's name in `capture.json`), `label`, `color` (`[r, g, b, a]`), `height`, `hidden`, `analog`, `glitch_s` (optional: pulses shorter than this many seconds not drawn - a display filter, the data unchanged), `range` (optional: an analog channel's vertical scale, `[low, high]` in its unit, at the lane's foot and top, as shown), `probe` (optional: an analog channel's probe attenuation, above 0: its values shown, measured and exported as the samples times this, 10 for a ×10 probe), `offset` (optional: added after `probe`, in its unit), `unit` (optional: a unit shown instead of the channel's own, such as a current probe's `A`); `order`; `groups`; `buses`; `hidden_claims` (the buses not drawn on the waveform, by their places in the analysis there was: another analysis may have others there, so `hidden_buses` is read first); `hidden_buses` (optional: the same buses by what they are, `[{"protocol", "lines", "nth"}, ...]` - the bus of protocol `protocol` on the lines named `lines` (sorted), and where several are alike, `nth` of them from 0, absent for the first; absent: `hidden_claims` alone says it); `ann_layers`; `hidden_rows` (optional: rows of buses not drawn on the waveform, `[{"protocol", "lines", "rows"}, ...]` - of a bus of protocol `protocol` on the lines named `lines` (sorted), the rows listed in `rows` are not drawn; a row is a layer's name (`words:MOSI` where layers of one name are of several lines), one the bus does not have ignored; left out after `ann_layers` has counted); `radix`; `digital_off` (optional: `[channel, ...]`, the analog channels the user let go of the digital line of, for which the viewer makes none unasked), `derived` (optional: digital lines the viewer makes from analog channels, `[{"name", "from", "low", "high", "auto"}, ...]`, `auto` `true` where the viewer found the thresholds itself, left out where the user set them - high once the channel `from` rises above `high`, low once it falls below `low`, both in its unit as shown (after `probe` and `offset`); `name` a line of the viewer's, not one of `capture.json`'s, and the channel layout's entries may name it); `math` (optional: analog lines the viewer makes from analog channels by an expression, `[{"name", "expr"}, ...]` in order - `expr` the channels by name (letters, digits, `_` and `.`, or any between `"` or `` ` ``), numbers, `+ - * /`, brackets and the functions `abs(x)`, `sqrt(x)`, `integ(x)`, `deriv(x)`, `avg(x, W)`, `lowpass(x, F)`, `highpass(x, F)` and `median(x, W)` (W in seconds, F in Hz; what each works out and how it rounds: [interface](interface.md) §7), on their values as shown (after `probe` and `offset`), worked out at the samples of the first channel named (another's read between its samples); an entry may name the channels and the entries before it; `name` a line of the viewer's, which the channel layout's entries and `derived`'s `from` may name; a channel layout's entry of that name gives it a `probe`, `offset` and `unit` as a channel's, applied after the expression, and the entries after it and `derived` read it so); `markers_hidden` (optional boolean: `true`, every marker of the file is hidden in the viewer, not drawn and still listed; absent: not so. A marker's own hiding is its `hidden` in §5.2); `read_marks_off` (optional boolean: `true`, the bits read are not written on the data lines, nor the edges they were read at marked on the clocks' lanes), `omit_hidden` (optional boolean: `true`, the lanes of the channels with `hidden` are left out of the viewer altogether; absent: each is shown as a thin lane of its name, without its waveform)) |

- It names channels by their names in `capture.json`. A viewer leaves out what names channels the file does not have, and adds the file's channels it does not name.
- WireSkein's GUI writes it whenever it writes the markers (§5.2; the same rewrite of the file), and when it saves a capture it took. Opening the file, it uses this layout first, and the one it kept in the user's own settings only when the file has none.

### 5.6 The hints a viewer steered the analysis with (`view/hints.json`)

What a user said of the automatic analysis in a viewer ("not this reading", "it is this protocol on these lines", "these lines are one bus"), kept with the recording so the next one who opens it reads it the same way. It is optional and only a viewer reads it: the capture's meaning does not depend on it, and readers that do not know it ignore it (§2.2). Defining it does not change `format` (§7).

A UTF-8 JSON object.

| Key | Type | Meaning |
| --- | --- | --- |
| `format` | string | `"wireskein-view-hints/1"`. Readers MUST NOT use one with an unknown value (they leave it alone, as an unknown entry) |
| `hints` | object | The hints as `wireskein analyze --hint` takes them ([analysis format](analysis-format.md) §4.1): `reject` (readings refused), `groups` (lines that are one bus), `buses` and `pins` (a protocol, its roles and its baud rate named), without the directories of device packs |

- It names channels by their names in `capture.json`. A viewer leaves out a hint that names a channel the file does not have.
- WireSkein's GUI writes it with the markers (§5.2; the same rewrite of the file) once hints were given, and reads it when the file is opened (the first analysis reads with them). The `hints` object written to a file of its own is what `wireskein analyze FILE --hint @hints.json` takes.

### 5.7 The measurements a viewer shows and their limits (`view/measures.json`)

Which measurements a viewer's table shows of each channel, and the pass / fail limits set on them, kept with the recording so the next one who opens it checks it the same way. It is optional and only a viewer reads it: the capture's meaning does not depend on it, and readers that do not know it ignore it (§2.2). Defining it does not change `format` (§7).

A UTF-8 JSON object.

| Key | Type | Meaning |
| --- | --- | --- |
| `format` | string | `"wireskein-view-measures/1"`. Readers MUST NOT use one with an unknown value (they leave it alone, as an unknown entry) |
| `measures` | object | `{"lines": {CHANNEL: {"show": [QUANTITY, ...], "limits": {QUANTITY: {"min": X, "max": Y}}, "levels": LEVELS}}, "buses": [BUS, ...], "levels": LEVELS}`: by channel name, the quantities shown (absent: all of them), a limit per quantity (`min`, `max` or both) and an analog channel's own levels (optional); `levels` (optional): the levels of every analog channel without its own (absent: 10 % and 90 % of its amplitude, base to top), `{"lo": X, "hi": Y, "absolute": B, "of_view": B}` - X and Y values in the channel's unit when `absolute`, else shares 0 to 1 of its amplitude in the stretch measured (base to top: the most common value in the lower and the upper half of its range, or its least and most when it dwells at neither), or of its vertical scale shown when `of_view` (optional, false); `buses` (optional): the buses whose value is measured too, `{"Parallel": NAME}` (a bus of the viewer's channel layout, §5.5) or `{"Words": {"claim": C, "layer": L, "field": F}}` (the values of a layer of the viewer's analysis), their rows in `lines` under the names the viewer gives them; `claims` (optional): which bus each C of `buses` is, `{"claim": C, "protocol": P, "lines": [CHANNEL, ...], "nth": N}` (its channels by name, sorted; `nth`, absent for 0: which of the buses alike) - a reader whose analysis has its buses in another order finds it by this, and C counts only where this does not say; the writer gives a bus its own last analysis did not have (a range narrowed to) a C past that analysis's buses |

The quantities and the unit of their limits:

| Quantity | Channels | Unit | Checked |
| --- | --- | --- | --- |
| `edges` | logic | a count | once over the range measured |
| `frequency` | both | Hz (logic: 1 / the mean period; analog: the crossings of the levels' middle) | once |
| `high_share` | logic | a share, 0 to 1 (the time high) | once |
| `period`, `high`, `low` | both | seconds (analog: at the levels' middle) | each period (rising edge to rising edge), each high and low pulse |
| `duty` | both | a share, 0 to 1 | each period |
| `min`, `max`, `mean`, `rms`, `ac_rms`, `pp`, `top`, `base`, `amplitude` | analog | the channel's unit | once (a failed `min` or `max` is shown at its sample) |
| `rise`, `fall` | analog | seconds (between the two levels `levels` sets: 10 % and 90 % by default) | each one |
| `overshoot`, `undershoot` | analog | a share of the amplitude, 0 to 1 (each high's most above the top, each low's most below the base) | each one |
| `value` | a bus | a number | each stretch of one value (a parallel bus), each word (a layer) |
| `custom` | an item of one's own (`custom`) | its unit | once (an item over the range), or each cycle (an item on each cycle) |

- `custom` (optional): the measurements table's items of one's own, in its order after the channels, each `{"name": NAME, "expr": EXPR, "unit": UNIT, "each": CHANNEL, "provider": P}`: a row named NAME (not a channel's or a bus's name, without a dot), worked out by the provider P (absent: `"expr"`, an expression) once over the range measured, or on each cycle of the channel `each` (a logic channel's: a rising edge to the next; an analog channel's: a rising crossing of the middle of its least and most over the range to the next, with a tenth of that swing for hysteresis; absent: once), its values in UNIT (absent: the expression's own). Its limit is under its name in `lines`, quantity `custom`. An expression is a number made of numbers, `+ - * /`, brackets, `abs`, `sqrt`, `log10`, `span` (the window's seconds), over the window an analog channel or an expression of them as a math line's (§5.5) through `mean`, `min`, `max`, `rms`, `pp`, `sd` or `area` (its integral, unit × s), a logic channel through `edges`, `rises`, `falls`, `high`, `low` (seconds), `first_rise`, `first_fall`, `last_rise`, `last_fall` (seconds from the window's start), `CHANNEL.QUANTITY` (the table's value over the range: a quantity of each cycle its mean) and another item by its name alone (its value in the same cycle when both are on each cycle of the same channel, else its value over the range; an item reading itself through others is not worked out); a channel's name with other characters between `"` or `` ` ``. For the provider `"python"` EXPR is `FUNCTION(CHANNEL, ...)`, a Python function of the files the desktop app was started with (or `measure --measures` of the command lines) called on each window with those channels (src/wireskein/measures.py). One that does not read, names a channel not there or a provider a reader has not is kept as it is and not worked out.
- It names channels by their names in `capture.json`; a quantity a channel's kind has not is not used.
- WireSkein's GUI writes it with the markers (§5.2; the same rewrite of the file) once something was set, and reads it when the file is opened. Another recording opened with the same channels keeps the setup it had; one of other channels starts with none.

### 5.8 A run's verdicts on the capture (`verify/verdicts.json`)

The verdicts of a test run's checks on this capture (each section's span, its worst status and its checks), written by `wireskein verify --mark` ([run format](run-format.md) §3), so that a viewer shows OK / NG on the time axis from the recording alone, without the run directory. It is optional: the capture's meaning does not depend on it, and readers that do not know it ignore it (§2.2). Defining it does not change `format` (§7).

A UTF-8 JSON object.

| Key | Type | Meaning |
| --- | --- | --- |
| `format` | string | `"wireskein-verdicts/1"`. Readers MUST NOT use one with an unknown value (they leave it alone, as an unknown entry) |
| `by` | string | What wrote it (`"verify"`) |
| `verdicts` | array | Verdicts (table below), in the run's sections' order |

Verdict:

| Key | Type | Meaning |
| --- | --- | --- |
| `t`, `end` | integer | The section's span on this capture, ticks of `part` (from that part's tick 0; the whole part when the capture was assigned to the section whole). A section across parts read as one (§3.4) has a verdict in each |
| `part` | integer | The part (§3.4, from 0) |
| `path` | string | The section's path (`"test/step"`) |
| `status` | string | The worst of its checks' statuses there: `"ng"`, then `"unchecked"`, `"ok"`, `"measured"` (run format §3) |
| `checks` | array | Its results on this capture, in the report's order: `check` (the check's kind), `status`, `reason` (when there is one). A result of no capture of its own (a test's own verdict without one, say) counts on each capture of the section |

- `verify --mark` replaces the entry whole each time (an empty `verdicts` when the run has none on the file any more). Sections without a result on the capture have no verdict.
- `convert` of a part or an excerpt cuts the verdicts as markers' spans (§5.4).
- WireSkein's GUI draws them as the run's sections on the time axis (in the colours of the statuses, its checks in the tip, the next / previous NG, NG on the overview) when no run is open, and keeps the entry as it is.

### 5.9 The range a viewer analyzes alone (`view/analysis.json`)

The ticks of a part that a viewer's automatic analysis and its decoding read alone (*Analyze the selection only*: the lines' changes outside left out, their levels held), kept with the recording so that the next opening reads the same stretch. It is optional and only a viewer reads it: the capture's meaning does not depend on it, and readers that do not know it ignore it (§2.2). Defining it does not change `format` (§7).

A UTF-8 JSON object.

| Key | Type | Meaning |
| --- | --- | --- |
| `format` | string | `"wireskein-view-analysis/1"`. Readers MUST NOT use one with an unknown value (they leave it alone, as an unknown entry) |
| `ranges` | array | `{"part", "t", "end"}`: part `part`'s ticks [`t`, `end`] (`t` < `end`) analyzed alone; one a part at most. A part with none is analyzed whole |

- WireSkein's GUI writes it with the markers (§5.2; the same rewrite of the file) once a range was set, each part's as it was set there (an empty `ranges` once they are all let go), and reads it when a part is opened (its first analysis reads that range).
- `convert` of a part or an excerpt cuts the ranges as markers' spans (§5.4).
- **The range shown (a narrowed view).** An element of `ranges` with `"shown": true` is the range a viewer shows of that part (*Narrow*: the waveform, the overview, the lists and the analysis are of that range only; the recording's data does not change). At most one a part, and it may stand beside the part's analysis range (an element without `shown`). A part with no analysis range has its shown range analyzed alone. A writer puts the analysis range first when a part has both (a reader that does not know `shown` takes the part's first element as the range to analyze, so it analyzes the same range in either case). The element is removed when the view is not narrowed any more.

### 5.10 Callouts over the waves (`view/callouts.json`)

Boxes of text a user put over the waves, each with an arrow to a time on a channel ("this ACK is late", "the reset
here"), kept with the recording so that the next one who opens it sees them where they were. Unlike a marker (§5.2), a
callout points at one channel and its text is shown on the waves. It is optional and only a viewer reads it: the
capture's meaning does not depend on it, and readers that do not know it ignore it (§2.2). Defining it does not change
`format` (§7).

A UTF-8 JSON object.

| Key | Type | Meaning |
| --- | --- | --- |
| `format` | string | `"wireskein-view-callouts/1"`. Readers MUST NOT use one with an unknown value (they leave it alone, as an unknown entry) |
| `callouts` | array | Callouts (table below), in the order they were made |

Callout:

| Key | Type | Meaning |
| --- | --- | --- |
| `t` | integer | The arrow's tip: a tick of `part` (from that part's tick 0); with `end`, the range's start |
| `end` | integer (optional) | A range's end (after `t`): the callout points at ticks [`t`, `end`), the arrow at their middle, the range drawn as a band on the channel (on the time axis: along the lanes' top). Absent: one tick |
| `line` | string or null (optional) | The channel the tip points at, by its name in `capture.json` or a viewer's line of `view/layout.json` (§5.5). Absent or null: the time axis (the top of the lanes) |
| `text` | string | The box's text (lines split by `\n`) |
| `dx`, `dy` | number (optional) | Where the box's middle is from the tip, in pixels of the screen (x to the right, y down), so that it reads the same at any zoom. Absent: 24 and -30 |
| `color` | string (optional) | `"#rrggbb"`: the box's and arrow's colour |
| `w`, `h` | number (optional) | The box's size in pixels of the screen as made (both or neither; at least 24 × 16): a viewer draws it `w` wide, its text wrapped to that width (at a space, else beside a wide character, else within a word), and `h` tall or as tall as the wrapped text. Absent: its text's, not wrapped |
| `more` | array (optional) | More arrows from the same box, each `{"t", "end", "line", "color"}` as the callout's own (`end`, `line` and `color` optional; `color` `"#rrggbb"`, that arrow's and its band's, absent: the callout's): the same thing pointed at on several channels or times. Absent: none |
| `part` | integer (optional) | The part (§3.4, from 0). Absent: part 0. In a file of two parts or more, writers always give it |

- A viewer that does not show the channel `line` (hidden, or not in the file) points the arrow at the time axis (each
  arrow of `more` too).
- WireSkein's GUI writes it with the markers (§5.2; the same rewrite of the file, and a callout changed is unsaved
  as a marker is) once there were callouts (an empty `callouts` once they are all gone), and reads it when a part is
  opened.
- `convert` of a part or an excerpt cuts the callouts as markers (§5.4): one without `end` as a point, one with it as
  a span; a `line` naming a channel not written becomes null. Each arrow of `more` is cut the same way (one outside
  left out) when its callout is kept.

### 5.11 The mask a viewer tests an analog line's sweeps against (`view/mask.json`)

An oscilloscope's mask for a recording: on a viewer's persistence panel, an analog line's periods are drawn over each
other (sweeps, each about a crossing of a trigger level at its middle), and each sweep is tested against a band the
line must stay in and polygons it must not go into. This entry keeps the polygons drawn by hand, the band kept from a
range known to be good and the band's settings, so that the next opening tests the same way. It is optional and only a
viewer reads it: the capture's meaning does not depend on it, and readers that do not know it ignore it (§2.2).
Defining it does not change `format` (§7).

A UTF-8 JSON object.

| Key | Type | Meaning |
| --- | --- | --- |
| `format` | string | `"wireskein-view-mask/1"`. Readers MUST NOT use one with an unknown value (they leave it alone, as an unknown entry) |
| `mask` | object | The mask (table below) |

The mask (each key optional):

| Key | Type | Meaning |
| --- | --- | --- |
| `line` | string or null | The analog channel the persistence showed when the mask was last changed (its values are that line's), by its name in `capture.json` or a viewer's line of `view/layout.json` (§5.5). A viewer shows that line again when it is there. Absent or null: the viewer's first analog line |
| `band` | boolean | Whether the band is tested (false: the polygons alone). Absent: true |
| `y_tol` | number or null | The band's reach up and down from the line, a value as shown (at or above 0). Absent or null: a twentieth of the line's swing |
| `x_tol` | number or null | Its reach each side in time, in seconds (at or above 0). Absent or null: a 128th of a sweep |
| `kept` | object or null | A band kept, tested against in place of the one made from the sweeps: `line` (string, the line it was made on), `span` (number above 0, the ticks of a sweep it was made over), `lo` and `hi` (arrays of numbers of one length, at least one: each column's least and most allowed, as shown, from the sweep's left end to its right; a viewer drawing another number of columns takes each of its columns as the least / the most of those it covers). Absent or null: none |
| `polygons` | array | Polygons the line must not go into, at most 32: each an array of 3 to 256 corners in order, each `[x, y]`: `x` across the sweep (0 its left end, 0.5 the trigger's crossing, 1 its right end), `y` a value of the line as shown. Inside by the even-odd rule. Absent: none |

- What does not read is left out as if it were not there (a reach not a number at or above 0, a band kept whose edges are not of one length of finite numbers, a polygon not of 3 to 256 finite corners with `x` in 0 to 1, a polygon past the 32nd); the rest is used.
- Whether the test is on is not kept: a viewer turns it on by the user's hand.
- WireSkein's GUI writes it with the markers (§5.2; the same rewrite of the file, and the mask changed is unsaved as a marker is) once it holds something other than the defaults (written back with the defaults once all is gone), and reads it when the recording is opened (`wireskein._fileformat.view_mask` reads it in Python).
- `convert` of a part or an excerpt carries it as it is (its places are across a sweep, not ticks).

### 5.12 The pass conditions a capture was asked to meet (`view/conditions.json`)

The conditions the capture's form asked the result to be judged by (docs/app.md §3.3): kept with the
recording so that whoever opens it, and `summary`, judge it the same way. It is optional: the capture's meaning does
not depend on it, and readers that do not know it ignore it (§2.2). Defining it does not change `format` (§7).

A UTF-8 JSON object.

| Key | Type | Meaning |
| --- | --- | --- |
| `format` | string | `"wireskein-view-conditions/1"`. Readers MUST NOT use one with an unknown value (they leave it alone, as an unknown entry) |
| `conditions` | object | Each condition asked, its key with `true` (absent or not `true`: not asked) |

The conditions:

| Key | Holds when |
| --- | --- |
| `all_found` | each bus to measure is found, confirmed or likely, on its lines (the buses of `view/hints.json`'s `buses`, §5.6: a check each); with none listed, a bus is found at all |
| `no_errors` | no bus found has an item that failed its checks |
| `no_loss` | the recording is complete (§3.4) |

- The summary (`wireskein-summary/1`, `summary` on the command line, the apps' result summary) judges them into its
  verdict under the path `conditions`, a check each by its key, an NG with its reason; `all_found`'s and
  `no_errors`'s wait for the analysis.
- WireSkein's GUI and the web app write it with the capture (the form's conditions, with what to measure as
  `view/hints.json`), and with the markers when the recording is saved; `capture --preset` writes it from the preset
  (both engines). `convert` of a part or an excerpt carries it as it is.

## 6. Relation to other formats

- **sigrok `.sr`**: one rate for all channels. On export, slow channels are padded to the tick rate. Each channel's `step` and `phase`, the exact `tick_hz`, `id` and `meta` go into `wireskein/sr-extra.json` inside the `.sr` (`"format": "wireskein-sr-extra/1"`). Attachments, notes and unknown entries (§2.2) also go into the `.sr` under the same names (the names of unknown entries are listed in `extras` of `wireskein/sr-extra.json`). sigrok ignores all of them. WireSkein reads them back and restores the original capture.
  - Export supports up to 32 logic channels.
  - A channel name that the `.sr` cannot hold (a line break, a space at either end, a backslash) is written there without it, and all the names go as they are into `names` of `wireskein/sr-extra.json` (an array: the logic channels, then the analog ones, in the `.sr`'s order).
  - The `.sr` is written at one rate because sigrok cannot correctly read an `.sr` with multiple devices (`[device N]`) at different rates (sigrok-cli 0.7.2). sigrok ignores unknown entries, so the true rates can travel in the bundled `wireskein/sr-extra.json`.
  - **Analog**: `.sr` analog is float32 voltage at the same rate as logic.
    - On read, it becomes `analog-f32` (`rate_hz` is the `.sr` rate, `t0_ticks` is 0).
    - On write, only channels whose sample times line up with the tick (`tick_hz / rate_hz` and `t0_ticks` are integers) are written, and slow ones are padded to the tick rate. If any channel does not line up, the export refuses.
    - `analog` is written as voltage using `zero` and `scale_nv`. Without them, the export refuses. The raw values and `acquisition` go into `wireskein/sr-extra.json` and are restored as `analog` on read-back.
- **VCD**: writes only change points, so channels at different rates can be written without padding.
  - `$timescale` is the largest unit (1, 10, 100 × s to fs) of which the tick period is an exact integer multiple. Examples: 20 MHz (50 ns) gives 10 ns; 160/3 MHz (18.75 ns) gives 10 ps.
  - Analog is written as `real` variables (voltage; the raw value if there is no conversion).
  - The exact tick, each channel's `step` and `phase`, `acquisition`, `id`, `meta`, and the analog rates and starts go as JSON into `$comment wireskein {...} $end` (`"format": "wireskein-vcd-extra/1"`). Other tools ignore it; WireSkein reads it back and restores them.
  - A name in a VCD is one word: `Channel 0` is written `Channel_0` (a second channel that would be named the same, `Channel_0_2`). When a name is anything but letters, digits and `_` (with one bit's number in `[ ]` or without), all the names go as they are into `names` of the comment (an array, in the order of the variables), and WireSkein reads them back.
  - Attachments and notes cannot go into VCD. `convert` reports this.
  - When reading VCD from other tools:
    - The tick is the greatest common divisor of the change times. A simulator's times are exact, not samples, and that divisor may be a whole bit: there it is divided (by 10 at most) so that no level is shorter than 10 ticks. A simulator's is a VCD whose `$version` names one, or that has scopes in one another or variables of a kind other than `wire` and `real`.
    - A change there and back at one time (the steps of no time a simulator writes) is no change; the level at time 0 is the last one given for it. A time earlier than the one before it refuses the file.
    - 1-bit variables become logic; vectors become one channel per bit (`NAME[k]`, k as the declared range numbers it, `[15:8]` or `[0:7]`; without one from 0 at the right; one wider than 4096 bits is not read, and its name is shown). Signals of one name in several scopes are named with their scopes from where these part (`clk`, `dut.clk`). x and z are read as 0, and their count goes into `meta.vcd_x_or_z`.
    - `real` is read as analog only when the change interval is constant (a sampled signal). Others are not read; their names are shown (so as not to create samples that do not exist).
  - sigrok reads `$timescale` as the sample rate (100 MHz in the 20 MHz example above; the change positions are the same).
- **Other formats**: converted to a WireSkein file outside, with `wireskein.capture` (`logic`, `analog_volts`, `Part`, `Capture`, `write`; [extending](extending.md) §1).
- **Run (record)**: a test run saves each capture as `cNNNN.wireskein` (run format `wireskein-run/1`, [run format](run-format.md)). If a run kept appending to one zip, a crash midway would leave the zip's central directory unwritten and make the whole thing unreadable. So a run stays a directory, with a separate file for each capture.

## 7. Versioning

- Additions that readers can read under the current rules without misinterpreting them (new `meta` keys, new `encoding` values, new parts, new optional entries) do not change `format`.
- Other changes (changing the meaning of existing keys or the required entries) increment the `format` number. Readers do not read files with an unknown number (§2.1).
- There are no minor numbers within a version. Additive changes are absorbed by the rule that readers ignore what they do not know (§2.2, §3.2).
- Until WireSkein version 1, incompatible changes are allowed, and files with old numbers are not read ([design decisions](design.md) §1). The number stays `wireskein/1` until the official release (it is not raised for incompatible changes before then).
- Defining a reserved part (`verify/`, `view/`, §2.4) is an additive change (`view/layout.json`, §5.5, was one).
