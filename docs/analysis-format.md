# wireskein-analysis/1: a capture decoded with known roles

`wireskein decode CAPTURE --spec SPEC [--out FILE]` (CAPTURE: a WireSkein file, a `.sr`, a VCD or a format added) (Python: `wireskein.decode.decode_file(path, spec)`) writes
this document. It is made to be kept: beside the capture and its run in a data repository, read later by tools
that know nothing of wireskein's internals.

`wireskein analyze` finds what a capture holds and claims only what the evidence carries; a short case (one
transfer) is too little to claim, and its claims are empty. When the wiring is known, the decode of exactly those
roles is what is wanted, however weak the evidence (verify does the same). `decode` gives that, and says how well
the lines fit, whether analyze would have claimed it, and what was not read or not seen.

## 1. Spec

On the command line a spec of buses alone can be written short, `--spec 'i2c(SCL,SDA) spi(clk=SCK,mosi=MOSI,cs=CS,mode=0) uart(RX,115200,8n1)'`: a bus is `PROTOCOL(ITEM,...)`, an ITEM a line (`LINE`, in the order of the protocol's roles, those it cannot do without; `ROLE=LINE` for any of them) or a setting of `params` (`SETTING=VALUE`; for a UART the baud and the frame `8n1` by themselves). A role or a setting the protocol has not is an error. The document's `spec` holds it as the JSON below. `analyze --require` takes a bus and its lines alike.

```json
{"buses": [{"protocol": "i2c", "pins": {"scl": "SCL", "sda": "SDA"}},
           {"protocol": "spi", "pins": {"clk": "SCK", "mosi": "MOSI", "miso": "MISO", "cs": "CS"},
            "params": {"mode": 0}}],
 "lines": ["DRDY"],
 "devices": ["i2c/**"],
 "depth": "device"}
```

| Key | Meaning |
| --- | --- |
| `buses[].protocol` | An analyzer's name (`i2c`, `spi`, `uart`, ...) |
| `buses[].pins` | Role → channel name. Every pin must be in the capture (else an error). The decode used is the one on exactly these pins. An analog channel is read as logic (`thresholds`) |
| `thresholds` | Optional. `{NAME: V or [LOW, HIGH]}`: the volts an analog channel is read as logic at (two: a hysteresis); `--threshold NAME=V` on the command line gives the same, over the spec's. Without it, a channel the spec names is read at a threshold found from its samples (`thresholds_found`, §2.1), and one whose samples have no two levels is an error. Only the analog channels named are read |
| `buses[].params` | Optional. Passed as hints (`baud` for `uart`, ...). For `uart`, give `baud`: a line with too little on it to tell its settings by (one byte, or the same one again and again) is read then too, as 8N1 where `data_bits` and `parity` do not say otherwise. A 1-Wire is read from one reset on (whether a device answers it: `presence`), a DALI from one frame, a PS/2 from one byte. For `spi`, `mode` (0–3) picks the sampling edge; without it the mode is read from the lines (capture-test-guide §4.5; where they say too little, the edge farther from the data's changes, and the rising one where the data does not change), `cs_active` for an active-high CS, `bit_order` (`msb`, the default, or `lsb`: random data does not tell it), `freq_hz` (the clock expected: a clock too fast for the rate is said as `undersampled` with `given_hz`, §3.1). Its data lines are `mosi` / `miso`; `data0` / `data1` are taken too, in either order. Buses may share lines: one SPI bus with a target on each CS is one bus each, CLK, MOSI and MISO in all (§3.3). For `i2c`, `freq_hz` (SCL's rate) sets how far one slow edge's crossings may spread (a third of its half period, at most 1000 ns, t_r; measured from the clock around each edge without it; none below 5 MS/s). I2C is always read as an I2C input sees it: pulses shorter than 50 ns (t_SP) left out (but an SCL high where a clock is due, with a whole low on either side: a clock a slow rise clipped short, which the devices took as one), a slow edge crossing the threshold more than once read as one at its last change (`params.deglitch`: `i2c_input` when that changed anything) |
| `split` | Optional. How a long part is read in pieces ([long captures](long-captures.md) §3): a dict, `"key=value,..."` or `"off"` |
| `buses[].layers` | Optional. Lower layers to give in `result` beside the final one, by name (`bits`: every sampling edge `t` and its value; `frames`; SWIO's `pulses`: each pulse's start, width and short/long; `*`: all) |
| `buses[].idle_s` | Optional. Activity apart by more than this is two bursts (§3.3). Default: 16 bit times of the bus, or 1 ms when it has none |
| `lines` | Lines kept as their changes (DRDY, INT, ...) |
| `devices` | Device packs to try on the buses (as `analyze --devices`) |
| `depth` | How far up the results go: `transport`, `frames`, `protocol`, `device` (default) |

On the command line a key that is none of these is refused, and a spec with neither `buses` nor `lines`; a setting in `params` that the protocol does not have is noted on stderr and changes nothing.

## 2. Document

```json
{"format": "wireskein-analysis/1",
 "wireskein": "...",
 "spec": {...},
 "capture": {"file": "c0001.wireskein", "sha256": "...", "id": "...", "tick_hz": [1000000, 1],
             "complete": true, "layout": "timeline", "parts": 1},
 "parts": [{"part": 0, "ticks": 8192, "tick0": 0, "start_ns": 6061908000,
            "buses": [...], "lines": [...], "undeclared": [...], "claims": [...]}]}
```

| Key | Meaning |
| --- | --- |
| `format` | `"wireskein-analysis/1"` |
| `wireskein` | The version that wrote it. A later version may decode the same capture better: keep the capture to remake it |
| `spec` | The spec as used, defaults filled in: `lines` (`[]`), `devices` (null when none), `depth`, each bus's `params` (`{}`); `thresholds` and `split` where they were given |
| `capture.file`, `sha256`, `id` | Which capture (its file name, its bytes, its capture id) |
| `capture.tick_hz` | Ticks a second, as numerator and denominator |
| `capture.complete`, `lost` | As in the capture (wireskein-format §3.4). A capture that lost data is a failure: the results of the parts taken are kept for reference |
| `capture.layout`, `parts` | How the parts are laid out, and how many |
| `parts[]` | One entry a part, or a run of parts that follow on without a gap read as one (wireskein-format §3.4). Analysis never crosses a gap. A part of more changes than the split's `max_edges` is read in pieces and has `split` ([long captures](long-captures.md) §3.2) |

Units: every tick (`s`, `e`, `t`, `tick`, `*_ticks`, the items of `lines[].edges`; elsewhere `edges` counts changes) is an integer count of the capture's ticks
(`capture.tick_hz`) from the part's tick 0, but for `scl_low_ticks` (a median, a number); a key ending in `_ns` is in
nanoseconds, `_hz` in hertz, `_s` and `analysis_seconds` in seconds. Bytes are lower-case hex strings.

### 2.1 A part

| Key | Meaning |
| --- | --- |
| `part` | Its number, from 0 (of a run: its first part's) |
| `parts` | For a run of parts joined: its first and last part's numbers. Its ticks then run on from the first part's tick 0 across the others |
| `ticks` | Its length in ticks. Every tick below counts from this part's tick 0 |
| `tick0` | Where it starts after the first part's tick 0 (in a timeline) |
| `start_ns` | Its tick 0 on the probe's clock, when the capture gives it. A tick `s` is at `start_ns + s / tick_hz` seconds × 1e9 |
| `start_uncertainty_ns`, `boot_id` | As in the capture's part, when given (wireskein-format §3.3) |
| `buses[]` | One entry a spec bus, in the spec's order (§3) |
| `lines[]` | `{"pin", "initial", "edges"}`: the level before the part, and each change's tick |
| `undeclared[]` | Pins the spec does not name that changed: `{"pin", "edges", "s", "e", "bursts"}` (bursts apart by over 1 ms; in a part read in pieces `s` and `e` may be null) |
| `split` | A part read in pieces: how it was cut ([long captures](long-captures.md) §3.2) |
| `thresholds_found` | The analog channels read as logic with no volts given: `{NAME: [LOW, HIGH]}`, the threshold found from the part's samples (a part where the line is at rest all along: the one found in the first part that has it) |
| `claims` | analyze's claims on pins the spec does not name, for reference (as `analyze`'s export). Left out when none |

## 3. A bus

```json
{"protocol": "i2c", "pins": {"scl": "SCL", "sda": "SDA"},
 "decoded": true,
 "params": {"sample_edge": "rise"},
 "fit": {"score": 0.0647, "claimed": false},
 "result": {"transactions": [{"s": 211, "e": 301, "addr": 80, "rw": "write", "addr_ack": false, "bytes": "",
                              "acks": [], "start_cond": "S", "end_cond": "P", "scl_low_ticks": 6.0,
                              "scl_waits": []}]},
 "uninterpreted": [],
 "idle_ticks": 160}
```

### 3.1 decoded, params, fit

- `decoded`: `false` when nothing on these pins decodes as this protocol; `result` is then empty and every burst on
  the pins is uninterpreted. Said, not left out.
- `roles_unknown`: `{"given": [...], "roles": [...]}` when a clocked protocol (I2C, SPI, RVSWD) is given a role it does
  not have (`swdio` for RVSWD, whose roles are `clk`, `dio`): such a role hints nothing, and the bus is read only where
  its lines alone show it. Buses that name one pin under two protocols are each read (analyzed apart).
- `reads_as`: for a bus with `decoded: false`, or one analyze would not have claimed with over half of its lines'
  changes unread (an SPI's clock and data swapped), what its lines do read as when nothing is asked of them:
  `[{"protocol", "roles", "verdict", "params"}, ...]`, the buses confirmed or likely on those lines alone. SCL and SDA
  the wrong way round, or a UART's baud that is not the line's, are told by it. Absent when nothing is found, and in a
  part read in pieces.
- `params`: what the decoder chose (the sampling edge, a UART's baud, ...). A UART whose characters' last bit is the
  parity of the others has `parity` (`even` or `odd`) and `data_bits`, its bytes without the parity (7 data bits and a
  parity are as long as 8 without one; `L` is the character's length in bits, start and stop included). One whose
  zeros are short pulses (IrDA's infrared, the KNX bus) has `pulses` (`irda` or `knx`) and `pulse_s`, how long they
  are; its characters are those of the plain UART the pulses stand for. The keys
  named here and in §3.2 are the format's; the others are the engine's own and differ between the engines (§5): the
  Python engine gives an I2C bus `sample_edge` and `declared`, the Rust engine `deglitch`.
- `fit.score`: how well the lines fit, 0–1 (analyze's score). Low on a short case: it measures evidence, not
  correctness.
- `fit.claimed`: whether analyze, finding things alone, would have claimed this very decode; `fit.verdict` then
  gives its verdict (`confirmed` / `likely` / `ambiguous`).

- `reading`: how well the bus read, in counts one acts on ([capturing](capturing.md)): `frames` (read frame by
  frame), `ok` (their checks held), `unanswered` (a frame no target answered), `restored`, `repaired` (frames read with
  a lost clock restored, with glitch clocks dropped), `unread` and `unread_edges` (stretches no frame read, their
  changes), `empty_selections` (how many, below), `rate_ok` (every clock speed sampled well enough); for a bus with a
  `clk` role (SPI, RVSWD, SWD, ...; not I2C, whose clock is `scl`) also `glitches` (the clock's pulses of
  a sample where the clock is slow enough that no half of it is that short) and `ringing` (data line → its pulses
  under 3 samples at a clock slow enough that no bit is that short; every line but the clock, a CS too), with the
  changes they are counted in
  (`clock_edges`, `data_edges`) and the changes in them (`glitch_edges`, `ringing_edges`), and their share:
  `glitch_share`, `ringing_share`
  (data line → share), `noisy` when one is over 1 %: noise, a reflection, a neighbouring line picked up or a ground
  far away. A count grows with the capture; the share is what to judge by. For I2C also
  `same_sample`: how often SDA changed in the same sample as an SCL edge (its setup or hold under a sample: it may
  read as a START or STOP that is not there; the controller's waveform, or a rate too low for it). Every bus also
  `line_changes` (line → `changes`, the tick of its `last`), and, when it happened, `stopped` (`line`, `tick` of its
  last change, `others_after`: a line silent while the bus's other lines changed 16 times or more after it, and started again after a pause: the rest of its own last transfer does not count) and
  `oscillating` (`line`, `s`, `e`, `changes`: 1000 changes or more in a row, each within 2 samples of the one
  before): neither is a bus at work, but an input stuck or swinging, or a line come loose; `glitch_filter_ns` with
  them when the capture says the probe filtered its lines (a glitch filter can lock up or oscillate on slow, noisy
  edges). analyze's claims give it too, without `unread`, where the claim has a `clk` role (and an RVSWD or SWIO
  claim, with `unread`): not an I2C or UART claim (those give only the keys below). In pieces, the counts are each
  piece's in its own ticks, summed; a line stopped is judged on the pieces after its last change.
  analyze's claims of a reader that cuts frames before reading them also give `framed` (the frames it cut; RVSWD: the
  clock's bursts between idles; I2C: START to STOP or a repeated START, the one the capture ends in left out; UART: the
  characters from their start bits; SPI: the select's windows, or the clock's bursts without one, a window the capture
  starts or ends in - or a burst nearer either end than four half periods of the clock - left out), `fit` (those that
  fit a frame of the protocol and were read: RVSWD a form's length, I2C 9n or 9n + 1 clocks (and 9n + 2 after a NACK, where the controller does so every time), UART a stop bit at the
  stop bit's place, SPI 8n sampling edges) and, for RVSWD and I2C, `bit_coverage` (RVSWD: the share of the bits
  inside the frames the reading explains; I2C: of SCL's clock pulses - a rise after a low and before a high each at least
  half their median in the frames, no spike's - from the first START or STOP on, the share inside the frames it
  counts; a START never closed is left out where SCL runs to within four half periods of the capture's end (a
  transfer the capture cut), else its pulses are in no frame: a clock run where the conditions were lost is unread;
  0-1). An RVSWD or SWIO claim gives `dm_checked` and `dm_broken`:
  the debugger's runs of memory accesses (an Access Memory command with aampostincrement, run again at each access of
  data0 with autoexec) whose next address it wrote or read back, and those where that address is not the one the
  accesses read leave it at (a burst read short or not at all, a read lost or made up). A claim whose upper readings
  check what it read gives `upper_checked` and `upper_broken`: the checks made and those that failed - SD on SPI
  (`sd`): each command's CRC7 where the card checks it (CMD0 and CMD8, and every command once CMD59 turned CRC on),
  and with CRC on each whole data block's CRC16; a device pack the bus fits (`identified` or `consistent`): each
  command its table names or not, and each CRC of its answers. Under 95 % of any (frames fitting, bits explained, runs
  holding together, upper checks holding), the claim is at most `likely`, whatever its score
  ([design](design.md) §3.3).
- `empty_selections` (SPI with a CS): `[{"s", "e"}]`, the selections (CS at its active level) with no change on the
  bus's other lines in them. Their CS changes are not uninterpreted.
- `clock_speeds` (a bus with a `clk` role): the speeds its clock ran at, from the frames it read (each frame's `period_ns`
  and `high_ns`, medians over its clocks, so a reflection's glitch does not count, are on the frame): frames whose
  periods are within 1.25 times a speed's fastest are that speed, wherever they are. Fastest first, each
  `period_ns`, `freq_hz`, `high_ns`, `low_ns` (medians), `frames`, `s` and `e` (its first frame's start, its last's
  end), and `rate_ok`: false when its high or low lasts under 3 samples, so a high may fall between two samples and
  its clock be lost (a debugger's speed changes on the way: a WCH-LinkE connects slowly, then reads fast).
- `undersampled`: when a speed is too fast for the rate (`rate_ok` false): `clock`, `rate_hz`, `frames` (read at
  such speeds), `period_ns`, `high_ns`, `low_ns` (the worst of them), `least_rate_hz` (3 samples in the shorter of
  its high and low: none lost) and `best_rate_hz` (5: about 10 a period of an even clock), from the high and low as
  measured at this rate, `restored` (RVSWD frames read with a lost clock restored); `given_hz` when it is the hint's
  expected clock (an SPI bus's `freq_hz`) that is too fast for the rate, the halves then half its period. Frames a clock short are read only
  where that leaves one reading (every place the clock may have been lost, about as likely, gives the same bits, and
  they pass the checks); the rest are unread. `decode` and `analyze` say it on stderr too.

### 3.2 result

The layers of analyze's export (`--mode final`, at `depth`), with ticks from the part's tick 0:

| Protocol | Layers |
| --- | --- |
| `i2c` | `transactions`: `s`, `e`, `addr`, `rw`, `addr_ack`, `bytes` (hex), `acks`, `start_cond` (S / Sr), `end_cond` (P / Sr / null: open at the part's end), `scl_low_ticks`, `scl_waits` (`[{after_word, bit, ticks, s}]`), `restored` (the Python engine only, §5: the ticks of clocks restored: clipped by a slow rise shorter than a sample, put where one reading is left); `complete: false` and `pending_bits` for one cut by the part's end, and for one a clock short with an SCL wait in it, with `clock_lost` (the wait's tick: a controller that gave up waiting for a target stretching the clock clocked on unseen, where in the wait not known, so the two may have counted the bits after it apart): its words from the one the wait falls in or before are not read, their bits as sampled in `pending_bits`, its `end_cond` kept |
| A protocol of your own ([protocols](protocols.md)) | Under its bus, by its name: `{"messages", "checks_passed", "checks_failed"}`, shown when its checks held, and then the bus's final reading |
| `spi` | `transfers`: `s`, `e` (the first and last sampled bit), and each data pin's bytes in hex under its channel name. One that began before the recording is counted in bytes from its end, and `s` is the first bit of its first whole byte. `sd` beside it when SD commands were read (capture-test-guide §4.8): `s`, `e`, `cmd` (`CMD17`, `ACMD41`), `arg`, `r1` (null: no answer; `answered: false` where eight bytes went by without one), `resp`, `ncr`, `crc_ok`, `blocks`, and `text`, what it does and what came of it (`CMD8 check voltage: ok`, `ACMD41 start: ready`, `CMD17 read block 0`, `CMD0 reset: no answer`). A card that never says a word is read by what it is asked: CMD0, and every command's CRC7 right. With a CS, `modes`: the two modes of SCK's idle level, each with `readable` (no data line changes at its sampling edges) and the `bytes` it reads (MSB first); `modes_ok` the readable ones. One readable mode tells the mode; readable modes with the same bytes need not be told apart. `params.load`: the line whose pulse loads the inputs of a shift register read in (74HC165, CD4021) before each transfer; its first bit is on the line before the first clock, and its data is `miso`. Roles `clk`, `cs`, and the data lines by direction, `mosi` (the controller's: the line that sends while the other holds still through the first byte in most of the transfers, and in more of them than two lines of random bits would give it but by 1 %, or the one a device definition read commands on, its `command_pin`; the targets of one bus, each on its select, are named alike from all of their transfers) and `miso`; where neither tells, the lines' names do (`MOSI`, `MISO`, `DI`, `DO` and the like; `params.direction: "names"`), and where they say nothing it is `data0` / `data1` with `params.direction: "unknown"`. A display's line that tells its commands from what goes with them (D/C, RS, A0) is `dc`: low (`00`) through each command's byte, high (`ff`) through its data, twice or more, and what it is sent is `mosi`; its bytes are in `transfers` like any data pin's. Where the display has no select, or takes several commands before their data (a small OLED), the line is `dc` only where what is sent reads as a display's commands. A display on three wires has no such line: a bit before each byte says it. Where a select's windows hold the clock in nines, three of them or more (and it is no I2C's), the bus is read so: `params.word_bits: 9`, `params.dc: "first_bit"`, the bytes in `transfers` without that bit and `dc` (`00`, `ff`) beside them, each of `words` with its `dc` (0, 1). A serial flash's bus with commands over two or four data lines (dual, quad SPI; `params.commands: "flash"`; the Rust engine only) is read command by command, and its final reading is `commands`: `s`, `e`, `command` (hex; not there in a continuous read, its command sent once before), `name`, `lines` (`"1-4-4"`: the lines of the command, the address and the data, 0 where there is none), `address`, `mode`, `data` (hex, the bytes put together from all their lines) and `ok` (`false` where its clocks are not what the command asks for, or, with `s` and `e` alone, where no command was read). `phases` says where each part lies: `s`, `e`, `kind` (`command`, `address`, `mode`, `dummy`, `data`: a byte each) with `value` (hex) or `clocks`, each from the middle before its first clock to the middle after its last. The data lines are IO0 to IO3 as `data0` to `data3` (on two lines `mosi` and `miso`). `params.unordered` names those whose order nothing in the recording told (neither what one line answers alone, nor addresses that follow one another, nor the channels' names): they are taken as the channels stand, and `data` is right if that is |
| `uart` | Its `params`: `baud` (of most of its characters), and `bauds` where the line changes its speed on the way: each speed once, in the order they come (`[74880, 115200]`, a boot ROM's and the program's). `nmea` (a GPS's sentences whose checksum held: `s`, `e`, `sentence`, `text`: when and where, `GGA 12:00:00 48.11730 N 11.51667 E, 8 satellites, 545.4 m`; one not known in words as it is), `modbus_rtu` (messages whose CRC held, or of Modbus ASCII whose LRC did, then with `ascii: true`: `s`, `e`, `unit`, `function`, `kind`: `request` / `answer`, left out where the function does not tell; `error`: the code of a refusal; `bytes` with the CRC; `text`: `unit 1: read holding registers 0 to 2`, `unit 1: holding registers 0 to 2 = 17, 4, 65535`), `midi` (at 31250 baud alone: `s`, `e`, `channel` from 1, `bytes` with the first byte a message left out, `text`: `ch 1 C4 on, velocity 100`, the note 60 being C4), `rc` (a radio receiver's frames, SBUS, iBUS and CRSF: `s`, `e`, `kind`, `channels` as sent, `lost` and `failsafe` where SBUS says so, `text` with the channels as pulses, `SBUS: 1500 1200 ... us, failsafe`, `CRSF: link: quality 99 %, -60 dBm, SNR 9 dB`), `modules` (the frames of a module on the line, §3.4: `s`, `e`, `module`, `text`, and of a measurement its `values`), `lines` (the text's lines, as strings, without ticks: how they are cut and timed below the table) or `bytes` (`{"s": [...], "hex"}`; with 9 data bits `hex` holds each character's low 8 and `bit8` its ninth, `"0"` / `"1"` in order: in multidrop use the address flag): the final reading is the first of them read (a GPS's sentences as `nmea`, not as text lines). `--mode all` also has `chars` (`s`, `value`, `ok`: each character, its data bits alone; `parity_ok: false` where its parity does not hold), `blocks` (`s`, `e`, `unit_samples`: stretches read at one bit time, its length in samples) and `breaks` (their ticks) |
| `can` | `frames`: `s`, `e`, `id`, `ide` (1: an extended identifier), `dlc`, `data` (hex, the bytes the DLC carries: up to 64 in CAN FD), `ack`, `ok`; a frame an error flag cut after its CRC, which held, has `ok: false` and `error`, the field cut (`ack_delimiter`: the sender's own flag, nobody having acknowledged; `eof`). `errors`, where there are any: the frames an error flag broke before their CRC: `s`, `e` (the flag's end), `ok: false`, `error` (the field it was read to: `arbitration`, `control`, `data`, `crc`), and `id` and `ide` where they came before that. A CAN FD frame also has `fd: true`, `brs`, `esi` and, with BRS, `data_ratio` (its data phase's rate over the nominal one). A frame that carries a car's diagnostics (OBD-II's identifiers: `7DF`, `7E0`-`7EF`, `18DB33F1`, `18DAxxF1`, `18DAF1xx`) also has `text`, what it asks or answers (`engine speed?`, `engine speed 1726 rpm`, `stored codes: P0133`, `refused: read data, out of range`; a message in several frames, a VIN's, on its last), and `values` (`name`, `value`, `unit`) where it brings some. A line with an FD frame has `params.fd`, `bitrate` and `data_bitrate` (where its frames switch to one rate) |
| `dali` | `frames`: `s`, `e`, `kind` (`forward`: the controller's 16 bits, `backward`: a gear's 8), `data` (the command or arc power byte; the answer), a forward frame's `addr_byte` and its reading `to` (`short` / `group` / `broadcast` / `special`), `address`, `selector` (`command` / `arc_power`), `ok`; role `dali`; a frame a recording's end cuts has `complete: false` and `bits` (how many were read) in place of its reading |
| `dcc` | `packets`: `s`, `e`, `bytes` (hex, the error detection byte last), `address` (1-127, a long one of 14 bits with `long`, `broadcast`, `idle`; an accessory decoder's first byte with `accessory`), `ok` (the error detection byte and the closing bit held); role `track`; a packet the recording ends within has `complete: false` in place of `ok` |
| `cec` | `messages`: `s`, `e`, `initiator`, `destination` (logical addresses; 15: broadcast), `opcode` and `data` (hex, the operands) where the message has them, `acked` (every block acknowledged: 0 by a directed message's follower, a broadcast's left 1), `complete` (its last block's EOM seen); role `cec` |
| `lin` | `frames`: `s` (the break), `e`, `id`, `data` (hex), `ok` (sync, identifier parity and checksum held), `checksum: "classic"` (of the data alone, LIN 1's; else of the identifier too; left out of the diagnostic frames 3C and 3D, whose is always classic), `answered: false` (a header no slave answers: no data); a frame the recording ends within has `complete: false` in place of `ok` and `answered` (its `data` as far as read) |
| `dmx512` | `packets`: `s` (the break), `e`, `start_code`, `data` (hex, the slots), `ok` (of start code CC, an RDM message: its checksum holds); `params.rate_given: "dmx512"` when read at the standard's 250 kbaud rather than at a rate the line's runs gave (slots of one value give none), `params.idle` the line's idle level (1; 0 for RS-485's inverted line); a packet the recording ends within has `complete: false` (its slots as far as read) |
| `swd` | `packets`: `s`, `e` (the first and last sampled bit), `apndp` (`DP` / `AP`), `rnw` (`W` / `R`), `a` (A[3:2]), `ack` (`OK`, `WAIT`, `FAULT`), `data` (OK only), `ok`. A debugger's read of DPIDR behind a line reset that no target answers: `ack` `NONE`, `answered: false` |
| `mdio` | `frames`: `s`, `e` (the first and last sampled bit), `op` (clause 22: `W` / `R`; clause 45: `ADDR` / `W` / `R` / `RINC`), `phy`, `reg` (clause 22) or `dev` (clause 45, the MMD), `data`, `ok`; clause 45's reads and writes also `addr` (the register: the last `ADDR` for the port and device, stepped after each `RINC`; left out before any `ADDR`); `answered: false` on a clause 22 read no PHY answers (the turnaround and the data all ones) |
| `ps2` | `frames`: `s`, `e`, `data` (the byte), `ok` (start, odd parity, stop and, host to device, the acknowledge held), `host` (true: a byte the host sent, read at the clock's rises; the device's own at its falls), `text` (what it says, on the last byte of what takes several: a keyboard's key by scan code set 2 and the US layout's names, `A`, `A released`, `Up`; a mouse's packet, `left, x +5, y -2`; a command and its answer, `set LEDs`, `ACK`, `LEDs: Caps`; none where the bytes are neither surely a keyboard's nor a mouse's); roles `clk` / `data` |
| `sdmmc` | `frames` (SD mode's CMD line): `s`, `e`, `dir` (`CMD` host to card, `RSP` a 48-bit response, `R3` the OCR without a CRC, `R2` a CID / CSD of 136 bits), `index` and `arg` (CMD / RSP), `ocr` (R3), `reg0`..`reg3` (R2: the register's 120 bits before its CRC, 32 + 32 + 32 + 24), `ok` (the CRC7 held), `answered: false` on each command where no card is in the slot (commands from CMD0 on, never a response); roles `clk` / `cmd` |
| `sent` | `messages`: `s`, `e`, `tick_s` (the clock tick, from the sync pulse), `status`, `data` (the data nibbles), `crc`, `ok` and `crc_kind` (`2010`: a zero nibble run in after the data, the recommended one; `legacy`); `params.data_nibbles`; role `data`; a message the recording ends within has `complete: false` in place of `crc` and `ok` (its nibbles as far as read) |
| `spdif` | `subframes`: `s`, `e`, `preamble` (`B`: a block's first frame, channel A; `M`: channel A; `W`: channel B), `audio` (24 bits: the 4 aux bits and the 20-bit sample, LSB first), `v`, `u`, `c`, `ok` (the even parity held); role `data` |
| `swim` | `transactions`: `s`, `e`, `cmd` (`ROTF` / `WOTF` / `SRST`), for ROTF / WOTF `count`, `addr` (24 bits) and `data` (hex: the target's bytes for ROTF, the host's for WOTF), `ok` (every frame's parity held and was acknowledged); role `swim`; one the recording ends within has `complete: false` in place of `ok` (`data` shorter than `count`) |
| `usb` | `packets`: `s`, `e` (the packet's first K and its SE0), `pid` (`SOF`, `IN`, `OUT`, `SETUP`, `DATA0` / `DATA1` / ..., `ACK`, `NAK`, `STALL`, ...), a token's `addr` and `endp`, a SOF's `frame`, data's `data` (hex, its CRC16 left out), `ok` (the CRC held), or `error` (`stuff`, `sync`, `pid`, `short`); roles `dp` / `dm`, `params.speed` (`low` / `full`). The final reading `transactions`: `s`, `e`, `token` (`IN` / `OUT` / `SETUP` / `PING`, or `SOF` with its `frame`), `addr`, `endp`, `data_pid` and `data` (the data packet, if any), `handshake` (`ACK` / `NAK` / `STALL` / `NYET`, if any); a SETUP's eight bytes also as `setup` (`bmRequestType`, `bRequest`, `wValue`, `wIndex`, `wLength`, `direction`, `type`, and a standard request's name as `request`) |
| `usb_pd` | `packets`: `s`, `sop` (`SOP`, `SOP'`, `SOP''`, `Hard Reset`, `Cable Reset`), `header`, `type` (`GoodCRC`, `Accept`, `PS_RDY`, `Source_Capabilities`, `Request`, `Vendor_Defined`, ...), `id`, `power_role`, `data_role`, `spec_rev`, `objects` (the data objects, 32 bits each), `ok` (CRC32 and EOP held), or `error`; role `cc`; a packet the recording ends within has `complete: false` in place of `ok` (the header and the objects read whole) |
| `wiegand` | `frames`: `s`, `e`, `bits` (the frame's length), `data` (the bits, as sent), `value` (hex); 26- and 34-bit frames `ok` (their parities: even over the first half, odd over the second), a 26-bit one's `facility` and `card`; roles `d0` / `d1` |
| `hx711` | `readings` (a load cell's converter: the HX711; the HX710, the ADS1232 and others are read alike): `s`, `e`, `value` (24 bits, signed), `raw` (hex, as sent), `clocks` (25 to 27), `input` (the input and gain it is of, asked for by the reading before it: `A128`, `B32`, `A64` as an HX711 has them; left out of the first), `next` (what its own clocks ask for), `ok`; false where its clock is high for 60 us or more, which turns the chip off: then `off_at`, the bit (from 0) it happened in; `params.clocks` (the most); roles `clk` / `data`. Several chips on one clock (a scale of four corners) are one bus: roles `clk`, `data0`, `data1`, ..., and each reading's `pin` its data line |
| `caliper` | `readings` (a digital caliper, a dial gauge, a scale of a milling machine, by itself some times a second): `s`, `e`, `value` (in `unit`: `mm` or `in`), `text` (`123.45 mm`, with the digits it sends). `params.format`: `24-bit` (the common ones' 24 bits, in 0.01 mm or 0.0005 in; three readings at least) or `digimatic` (Mitutoyo's 52 bits); `params.inverted` where the lines come through a transistor each. Roles `clk` / `data`. Not by the Python engine |
| `joybus` | `frames` (a Nintendo 64's or a GameCube's controller, on its one line): `s`, `e`, `command` (`INFO`, `BUTTONS`, `READ`, `WRITE`, `ORIGIN`, `RECALIBRATE`, `RESET`), `data` (what the console says, hex), `answer` (hex; left out where nobody answers), `ok` (answered), `text` (`A + Start, stick 10, -10`). `params.console`: `n64` or `gamecube`. Role `data`. The Python engine has none |
| `i3c` | `frames` (from a start to the next or the stop): `s`, `e`, `kind` (`command`: a CCC, to all or to one part; `give`: an address given at ENTDAA; `transfer`; `call`: a part that begins one itself; `i2c`: an I2C part's on the same lines), `addr`, `rw`, `data` (hex; a command's begins with its code where it is sent), `ok` (every ninth bit as it should be), `text` (`all: RSTDAA`, `0x08 is given to 046a0000000b, BCR 44, DCR a0`, `0x08 read: 6c 33`). At its first speed (SDR). Roles `scl` / `sda`. The Python engine does not read it |
| `ssi` | `frames` (an absolute encoder's positions): `s`, `e`, `value`, `ok` (a BiSS's check held), `text` (`position 1000 of 8192`; of a BiSS `, error`, `, warning` too); roles `clk` / `data`; `params`: `format` (`ssi`, `biss`), `code` (`gray`, `binary`), `bits` of a position |
| `hub75` | `frames` (a panel of LEDs, a row of each half): `s`, `e` (the latch's end), `row` (the upper half's; the lower half's is `height / 2` further), `upper`, `lower` (a letter for each pixel in the order they are sent, the colour lit: `R`, `G`, `B`, `Y` yellow, `M` magenta, `C` cyan, `W` white, `.` dark), `ok` (as long as the others), `text` (`rows 3 and 11: 14 of 64 lit`). `params`: `width` (the pixels sent for a row, panels after each other counted) and `height`. Roles: `clk`, `lat`, `oe`, `a` to `e` (the row's number, the lowest bit first), `r1`, `g1`, `b1`, `r2`, `g2`, `b2`. The Python engine does not read it |
| `sht1x` | `readings` (Sensirion's older humidity sensors, SHT10, 11, 15, 71, 75: two lines like an I2C's that are none): `s`, `e`, `command` (`temperature`, `humidity`, `read status`, `write status`, `reset`), `raw`, `values` (`temperature` or `humidity`, by the data sheet's formula at 3 V; at 5 V a temperature is half a degree less; a humidity corrected by the temperature before it), `text` (`25.9 °C`, `28.4 %`), `ok`: false where the sensor does not answer (`temperature: no answer`), ends no measurement or its check does not hold. Roles `clk` / `data`. Not by the Python engine |
| `parallel` | `transfers` (a parallel bus: eight lines or more that a clock or a strobe takes together): `s`, `e` (the first and last word taken), `words` (how many), `data` (them in hex, each as many bytes as its bits need: 12 bits: `01a5`). A rest of eight clocks parts two transfers, and so does a select. A line that says when the words are good (a camera's HREF, a display's DE) has the role `en`: the words are those taken while it does, a transfer each time. `params.data_bits`, `params.sample_edge` (`rise` / `fall`: the edge the lines keep farther from), `params.en_active` (with `en`: the level it does it at). Roles `clk`, `data0` (the lowest bit) up, `cs` and `en` where one is captured: in the order of the numbers the lines' names end in (`D0` to `D7`), else as they come in the recording. Lines that hardly move, or never, are taken in by those numbers (`D6` and `D7`, where `D0` to `D5` move), not where the clock is named so too: those are a device's own names. Nothing in such a bus is checked, so it is `likely` at most. Fewer lines are read where the hints name them (`clk`, `data0`, ...; `params.sample_edge`). In `--mode all`: `bits`, and `words` (`s`, `e`, `value` in hex) |
| `sync_unknown` | `transfers` (a clocked bus of no kind known here, `unknown-sync`): `s`, `e` (the first and last sampled bit), `bits` (how many), and under each data line's name what they are in hex, the first bit the highest (12 bits: `1a5`). Where the bus is cut and on which edge it is read is `params` (`delimiter`: `gap`, a pause of the clock; `startstop`; `select`; `sample_edge`), as the lines look; a chip that latches on the other edge has its bits one off. A part of a bus that is read as SPI, with a line that reading does not explain, has `summary` alone |
| `dshot` | `frames` (a flight controller's commands to a motor's driver): `s`, `e`, `value` (the 16 bits, hex), `throttle` (0 to 2047: 0 stops, 1 to 47 are commands, 48 and up the speed), `telemetry` (whether it asks for it), `ok` (its checksum); `params.rate` (150, 300, 600 or 1200 kbit/s); role `data`. The two-way DShot, whose line rests high, is not read |
| `ook` | `frames` (the codes of radio remotes and sensors on a 433 MHz receiver's output or a transmitter's input: EV1527, PT2262 and their kind): `s`, `e`, `bits` (how many), `data` (the bits, as sent), `value` (hex); each bit begins with a high, a short one 0 and a long one 1, all of one length; `params.bits`, `params.bit_s`; role `data`. Only a code sent twice and more is told: it has no check of its own |
| `microwire` | `transactions` (a serial EEPROM: a 93C46, C56, C66, C76, C86 and those like them): `s`, `e`, `op` (`READ`, `WRITE`, `ERASE`, `EWEN` and `EWDS`: writing allowed and not, `ERAL` and `WRAL`: the whole chip erased or written; `BUSY`: the chip not done yet, as it says on `do` after one of those), `addr`, `data` (hex, `words` words of `params.data_bits`), `ok`; false, with no `op`: clocks that are no command of these widths. `params.address_bits` (6 to 11) and `params.data_bits` (16 or 8) are told by the commands' lengths. Roles `clk` / `cs` (high around each command) / `di` / `do`; no `do` where one line is both, or where it was not recorded: a read then has no `data`. Commands padded to whole bytes are read as `spi` |
| `hd44780` | `messages` (a character display wired by itself, on four data lines or eight: a 16 x 2, a 20 x 4): `s`, `e`, `command`, `text` (in words: `"Hello"`, `row 2, column 1`, `clear`), of characters (`TEXT`) and of dots (`PIXELS`) `bytes` (hex), of `CURSOR` and `GLYPH` `address`. `command`: `TEXT`, `PIXELS`, `CURSOR`, `GLYPH` (a character of one's own drawn), `SETUP`, `DISPLAY`, `ENTRY`, `SHIFT`, `HOME`, `CLEAR`. `params.data_bits`: 4 or 8. Roles `e` / `rs` / `d4` to `d7`; on eight `d0` to `d7` (no `d7` where it never moves: one row of ASCII alone) and `rw` where the display is asked whether it is busy (its answers are left out). Which line is which is found by trying every order and taking the one whose bytes make most sense as a display's commands and text; where another makes as much, `likely` at most, the data lines in the recording's order. One behind an I2C board is read in the `devices` of its `i2c`. On eight, D0 to D7 are taken as they come in the recording or the other way round |
| `lcd8080` | `writes` (a display wired on eight data lines, the 8080's bus: WR takes a byte as it rises, D/C tells a command from what goes with it): `s`, `e`, and `command` (its byte, hex) or `data` (the bytes that go with it, together, hex). `params.data_bits`: 8. Roles `wr` / `dc` / `d0` to `d7`, `cs` where one is captured: which line is D/C, and whether D0 is the first of the eight in the recording or the last, is found by what the bytes say; where a display's commands do not come out of any order, none is claimed. Eight lines wired in no order are read where the hints name them. What the display is told, in words, is in its `devices`, as on SPI: the MIPI command set (ILI9341, ST7789 and their kind), an SSD1306, an SSD1680 |
| `i2s` | `frames`: `s`, `e`, `left`, `right` (signed, `params.word_bits` of them); `params.format` (`i2s`, `left`, `right`: where the word sits in its slot, told by the padding; `format_assumed` when a word filling its slot tells none, I2S taken), `slot_bits`. The slot before WS first changes is not read. TDM (`params.format: "tdm"`, a frame sync once a frame of three slots or more): `frames`: `s`, `e`, `slots` (the frame's words, signed); `params.slots_per_frame`, `slot_bits`, `word_bits`, `offset` (1: the first slot's MSB a bit after the frame sync turns active, DSP mode A; 0: at it, mode B), `fs_active` (the frame sync's active level), `justify: "right"` where the padding leads; `format_assumed` where no padding tells the slot (32 bits) or the offset (1) |
| `j1850` | `frames` (SAE J1850 VPW): `s`, `e`, `bytes` (hex, the CRC8 last), `ok` (the CRC8 held); `params.variant` `vpw`; role `data` |
| `jtag` | `scans`: `s` (the Capture state), `e`, `type` (`IR` / `DR`), `bits`, `tdi`, `tdo` (hex, the bits as shifted, the first shifted the least significant); `params.ir_bits` (the IR scans' usual length). Scans before TMS has told the TAP's state are not read. cJTAG (IEEE 1149.7, OScan1) on two lines: roles `tckc`, `tmsc`, `params.cjtag: "oscan1"`, the same `scans` (from the cycles after an online activation of OScan1; three TCKC cycles a JTAG cycle) |
| `rgb_led` | `frames` (what is sent between two resets): `s`, `e` (the end of its last bit), `bits`, `data` (hex, in the order sent: a WS2812B's green, red, blue); role `data`; `params.bit_s`; a frame the recording ends within has `complete: false` |
| `dht` | `readings`: `s` (the host's start), `e`, `bytes` (hex, the five), `checksum_ok`, `rh` (%), `t` (C); `params.model` (`dht11`: whole values, their tenths in a byte of their own; `dht22`: tenths, as the AM2301/AM2302/AM232x and RHT03) |
| `onewire` | `resets`: `s` (the reset's fall), `e` (the end of its last slot), `reset_ticks`, `presence`, `data` (hex, the bytes after it, LSB first, read slots as the bits they carried), `text` (what they say: `skip ROM, convert temperature`, `match ROM DS18B20 28ff641e8d1603bd, read scratchpad: 25.0625 °C`; the bytes as they are where they are no command known), and where the bytes have them `rom` (hex), `checksum_ok` (the CRC of the ROM and of a thermometer's scratchpad) and `values` (`[{name, value, unit}]`: a DS18B20's and its kind's temperature); `params.speed` (`standard` / `overdrive`); after an Overdrive Skip / Match ROM at standard speed, `overdrive_after_bits` (the bits read before the switch) and `speed: "overdrive"` on the resets after it, until a reset of standard length; a reset whose bytes the recording ends within has `complete: false`, and no `presence` where it ended before a device could answer |
| `ir_nec` | `frames` (an infrared remote's codes of the NEC format; experimental): `s`, `e`, `repeat` (the button held down: no code of its own), `bits`, `addr`, `ext` (an address of 16 bits), `cmd`, `cmd_ok` (the command and its inverse agree); a code the recording ends within has `complete: false` and no `addr` or `cmd` |
| `rvswd`, `swio` | WCH's debug transports (two wires, one wire); the layers above them are RISC-V's, the same for both. `dmi`: the RISC-V DMI accesses they carry, `s`, `e` (RVSWD: the frame's last sampling edge), `op` (`R` / `W`), `addr`, `reg` (the register's name in the RISC-V Debug Specification 0.13; `wch_7c`..`wch_7f` for WCH's registers outside it; null for an address of neither), `data`, `ok` (the frame's checks held); for RVSWD also `form` (`short`: WCH's 52-bit frame; `long`: the 85-clock frame a CH32V103 takes) and `status` (the DMI result in the long form: 0 done, 2 failed, 3 busy), and `answered: false` for a long frame no target answered (its `data` and `status` null: what was asked, not done). For RVSWD also `bits` (the frame's bits as sampled, the don't-care ones too, to compare frames bit for bit), `period_ns` (the median of its clock's sampling intervals), `fields` (the frame's fields by name as bit strings: short `addr rw header_parity park ctl data data_parity park2 status pad stop` with `header_parity_ok` / `data_parity_ok`; a burst's `header`, `aux` (each word's six) and `trailer`; long `host_addr host_data op bit41 target_addr target_data status bit83 last`) `repaired` (the ticks of glitch clocks dropped, when a frame of a length no form has read with them left out) and `restored` (the estimated tick of a clock lost between two samples, when a frame a clock short of a form was read with it restored: `undersampled`, §3.1). For SWIO also `fast` (a 33-pulse continuation read of data0, taken only after a read of data0: a lone 33-pulse burst, as a LinkE sends before connecting, is uninterpreted), `space_ns` (the median idle time between pulses, the same whatever the bit), `pitch_1_ns` / `pitch_0_ns` (the median from a pulse's start to the next one's after a 1 and after a 0: a pulse's low plus the space, so a 0's is longer), `short_median_ns` / `long_median_ns`, and the frame's pulses against the split between short (1) and long (0) lows (`params.split_ns`, from the line's two width clusters): `short_max_ns` (its longest short low), `long_min_ns` (its shortest long low) and `rw_low_ns` (the R/W bit's low: a long low that shrinks past the split turns a read into a write), `rw_gap_ns` (from the R/W bit's end to the first data pulse: longer for a read, where the target answers). For a long frame answered, `answer_delay` (`median`, `max`): when the target moved SWDIO to the bit it echoes, in clock periods after the rising edge before that bit (0 to 1: in time; over 1: after the edge it is sampled at), timed where the echo (the host's address, and after a write its data) changes, `answer_delay_ns` the same in ns, and `late: 1` when the median is over 1 (the answer slid a clock: the bits read are not the target's, a CH32V103 does it at times while it is reset). `dm`: what the debugger did to the hart, read from the RISC-V Debug Module (abstract commands, and programs run in the program buffer; where the data registers sit in memory from hartinfo, or learnt from the programs: the address that reads the most memory): `op` (`MEMR` / `MEMW` / `REGR` / `REGW`; `BURST` for a burst of a register that is no data register; a burst of data0 is its reads, a `MEMR` each), `addr` (memory, or the register number of Access Register), `value` (null: not seen on the wire), `size` (bytes), `s` (the tick of the DMI access that made it: the abstract command, the program run) and `e` (that of the read that showed its value) |
| others | as `analyze`'s export |

A UART's text lines (`lines`) are its bytes cut at each LF (0x0a), one CR (0x0d) right before the LF dropped
with it: CR LF and LF both end a line. A lone CR ends none and stays in the text (a terminal's return to the
line's start, as a progress line redraws itself). The text after the last LF, a line not ended, is left out; a
blank line is `""`. The text has no terminator, but a line's time, where a tool gives one (the viewer's band, the
lines a marker dialect reads), is from its first byte's start to the end of its LF: the terminator is inside it, so a
line's band covers every character it took on the wire and the lines and their terminators leave no byte between
them. `--window` keeps the lines whose first byte is inside it.

A higher reading keeps its lower one beside it (`sd` and `transfers`). With `depth: "device"`, `devices` lists the
devices matched on the bus (as `analyze --depth device`). On an I2C or SPI bus, `--mode all` has every device pack's
match as the layer `devices` (`device`, `level`: `identified` / `consistent` / `address_only`, `evidence`, and
`messages` but for `address_only`, as the bus's `devices` with `depth: "device"` has them), beside the bus's
own layers as any upper reading (registry: `i2c_devices`, `spi_devices`). On a bus with a switch (a TCA9548A), a
device's evidence has `behind`, `{"channel": 3, "switch": 112}`: the channel that is open whenever it is spoken to.
Parts of one address on several channels are read each by itself, a device each. One that is spoken to with no channel
open, or that does not tell on each channel what it is, is before the switch and has none; one before it that is only ever
spoken to while the same channel is open cannot be told from one behind it. A TM1637 (a four digit display) is framed
as I2C is but has no address and sends each byte its lowest bit first, so the bus is an `i2c` with `params.device: "TM1637"`, whose
`transactions` mean nothing by themselves (`addr` 1 for its command `40`); what it is told is in the device's `messages`: `command`
(`WRITE`, `DIGITS`, `KEYS`, `ON`, `OFF`), `digit` (the first one written, from 1), `bytes` (as the chip means them),
`brightness` (1 to 8), and all of it as `text` (`"12.34"`: the characters shown, a point where a digit's is lit). An HD44780 (a character display of 16 x 2 or 20 x 4) behind an
I2C port expander, wired as the common backpack boards are (a PCF8574: P0 RS, P2 E, P4 to P7 the data), is read from
what the expander is written, four bits at each fall of E: its `messages` have `command` (`TEXT`, `CURSOR`, `CLEAR`,
`HOME`, `ENTRY`, `DISPLAY`, `SHIFT`, `SETUP`, `GLYPH`, `PIXELS`), `text`, `bytes` (of `TEXT` and of `PIXELS`, a drawn
character's) and `address` (of `CURSOR` and `GLYPH`); `evidence.address` is the expander's. A small OLED display (an
SSD1306, an SH1106) is read the same way: `command` (`DISPLAY`, `CONTRAST`, `INVERT`, `SHOW`, `MIRROR`, `ORDER`, `ROWS`,
`OFFSET`, `LINE`, `COLUMN`, `PAGE`, `SCROLL`, `PUMP`, `SETUP`, `NOP`; `PIXELS`, with `count`, the bytes drawn one after another) and `text`
(`contrast 207`, `columns 0 to 127`, `pixels, 1024 bytes`); `identified` where its setting up was recorded, `consistent`
where only its drawing was, and `SSD1306 / SH1106` where what it was sent fits both. On SPI the same display is read by
its D/C line or by the bit before each byte, and so is a colour display of the MIPI command set (`ILI9341`, `ST7789` by the settings
of their maker's, else `MIPI display`), a colour OLED (`SSD1351`), a one-colour liquid crystal (`PCD8544`, `ST7565 / UC1701`) and
an e-paper (`SSD1680`, `UC8151` and their kinds): `command` (`RESET`, `SLEEP`, `DISPLAY`,
`INVERT`, `COLUMN`, `ROW`, `PIXELS` with `count`, `MIRROR`, `COLOUR`, `SCROLL`, `BRIGHTNESS`, `SETUP`, `REFRESH`, ...,
or the command's byte `0xcf`, one of the maker's own; `known: false` where it is none of the set or takes other bytes) and
`text` (`columns 16 to 23`, `240 x 320 pixels`, `setting 0xcf: 0x00 0xc1 0x30`), a message from the command's first bit to the last of
what goes with it; `evidence` has `command_pin` and `dc_pin` (no `dc_pin` on three wires).

Every message of a device has `s`, `e` and `text`; of one on SPI also `frame`, the transfer it is (an index of `transfers`), and it is a flash's, a radio's, a card reader's, a CAN controller's or a sensor's by its definition: `command` with `length_ok`, `address`, `jedec_id`, or `write` / `read` with `value` (`read ID: Winbond, 16 MB (ef 40 18)`, `erase 4 KB at 0x001000`, `status: 0x03 (busy, writing enabled)`, `read VersionReg: 92`). `evidence.command_pin` is the line it is sent on. A part that only gives readings (MAX31855, MAX6675, MCP3008, MCP3208) has `values` (`name`, `value`, `unit`) in each message, and `channel` where one is asked for (`temperature 100.25 °C, chip 24.06 °C`, `channel 3: value 551`, `thermocouple not connected`); `evidence` has `readings` (how many), `different` and `answer_pin`, the line it answers on, and `command_pin` only where it is asked. An Ethernet controller's (W5500) have `write` or `read` (the first register, or the buffer), `value`, `address` and `socket` (`socket 0: write Sn_PORT: 80`, `write GAR: 192.168.1.1, SUBR: 255.255.255.0`). Of a register map: `write` or `read` (the register) and `value`
(hex); of a command table: `command` (`known: false`: not in the table), or `response_to` with `bytes` and `crc_ok`.
`values` (`name`, `value`, `unit`) are there where the definition says what the answer is worth, `time` (`2026-12-27 15:31:05`) where a clock was read or set, `stopped` (true) where it says that it had stopped since it was set (not after it is set: the mark is only not cleared yet). A sensor's measurements that are all 0 before it is woken have `asleep` (true).
A part with no identity (LM75 / TMP102, AS5600, INA219, PCA9685, a Wii Nunchuk) is `consistent` by the bits of its registers that must be so, `evidence.fixed_bits` of them;
an MLX90614 is `identified` by the check after each word (`crc_passed`). A memory (`EEPROM (24Cxx)`, an FRAM alike) has `write` / `read` with its place (`0x0010`) and
`value`, and `BUSY` with `count` where it was asked in vain while it writes; `evidence`: `pointer_bytes` (1 or 2), `read_back` (the bytes read as they were written),
`busy`, and `page` where a writing went past the end of the memory's page (what is read back tells): that writing has `past_page` (how many bytes) and `lands_at` (where they went). A monitor's (`EDID`) says what it is: `read at 0x00: monitor DELL U2415 (DEL), 1920 x 1080`.

The lower layers of a clocked bus (I2C, SPI, RVSWD, `sync_unknown`), in `--mode all` and when a spec's `layers` names
them; where the bus was cut, not what was read:

- `bits`: `clock`, `data` (the data lines read, in order), `sample_edge` (`rise` / `fall`), `t` (every sampling edge's
  tick), `values` (for each data line, its level at each `t`), `deglitch` (the width the lines were settled by before
  they were read, in ticks: 0, as captured; the Python engine may give the view's name instead, as `"i2c_input"`)
- `frames`: `s`, `e` (the ticks of a frame's first and last sampling edge), `bits` (how many)
- `conditions` (I2C): `kind` (`S`, `Sr`, `P`), `s`
- `words`: `pin`, `s`, `e`, `value`: each frame's bits in words, most significant first (I2C: 9 bits, the byte and its
  acknowledge; SPI: 8)

RVSWD has `bits` and `frames` only.

### 3.3 uninterpreted

`[{"s", "e", "edges"}]`: activity on the bus's pins that no decoded item covers. The changes on all the bus's pins
are cut into bursts where none comes for `idle_ticks`; a burst with no item starting in it (or within `idle_ticks`
before it) and inside none is uninterpreted: SCL clocked without a START, a transfer the decoder could not read,
noise. Where the items have an end (`e`), as a clocked bus's frames do, a burst holding some is looked into too:
its changes outside every item (a clock or two around it) are uninterpreted, cut where none comes for `idle_ticks`
(a frame no layout read, between two that were). A clocked bus's `bits` and `frames` are where it was cut, not what
was read, and cover nothing here.

On a bus sharing lines with others of the spec (one SPI bus, a target on each CS), changes another bus read are not uninterpreted but `shared`: `[{"s", "e", "edges", "bus"}]` (`bus` the other's index in the spec, `edges` the changes it read). `reading` counts them (`shared`, `shared_edges`) and `unread` only the rest. A line of the bus (its CS) still while the others go on for another target is not told as stopped (`reading.stopped`). A target left out of the spec leaves its time uninterpreted.

With the parts and `capture.lost`, three cases are told apart:

- **nothing happened**: no change on the pins, inside a part
- **not seen**: between parts, or in a loss
- **not read**: an uninterpreted burst

### 3.4 Modules on a UART

The frames of the modules that join by a UART are read as `modules`, where the frames of one kind hold six tenths of the
line's bytes and their checks hold: `{"module": "PMS5003", "text": "PMS5003: PM1.0 5, PM2.5 12, PM10 14 ug/m3",
"values": [{"name": "PM1.0", "value": 5.0, "unit": "ug/m3"}, ...], "s", "e"}`. What is asked of the module (on the other line) is read
alike: `PMS5003: read`. The claim's `devices` names the module, and so does the summary. One read as something else
(`nmea`, `modbus_rtu`, `midi`, `rc`) is not looked at, nor is a line of text alone (but for SDI-12, which is text). A
kind whose check is weak (the STM32 bootloader, smart cards, Bluetooth HCI, UPDI, MAVLink) is not told by the same frame
sent again and again. Read by the Rust core (the Python engine asks it).

| `module` | What it is | The names in `values` |
| --- | --- | --- |
| `RDM6300` | 125 kHz tag readers (RDM6300, RDM630, ID-12): the tag | `tag` |
| `PMS5003` | Plantower's dust sensors (PMS3003, 5003, 7003, A003) | `PM1.0`, `PM2.5`, `PM10` |
| `SDS011` | Nova's dust sensor | `PM2.5`, `PM10` |
| `MH-Z19` | Winsen's CO2 sensors (MH-Z14, MH-Z19) | `CO2`, `temperature` |
| `DFPlayer` | Music players of a card's files (DFPlayer Mini, YX5200) | - |
| `TFmini` | Benewake's distance sensors (TFmini, TF-Luna) | `distance`, `strength`, `temperature` |
| `WT901` | WitMotion's motion sensors (WT901, JY901) | `acceleration x`, `acceleration y`, `acceleration z`; `roll`, `pitch`, `yaw`; `pressure`, `height` |
| `u-blox` | A u-blox GPS's own frames (UBX) | `satellites`, `latitude`, `longitude`, `height` |
| `Dynamixel` | Servos on one line: Dynamixel's protocols 1 and 2, Feetech's STS and SCS | - |
| `R30x` | Fingerprint readers (R30x, AS608, ZFM-20) | - |
| `PN532` | NXP's NFC reader on its UART | `UID` |
| `XBee` | Digi's radios in API mode (without escapes) | - |
| `LD2410` | Hi-Link's presence radar | `moving`, `still` |
| `MAVLink` | A drone's telemetry, versions 1 and 2 | `battery`; `roll`, `pitch`, `yaw`; `latitude`, `longitude`, `height` |
| `MSP` | Flight controllers' settings (MultiWii, Betaflight, INAV) | `roll`, `pitch`, `yaw` |
| `Tuya` | Tuya's modules in household things: data points | - |
| `ESP bootloader` | What esptool says to an ESP32's or ESP8266's bootloader, and is answered | - |
| `STK500`, `STK500v2` | An Arduino's bootloader (Uno's, Mega's) and AVR programmers | - |
| `TMC2209` | Trinamic's stepper drivers (TMC2208, 2209, 2225): registers | - |
| `LX-16A` | Hiwonder's bus servos | - |
| `A02YYUW` | Ultrasonic distance sensors that send by themselves (A02YYUW, JSN-SR04T) | `distance` |
| `CSE7766` | The power meter of a wireless socket (CSE7766, HLW8032) | `voltage`, `current`, `power` |
| `Nextion` | Nextion's and TJC's touch displays: what is written on them, what is touched | `number` |
| `K-line` | A car's diagnostics on its K-line (ISO 9141-2, KWP2000), read as OBD-II | what OBD-II names (`engine speed`, ...) |
| `UPDI` | Microchip's programming of an AVR on one line | - |
| `S.Port` | FrSky's telemetry: each sensor asked, and its value | `altitude`, `climb`, `current`, `voltage`, `temperature`, `rpm`, `fuel`, `speed`, `course`, `rssi`, `receiver` (one of them) |
| `Pelco-D` | Pan and tilt cameras | - |
| `VISCA` | Sony's cameras | - |
| `M-Bus` | Heat, water and electricity meters on a wired M-Bus (EN 13757) | - |
| `DL/T 645` | China's electricity meters | - |
| `JBD BMS` | JBD's (Xiaoxiang's) battery boards | `voltage`, `current`, `charge`, `temperature 1`, ...; `cell 1`, ... |
| `Daly BMS` | Daly's battery boards | `voltage`, `current`, `charge`; `highest cell`, `lowest cell`; `cell 1`, ... |
| `LD2450` | Hi-Link's radar that tracks three people | `x 1`, `y 1`, ... |
| `RTCM 3` | Corrections for a satellite receiver (RTK): each message by its number | - |
| `SML` | Electricity meters read by light (EDL21, SML 1.04) | `energy in`, `energy out`, `power`, `voltage L1`, ... (else the number: `1.8.3`) |
| `EnOcean` | EnOcean's radios (ESP3) | - |
| `Zigbee (TI)` | TI's Zigbee radios with Z-Stack (CC2531, CC2652: ZNP) | - |
| `Z-Wave` | A Z-Wave stick | - |
| `Bluetooth HCI` | A Bluetooth chip as its computer has it (H4; no check in it) | - |
| `STM32 bootloader` | What an STM32's own loader is told | - |
| `Spektrum satellite` | A satellite receiver (DSMX, DSM2): the channels as pulses, how many frames it missed | - |
| `SUMD`, `SRXL2` | RC receivers (Graupner's, Spektrum's): the channels in us | - |
| `PPP` | PPP on a serial line (a modem's): LCP, IPCP, who sends IP to whom | - |
| `Smart card` | ISO 7816, T=0: what the card says as it wakes (its protocols, its maker's bytes); each command with its data and how it went (`select: a0 00 00 00 04: ok, 32 bytes more to fetch`) | - |
| `SDI-12` | Soil and weather sensors: each command and its answer (`sensor 0: measure: 3 values in 1 s`, `sensor 0: values 0: 22.1 1013.2`) | - |
| `KNX` | KNX (EIB) on its twisted pair: who writes, asks or answers which group address and with what, whether it was taken; a value of two bytes as the bus's number too | - |
| `SWO (ITM)` | A Cortex-M's trace (SWO at a UART's rate, not Manchester): what the program prints to port 0 (`ITM_SendChar`), a line at a time; the other ports' values; exceptions, where the program runs; that some was lost | - |

## 4. What analyze finds

`wireskein analyze CAPTURE` (Python: `wireskein.decode.analyze_file(path, hints, ...)`) writes the same family of
document, with no roles given: `format`, `wireskein`, `capture` (§2) and `parts[]`, but `hints` (what was asked to be
tried, `--hint` / `--devices`) in place of `spec`, and in each part, in place of `buses`:

| Key | Meaning |
| --- | --- |
| `part`, `ticks`, `tick0`, `start_ns`, ... | As in §2.1 |
| `claims[]` | What the evidence carries: `protocol`, `roles` (role → channel), `verdict` (`confirmed` / `likely` / `ambiguous` / `named`, §4.0 / `unknown-sync`), `score`, `margin`, `params`, and `result` (`--mode final`, at `--depth`), `layers` and `evidence` (`--mode all`; `evidence` holds the engine's own measures, its keys differ between the engines and are not the format's) or the layers `--select` names, `reading`, `clock_speeds`, `undersampled` (§3.1, on a claim with a `clk` role), `devices` (the parts known by what they said: `device`, `level`, on I2C `address`, and where it gave any `values`, the last of each: `name`, `value`, `unit`, and the converter's `channel`; with `--depth device` in full, §3), `runner_up` (`--alternatives`). On one SPI bus with a target on each CS, a claim per target, all with the same `bus` (the shared CLK and data lines in each). Ticks from the part's tick 0 |
| `relations[]` | Pairs of claims read together (a command line and its answers): `scpi` with its `exchanges`, and protocols of others on a UART pair (`uart_pair`, [protocols](protocols.md) §3.1) with their `messages`, `checks_passed`, `checks_failed` |
| `thresholds_found` | The analog channels read as logic without being asked, being digital signals: `{NAME: [LOW, HIGH]}` in volts, the threshold found from the samples (`--threshold` sets one, or leaves the channel out) |
| `findings` | What is worth a look (§4.2); left out when there is nothing |
| `other_lines` | What each line in no claim does (§4.3); absent where every line is in one |
| `analysis_seconds` | At the top: how long the analysis took (differs every run) |
| `window`, `segment`, `events` | With `--window` / `--segment` (a range inside one part: `--part` names it when there are several) |

Examples to run it on are in tests/data/examples (a SWIO and an RVSWD session from a WCH-LinkE, and generated I2C and SPI buses side by side), each with the buses it holds in `<name>.truth.json`: `wireskein analyze tests/data/examples/mixed-0.wireskein`. A WireSkein file is analysed part by part; a `.sr` or a VCD is one part. What is claimed, and
how sure, may change between versions (the analysis is tuned on an evaluation corpus); the keys are kept.

### 4.0 Read by the lines' names, or as a hint says

A command or two on an SPI bus are too few to tell what it is by: eight clocks and a line that moves are found on many
pairs of lines. Where nothing on its lines is `confirmed` or `likely`, and their names say what they are (`CLK` or
`SCK`, `CS`, `MOSI`, `MISO`, or the part's own `DI` and `DO`; `SDI` and `SDO` are read too, but do not say whose they are; `SPI1_SCK` with `SPI1_MISO`;
a shift register's, the 74HC595's `DATA`, `SER` or `DS` and `SRCLK` or `SHCP`, only where its latch `LATCH`, `RCLK` or `STCP` is
among the lines), the bus is
read as they say, under a verdict of its own: `named`. It is no evidence: `--require` does not take it for a bus found,
and nothing raises it. Only whole bytes are read so. A JTAG is read so too, on lines named `TCK`, `TMS`, and `TDI` or
`TDO` (`TMS/SWDIO` will do): what tells a JTAG is its instruction scans, and a debugger asking for one register again
and again sends none. `"names": false` in the hints turns it off.

An SPI or a JTAG that a hint names line by line (`spi(clk=D0,cs=D2,miso=D1)`; a clock and a data line at least, a JTAG's
`tms` too) is read the same way, as `named`, where the signal alone does not carry it: two commands only, or another bus
on the same two lines while the select is off.

Neither by the Python engine (`WIRESKEIN_RUST=none`).

### 4.1 The hints

`--hint` (and `hints` of `analyze_file`) is an object; every key is optional, and each only narrows what is tried: a
reading is still claimed only on its evidence. On the command line a key that is none of these is refused; a setting the
protocol does not have is noted on stderr and changes nothing.

| Key | Meaning |
| --- | --- |
| `protocols` | Only these protocols tried (`--hint uart,spi` is this alone) |
| `pins` | `{line: {"protocol", "role", "baud", ...}}`: a line read only as that protocol and role; `baud` replaces the rate found; its other keys are settings (below) |
| `buses` | `[{"protocol", "pins": {role: line}, "params": {...}}]`: a bus named; a clocked one tried as a group even where the lines do not look like one (a few clocks only); `params` its settings (below). On the command line `--hint 'uart(TX,9600)'`, as a spec's (§1), is this alone |
| `exclude_pins` | Lines left out |
| `reject` | `[{"protocol", "lines": [...]}]` (or a reading's `"pins": {role: line}`): that protocol on exactly those lines not tried (a viewer's "not this") |
| `groups` | `[[line, ...]]`: lines that are one bus; a reading takes all its lines from inside a group or none |
| `devices` | Device packs chosen by path pattern (`--devices`) |
| `names` | `false`: no bus read by its lines' names (§4.0) |

The settings given a protocol on some lines (a bus's `params`, a pin hint's keys) narrow its readings there as
`reject` does: a reading under other settings is not tried or not kept, and what is read under the settings given is
claimed only on its evidence, as any reading (a parity that does not hold leaves no UART).

| Protocol | Settings |
| --- | --- |
| `uart` | `baud` (the bit time read at it), `data_bits` (5–9) and `parity` (`none`, `even`, `odd`): the character read at that length only, the parity read so (`none`: none looked for), `stop_bits` (1, 1.5, 2: a character the next one starts within its stop bits is not framed), `idle` (0: an inverted line; 1) |
| `spi` | `mode` (0–3), or `cpol` and `cpha`, or `sample_edge`: read on that sampling edge only (rise for modes 0 and 3); `cs_active` (0, 1; on the bus or its select's line): the select's windows at that level (`params.cs_active`); `word_bits` (2–64): words of that many bits (`words`, `params.word_bits`), a transfer fitting where its bits are whole words of it, `transfers` still the bytes as on the wire (but 9 on one data line: a display's on three wires, §3.2); `bit_order` (`msb`, `lsb`: each word read least significant bit first, its `words` and `transfers` - each word's bytes where a word is whole bytes - and `params.bit_order`) |
| `i2c` | `freq_hz`: SCL's rate, how far a slow edge's crossings may spread in the input view (as decode's); `addr_bits` (7, 10): with 10, a transaction whose address byte is `11110xx0` takes its first byte for the address's low eight (`addr` the ten bits, `addr_ack` both acknowledged, `bytes` after it), a read `11110xx1` at a repeated START just after one of the same high bits reads from it; those have `addr_bits: 10`, 7-bit ones on the same bus as they are (`params.addr_bits`) |
| `can` | `bitrate`: the line read at that nominal bit rate (as a UART's `baud`; an FD frame's data phase at its ratios to it), readings within 3 % of it only |
| `parallel` | `sample_edge` (`rise`, `fall`; else `rise`): the edge of `clk` the words are taken on. `en_active` (1, 0; else 1): the level the words are good at, where `en` is named |

A viewer keeps the hints it was given in the recording (`view/hints.json`, [file format](wireskein-format.md) §5.6).

### 4.2 What is worth a look (findings)

What analyze found by itself, from what it read and from the lines: each with its kind, how much it matters, the bus and the lines it is on, and from where to where. They are not markers (which people place), and are not kept in the recording.

```json
{"kind": "clock_stretch", "level": "note", "claim": 0, "lines": ["SCL"], "s": 7100, "e": 19255,
 "addr": 64, "after": 0, "bit": 0, "rw": "read"}
```

- `kind`: what it is (the table below). `level`: `note` (as it is meant to be, and good to know), `warn` (it works, or may, with little room), `error` (something did not work).
- `claim`: which of the part's `claims`, null for a line in no bus (`other_lines`); `lines`: the lines it is on; `s`, `e`: ticks.
- In time order, at most 200 of a kind on a bus (a noisy line makes thousands, and the first tell as much).
- A bus whose verdict is `ambiguous` or `named` is not looked at; thin pulses and bouncing edges are not looked for on a line with fewer than ten samples in a bit.
- A part read in pieces (`split`) gives them too, except `led_changed`; a line held low is told by the piece where it starts, up to that piece's end.
- Not given in `--mode select`, by `decode`, or by the Python engine (`WIRESKEIN_RUST=none`).

| `kind` | Level | What it is | Its figures |
| --- | --- | --- | --- |
| `clock_stretch` | note | I2C's SCL was low for more than four times the transaction's usual low: the target made the controller wait, or the controller paused (the lines do not tell which) | `addr`, `rw`, `after` (the byte it came after: 0 the address, -1 inside it), `bit` |
| `no_answer` | error | Nobody answered at that address, here or anywhere in the recording | `addr`, `rw`; of a chip with no address (a TM1637), `device`; so is a DHT that is asked and does not answer (`other_lines` `asked`, `claim` null) |
| `address_busy` | note | No answer here, but one elsewhere in the recording (it was busy, say) | `addr`, `rw`; `writing`: true where it is a memory that is still writing |
| `address_scan` | note | Eight silent addresses or more: a scan for devices, told once | `silent` (how many), `answered` (the addresses that did) |
| `data_nak` | warn | The target did not take a byte written to it | `addr`, `byte` (which) |
| `sda_held`, `scl_held` | error | SDA (SCL) low for more than about ten clocks with nothing being sent | |
| `clock_stopped` | error | SCL stops changing for good while SDA goes on: the bus is read up to there only | `others_after`: SDA's changes after it |
| `spike` | warn | A pulse thinner than a fifth of a bit (I2C: of SCL's low), the line back where it was after it. On an SPI, the clock's line only: thinner than a third of the shorter of that transfer's usual high and low | `changes` |
| `bounce` | warn | One edge crossed the threshold more than once | `changes` |
| `speed_off` | warn | A UART 2 to 7.5 % off a usual speed (told from eight characters on) | `baud`, `usual`, `percent` |
| `inverted` | note | A UART that rests low. Not SBUS, which is sent so | |
| `uneven_bits` | warn | The changes of a UART's or a CAN's line come late one way, by 15 % of a bit or more: its lows are longer than whole bits and its highs as much shorter, or the other way round. A weak pull-up, an opto-coupler or a level shifter does it; so does a threshold far off the middle of the swing. What was sent is read all the same; a receiver has less room for its error of speed | `late` (`rise`, `fall`), `late_ns`, `percent` (of a bit) |
| `break` | note, warn | A UART's line away from its rest for longer than a character (a break); warn where it does not come back before the recording ends (its sender without power, a wire come off). One the recording starts in is not told | |
| `bad_character` | warn | A character whose stop bit or parity is wrong | `value`, `parity` (it is the parity) |
| `error_frame` | error | A CAN frame cut short by an error flag | `id`, `error` |
| `no_ack` | error | A CAN frame nobody acknowledged | `id` |
| `bad_frame` | error | Another fault of a CAN frame | `id`, `error` |
| `id_no_answer` | warn, note | An SPI bus asks a chip who it is (`9F`, the identity read of flash memories) and nothing comes back: the answer's line stays at one level (warn), or no line of the recording carries an answer (note: it may not have been recorded) | `command` |
| `cs_each_byte` | warn | The select is let go after `9F` and after each of the bytes that should clock its answer out: the chip takes each for a command of its own | `command` |
| `odd_clocks` | warn | The clocks of an SPI's selection are no whole number of bytes (words), where nearly all the others' are (three quarters or more of the selections seen whole, and three at least): a pulse on the clock or a clock lost, every bit after it read one place off | `clocks` (how many), `word` (the bits of a word) |
| `led_paused` | warn, error | An RGB LED string's data stops for a while in the middle (an interrupt, a radio's work). The LEDs may take the pause for the end: those after it keep their colours, and what follows goes to the first ones again, a flicker. Told where the pieces are together as long as the string's data usually is, or where one ends inside a byte and the next holds the rest; a rest of 300 us and more is no pause. Error from 50 us, where every kind of LED takes it for the end; some do from 9 us | `led` (where it stopped: from 1), `leds` (of how many) |
| `led_timing` | warn | A string's 0 is high for longer than 500 ns, or its 1 for less than 550 ns: past what a WS2812B's data sheet allows, so that some LEDs may read the one for the other. Of a string at 800 kHz, once a string | `bit` (0, 1), `high_ns` (the middle one of its highs), `limit_ns` |
| `led_changed` | error | The input and the output of an RGB LED are both recorded, and a colour passed on is not the one sent | `led` (which), `sent`, `got` |
| `modbus_refused` | error | A Modbus device answered that it does not do what was asked (all but code 5, taken and still at work) | `unit`, `function`, `error` (the code) |
| `modbus_no_answer` | error | A Modbus request is followed by another one, on a line that has answers too. Not a request to everyone (unit 0), nor the last of the recording | `unit`, `function` |
| `lin_no_answer` | error | A LIN master's header that no slave answers. Not the last of the recording | `id` |
| `names_crossed` | note | Lines read in other roles of the bus than their names say: `SDA` is the clock, `MISO` carries what the controller sends. The probe's wires, or the names, are the other way about. I2C, SPI, JTAG, SWD; not looked at by a part's own names (`SDI`, `SO`), which are as often its controller's. Once for the recording | `roles`: `[{line, role}]` |
| `ten_bit_address` | note | I2C: a target answers at 0x78 to 0x7B, where addresses of ten bits begin, and every write to it begins with the same byte. It is read with addresses of seven bits until `addr_bits` 10 is given | `addr` (as one of ten bits), `read_as` |
| `nobody_answers` | error | MDIO, SWD, SD: the host asks and nobody ever answers: no PHY, no target, no card in the slot. Once for the recording | |
| `bad_checksum` | error | The checksum of a LIN, J1850, DCC, DShot or NEC frame, of a DHT's reading, of a 1-Wire device's bytes or of what a known I2C part answers does not hold (LIN's: its sync or identifier's parity as well) | of an I2C part `device`, `addr` |
| `never_right` | error | A known I2C part answers as long as it should, and none of its checksums holds, of two answers or more: two parts of one address answer at once (each bit is low where either has it low), or the part is a different one. Once for the recording, at the first of them | `device`, `addr`, `answers` (how many) |
| `page_wrap` | error | Bytes written to a memory on I2C (24Cxx) past the end of its page: they go to that page's start, over what is there, and the next page is left as it was. Told where what is read back shows it | `addr`, `page` (its bytes), `bytes` (how many went past the end), `at` (where they are: the page's start) |
| `not_kept` | error | Bytes written to a memory on I2C (24Cxx) that it answered and did not keep: what is read there is what was there before (8 bytes and more). Its WP pin is high, as a rule | `addr`, `at` (where it was written) |
| `too_early` | error, warn | The result of an ADS1115 or ADS1015 is read sooner after it was told to measure than a measurement takes at its setting: it is still the result before. Error where that was of another input or range, or there was none. Note (once): a DHT11 asked again within a second, a DHT22 within two: it gives the values before, or does not answer | `device`, `addr` (I2C), `waited_s`, `takes_s` |
| `time_lost` | warning | A clock on I2C (DS3231, DS1307, PCF8563 and others) says that it had stopped since it was set: it had no power, and the time it tells is not the right one. Once for each clock, and not after it is set | `device`, `addr` |
| `asleep` | warning | A known sensor on I2C (MPU-6050, ADXL345, LSM6DS3 and those like them) gives nothing but 0: it measures nothing until its program wakes it, and that was not seen. Once for each sensor, until it is written to | `device`, `addr` |
| `not_measured` | warn, note | A BME280 or a BMP280 gives the values that its registers have before the first measurement (0x80000; the humidity's 0x8000): read before it was told to measure, or before that was done. Note where it is one of its values only: it is not told to measure that one (a BME280 takes `ctrl_hum` with the next write to `ctrl_meas`). Once for each, until it is written to | `device`, `addr` (I2C), `what` (`all`, `pressure`, `humidity`) |
| `not_calibrated` | warn | An INA219 or an INA226 gives a current of 0 while there is a voltage across its shunt: its calibration register is 0. Never written, or lost as the part started again. Once for the recording | `device`, `addr` |
| `still_off` | warn, note | A display or a driver is used while it is off: an OLED (SSD1306, SH1106, SSD1351) or a colour display (ILI9341, ST7789 and their kind) drawn on after "display off" or a reset (the latter needs `11` as well as `29`), a MAX7219 given digits while it is shut down (as it is at power-on), a PCA9685 given pulses while it sleeps, and not turned on for 0.2 s and more after. Note (`pump`): an OLED turned on with its charge pump off, dark unless its voltage comes from outside. Once for the recording | `device`, `addr` (I2C), `why` (`off`, `pump`) |
| `no_line_end` | warn, note | An AT command sent by a UART without CR LF after it: the module waits for the rest. Said where nobody answers on another UART of the recording within a second, and nothing follows for half of one. Note where an LF alone ends it: some modules want both | `ends` (empty, or `LF`) |
| `no_device` | error | A 1-Wire reset that no device answers (`claim` null where nothing but resets is on the line: `other_lines` `asked`) | |
| `power_on_value` | warning | A 1-Wire thermometer reads 85 °C, the value it has at power-on: read before its first conversion was over, or its supply dropped out during it | `value` |
| `rc_failsafe` | error | A radio receiver says in SBUS that it is in failsafe: it hears its transmitter no more, and sends the values set for that. Frames next to each other are one | `frames` (how many) |
| `rc_lost` | warning | A radio receiver says in SBUS that it lost frames, and is not in failsafe. Frames next to each other are one | `frames` |
| `no_fix` | note | A GPS says in its sentences (NMEA) that it has no position yet: it is still looking for satellites. Sentences one after another are one | `in_view` (the satellites it says it sees, where it has said) |
| `chip_off` | error | An HX711's clock stays high for 60 us or more inside a reading (an interrupt, say): the chip turns itself off, and the value is wrong | `bit` (the one it happened in, from 0), `high_ns`, `limit_ns` |
| `out_of_range` | warn | An HX711's value at one end of its 24 bits: the sensor's wires off or crossed, or more than it can measure | `value` |
| `low_high` | note | A line made of a voltage whose high is under 2.0 V: an input of 3.3 V or 5 V logic may not take it as one. Or (warn) some of its highs, three or more in a row, do while the others are higher | `volts` (its high); of some of them also `usual_volts` (the others') and `runs` (how many) |
| `high_low` | warn | Its low stays over 0.8 V: two outputs on the wire, say. Or some of its lows do, three or more in a row, while the others are lower: another part drives the line against this one now and then (an SD card's module that does not let go of MISO), told of the bus that talks then | `volts` (its low); of some of them also `usual_volts` (the others') and `runs` (how many) |
| `short_setup` | warn | An I2C's SDA changes just before SCL rises: less than the data setup time its speed asks (250 ns to 100 kHz, 100 ns to 400 kHz, 50 ns to 1 MHz). One a bus, at the shortest; not looked for where that time is under five samples | `setup_ns`, `limit_ns`, `bits` (how many bits are under it) |
| `slow_rise` | warn | An I2C line takes longer from 30 to 70 % than its speed allows (1000 ns up to 100 kHz, 300 ns up to 400 kHz, 120 ns up to 1 MHz): the pull-up is weak | `rise_ns` (the middle one of its rises), `limit_ns` |
| `ringing` | warn | After an edge the voltage swings past its level and back, by more than 40 % of the way between the levels in all (told once a line, where it is widest) | `volts` (the swing), `edges` (after how many) |
| `not_read` | warn | A stretch of a part read in pieces that the bus was read badly in, or not at all (`split.doubtful` says why): the bus changed its speed there, say, or something else took the lines | |
| `contact_bounce` | note | A button's or a switch's contact or a rotary encoder's (`other_lines` `contact`, `encoder`) changes several times as it closes or opens, from the first change to the last | `changes` |
| `no_echo` | warn | An ultrasonic sensor's echo (`other_lines` `ultrasonic`) of 25 ms or more: nothing came back, and the time is no distance | |
| `both_on` | warn | Both halves of a bridge (`other_lines` `bridge`) are on at once: it shorts its supply for that long | |
| `enable_early` | error | An enable (`other_lines` `enable`: an RS-485 driver's DE) is let go while its data line still sends: the last character does not go out whole. From there to the data's last change | `with` (the data line) |
| `dir_late` | warn / note | A stepper driver's DIR (`other_lines` `steps`) changes so shortly before a step that the driver may take the step the other way: from the change to the step. warn: under the 650 ns a DRV8825 asks for (an A4988: 200 ns); note: under the 5 us of the drivers in a case with optocouplers at their inputs (DM542), enough for the small boards. Not looked for where that time is under five samples | `setup_s`, `limit_s` |
| `odd_pulse` | warn | One pulse of a servo's (`other_lines` `servo`) is of another length than the one before it and the one after it, which are alike: the servo twitches. An interrupt that had to wait does so | `usual_s` (the others' length) |
| `supply_dip` | warn | A supply (an analog line in volts named as one: `3V3`, `+5V`, `VCC`, `VBAT` and the like) falls below 90 % of its usual voltage and comes back | `volts` (the lowest), `usual_volts` |
| `floating` | warn | A line made of a voltage goes up and down slowly, as a wave does and no output, at the 50 or 60 Hz of the mains: nothing drives it (a button without a pull-up, a wire that is off), and the field of the wires around moves it. From the first wave to the last; four at least, and never below -0.6 V (the mains itself, measured, does) | `hz` (50 or 60) |

### 4.3 The lines in no bus (other_lines)

What each line that no claim has does (not in `--mode select`, nor of a window), an entry a line, from both engines; of a long part read in pieces, what it does in the first piece, up to the tick `split.other_lines_to`: a line beside a bus that never moves, a PWM, an interrupt. Where `claims` is empty it has every line, and why there is no bus is often plain from it.

```json
"other_lines": [{"line": "SDA", "does": "still", "level": 0}, {"line": "SCL", "does": "still", "level": 1}]
```

| `does` | What it is | Its figures |
| --- | --- | --- |
| `still` | It never changes: a wire off, no ground, no supply, no pull-up, or nothing sent meanwhile | `level` (0, 1), or `volts` of a voltage |
| `clock` | A steady square wave alone: a clock, a PWM | `freq_hz`, `duty` (its high's share of the period; of all of it where that changes, with `duty_range` the least and the most); `pulses` (how many) where they are 64 at most and come after a rest: a word's clocks, say; of a line whose name is a fan's tacho (`TACH`, `FG`, `RPM`) `rpm`, for two pulses a turn |
| `servo` | Pulses of 0.4 to 2.6 ms, 40 to 60 a second: what a servo is told its angle by | `freq_hz`, `duty`, `high_s` (the shortest and the longest) |
| `pulses` | Pulses again and again, a tenth of the time or less (a trigger, an echo, a strobe) | `freq_hz`, `duty`, `high_s` (the shortest and the longest), or `low_s` of low ones |
| `bursts` | A wave of one frequency in bursts, with rests between them: an infrared remote's carrier (30 to 60 kHz) in a format that is not read | `freq_hz`, `bursts` (how many), `burst_s` (the shortest and the longest) |
| `i2s_clocks` | Two steady waves in step, one 32, 48 or 64 periods to the other's one, that one at an audio's sample rate, and no line in no bus that says anything: the bit clock and the WS of an I2S whose data line is silent, or not captured; an entry each | `freq_hz` (the sample rate), `slot_bits` (16, 24 or 32), `with` (the other line) |
| `ultrasonic` | An ultrasonic distance sensor (an HC-SR04 and those like it): a short pulse on one line, and on the other, after a time that is always the same, one as long as the sound took there and back. An entry each | `part` (`trigger`, `echo`), `with` (the other line), `count` (the echoes), `distance_cm` (the least and the most, at 343 m/s) and `last_cm`, where any came back; `out_of_reach` (how many of 25 ms and more: nothing came back) |
| `contact` | A button's or a switch's contact that bounces: each press and release is several changes within 10 ms of each other, which end at the other level | `changes`, `presses`, `bounce_s` (the longest: a debounce shorter than that counts one press as more), `held_s` (the shortest and the longest) |
| `counter` | Three lines or more that are the bits of a number counted up or down, around and around (what picks a switch's channel or a display's row, a divider's outputs). An entry each | `bit` (0 the lowest), `of` (the lines, the lowest bit first), `top` (the highest number, after which it starts again), `down`, `freq_hz` (the steps a second) |
| `keys` | A key matrix (a keypad): three lines or more told one after another, again and again (its rows), and lines at the same level while one of them is (its columns). Only where a key was held; an entry for each row and each column that answered | `part` (`row`, `column`), `freq_hz` (how often all are read), `rows` of a row's (in the order they are told), `keys` of a column's: each `row`, `presses`, `held_s` (the shortest and the longest) |
| `digits` | A display whose digits are lit in turn (seven segments, driven without a chip): three digits or more told one after another, and five segments or more that change with them. An entry each | `part` (`digit`, `segment`), `freq_hz` (how often all are lit), `digits` (their lines), `shows` (the texts, one after another, the first 16) where the segments are named (`A` to `G`, `DP`; `seg_a`) or beside each other in that order. A digit alone, not lit in turn, is read where its segments are named so and it shows three different figures or more: `part` and `shows` alone |
| `bridge` | The two halves of a bridge (a motor's or a converter's), one on while the other is off, an entry each | `with` (the other half), `freq_hz`, `on` (the level that is on: 1, or 0 where both are never low at once), `dead_s` (how long both are off between them, the least and the most), `both_on` (how often both were on; the finding `both_on` where), `phase` (1 to 3, where there are three bridges at one frequency: a three-phase motor's) |
| `halls` | The three Hall sensors of a brushless motor, a third of an electrical turn apart, an entry each | `order` (the lines as they turn), `steps` (those of the way of most, those of the other), `freq_hz` (electrical turns a second, the slowest and the fastest) |
| `steps` | A stepper motor driver's STEP and DIR, by their names (`STEP` and `DIR`, `X_STEP` and `X_DIR`), an entry each | `part` (`step`, `dir`), `with` (the other line), `steps` (those with DIR high, those with it low), `most_hz` (how fast the fastest come) |
| `tones` | A square wave whose frequency changes: a buzzer's tune or siren, a fan's tacho as it speeds up, a motor's speed | `freq_hz` (the lowest and the highest), `changes`; `notes` where it is a tune: the scale's notes one after another (`C4`; A4 is 440 Hz), the first 32 |
| `pdm` | A microphone's bits (PDM, 0.3 to 5 MHz) and their clock, an entry each: bits that change on the clock's edges alone, whose share of ones hardly changes from a few to the next, as sound sampled this often does | `part` (`clock`, `data`), `with` (the other line), `freq_hz`, `channels` (2: a microphone on each edge), `level_db` (how loud each is, 0 the loudest sine there can be) |
| `encoder` | Two lines a quarter of a period apart, as a rotary encoder's or two phases of a stepper motor: an entry each | `with` (the other line), `steps` (those with this line ahead, those with the other), `changes`; `bounce_s` where its contacts bounce, a rotary encoder's (the longest) |
| `asked` | A sensor asked again and again that does not answer: a line at rest high that is only told low, as a DHT's start (20 ms) or a 1-Wire reset (480 us) | `to` (`dht`, `onewire`), `count`, `low_s` (the shortest and the longest) |
| `latch` | One pulse of the line between every two transfers of a bus's clock and none in them: a shift register's latch (74HC595) or load (74HC165, a game's pad), a converter's start | `with` (the clock), `pulses` (how many), `low` (the pulse is low), `width_s`, `when` (`before` or `after` the transfers, whichever is nearer) |
| `enable` | The line is at one level whenever a line of a bus is busy, and only then: an RS-485 driver's DE, a select no claim has | `with` (the busy line), `count` (how many times), `low` (it is low while the other is busy), `early` (how many times it is let go before the other's last character is out; left out where never) |
| `flow` | A bus's data stops soon after the line goes to one level (within three characters, often after one more), stays still while it is held and goes on soon after: flow control (RTS / CTS), or a part's busy line | `with` (the data that waits), `count` (how many times), `low` (it waits while the line is low) |
| `dimmer` | The mains' zero crossings and a triac's gate fired some time after each, that time not always the same | `part` (`zero`, `gate`), `with`, `mains_hz` (50 or 60), `delay_s` (the least and the most), `power` (the least and the most share of the full power, for a plain resistor as a lamp) |
| `phases` | Four lines that take turns in a ring, as a stepper motor's phases do (a 28BYJ-48 on its ULN2003, say); one at a time, it may be the digits of a display as well. An entry each | `phases` (the lines in the order it turns), `mode` (`wave`: one at a time, `full`: two, `half`: both in turn), `steps` (those of the way of most, those of the other), `freq_hz` (the steps a second) |
| `same` | A line of a bus at a second place: after a level shifter or a buffer, or a clock handed back (JTAG's RTCK). The two places of a whole bus are a claim each | `with` (the line of the bus), `late_s` (how much later it changes; negative: before) |
| `ppm` | A radio receiver's channels one after another on one line: 4 to 12 short pulses, then a rest | `freq_hz` (of the frames), `channels_s` (each channel's time, from its pulse to the next, the median) |
| `radio_clock` | What a radio clock's receiver puts out: DCF77 (Germany), MSF (Britain), JJY (Japan) or WWVB (USA), either way about. The seconds are told by how long each is keyed; the time needs a whole minute from its mark, its parities, fixed bits and day of the week agreeing | `stations` (one; two while a minute's mark is not seen), `seconds` (how many); of the first minute read: `time` (`YYYY-MM-DD HH:MM`, as sent), `zone` (`CET`, `CEST`, `GMT`, `BST`, `JST`, `UTC`), `time_s` (where that minute starts, in s from the start), `minutes` (how many agree with it) |
| `fast` | Half its changes come within three samples of the last: capture faster | `changes` |
| `moves` | It changes, as no protocol known here | `changes`; `as_uart` where every change fits the characters of a UART (8N1, at a usual rate) but they are too few or too alike to claim one, as a character sent each second is (a spec with the `baud`, §1, reads them): `baud`, `hex` (the first 16; one where all are the same), `count`; for six pulses of one length and more, however far apart (a flow meter's, a wheel's, the steps told a motor's driver): `pulses` (how many), `high_s` or `low_s` (the shortest and the longest), `apart_s` (from one to the next, the least and the most); of any other line of 40 changes at most, `high_s` and `low_s` (the shortest and the longest time between two changes at each level) |
| `voltage` | A voltage that is no digital signal | `low`, `high`, `unit` |

## 5. The field set, and the two engines

[analysis-format.fields.json](analysis-format.fields.json) is the field set of these documents as a file: for each
object the keys always there, those it may have, and their types, and for I2C, SPI and UART their layers.
tests/test_analysis_format.py checks the documents of both engines (decode, analyze in `--mode final` and `all`)
against it on generated captures: a missing key, a wrong type or a key it does not name in an object it covers fails.
A change to the documents changes that file and these pages together. Outside it (`params`' and `evidence`'s own keys,
the other protocols' layers) the tables above describe the documents.

Rust's engine is the default; `WIRESKEIN_RUST=none` reads with Python's. Where they write the documents differently:

- I2C: where SDA changes in the same sample as SCL rises, Rust reads a data bit, Python a STOP (Rust then reads one
  word more).
- I2C's score: Python's also weighs how clock-like SCL is and how SDA keeps to it as data (each 0.75 + 0.25 of it)
  and takes its START / STOP clear of SCL's edges (the better share of SCL as the reading's view has it and with
  changes nearer than a quarter of its period merged) and SDA's changes per bit whole; Rust leaves the first two out
  and weighs the others softly. A capture of a transaction or two scores lower in Python (0.5-0.6, often ambiguous,
  where Rust's is 0.7, likely), and where views of a bus read nearly as well (a capture of slow, bouncing edges at
  20 MS/s), Python's score of a bus's addresses (acknowledged at least sometimes) may keep another view than Rust's.
- I2C's views are the same set in both engines (the lines as they are, pulses taken out by width, the input view,
  each change's bounces merged at its first, the clock rebuilt), a width taken out or bounces merged only where the
  clock around is slow enough for it (a capture whose clock changes speed keeps its fast clock). What differs is the
  choosing: between views that score the same, Rust keeps the one it read first (at 20-40 MS/s the input view first),
  Python leaves it to the choosing of claims; of the rebuilt clock's views Python keeps one only where it reads better than
  the others did. On a capture with bounces, the same transactions read on different
  views may differ in `s` / `e` by a few samples.
- I2C is read where SDA keeps to SCL as data in both, and in Python only where its survey takes SCL for a clock too:
  a capture of one transaction whose SCL is not, Rust reads alone.
- SPI: a fast clock sampled slowly may be read on the other edge (`bits.sample_edge`).
- `params` and `evidence`: beyond the documented keys, each engine's own (I2C: Python `sample_edge`, `declared`, Rust
  `deglitch`, `clean`: `i2c_input` where read on the lines as an I2C input sees them, as Python's view of that name;
  SPI: both `cs_active` the select's level read where there is a select, Python `declared`, `delimiter`, Rust
  `clean`).
- `bits.deglitch`: Python may give its view's name; RVSWD's `frames`: Python those its reading framed, Rust the
  START…STOP it read.

## 6. Stability

The format number stays 1 until version 1, also through incompatible changes. A reader checks `format`
and ignores keys it does not know.
