# Run format `wireskein-run/1` and verification results

[日本語](run-format.ja.md)

This is the specification of a test run and of its verification results. Any language may write and read it by following this specification (in Python, `wireskein.runlog` writes it and `wireskein verify` reads it). The capture files themselves are described in [WireSkein file format](wireskein-format.md), and the segment rules in [Markers](markers.md). On an incompatible change, `format` is bumped, and readers reject runs with values they do not know ([Design decisions](design.md) §1).

## 1. Run

A run is a directory.

| Item | Contents |
| --- | --- |
| `run.json` | Log, list of captures, expectations (§2) |
| `cNNNN.wireskein` | One capture per acquisition (starting at `c0001`) |

The run is a directory, with each capture in a separate file, so that if the test crashes partway, the captures taken up to that point remain.

## 2. `run.json`

| Key | Type | Meaning |
| --- | --- | --- |
| `format` | string | `"wireskein-run/1"`. Readers reject runs with any other value |
| `meta` | object | Information about the run (what was passed to `Recorder(out, **meta)`) |
| `log` | array | Log: `{"host_ns": integer, "src": "marker" / "host" / "dut" / "note" / "lost", "text": string}`. `host_ns` is the host clock, `time.monotonic_ns()` (the clock a capture's `meta.probe.clock` reads the host on). Lines are in `host_ns` order. Lines on the probe's clock also have `probe_ns` and more (§2.4) |
| `captures` | array | Captures: `{"file": name, "host_ns": integer, "channels": [name...], "path": segment path}`; `host_ns` is when it was armed |
| `results` | array (optional) | Verdicts the test made itself (`Recorder.result`): `{"path", "check", "status", "measured", "reason", "notices", "capture"}`, reported by verification as its own (§3); a path that is no segment is `ng` |
| `expect` | object | Maps a segment path to `{"checks": [check...]}` |

### 2.1 Segments and paths

- Headings (`#` is a test, `##` is a step; a heading with no name closes) are written to `log` with `src: "marker"`, and build the segment tree.
- A segment path is the heading names joined with `/` (e.g. `test_pwm/duty=64`).
- **When the same name repeats under the same parent, the first keeps the name as is, and from the second on `[1]`, `[2]`, ... are appended** (e.g. `duty=64`, `duty=64[1]`).
- Numbering starts from the second occurrence so that adding the same name later does not change the paths of earlier segments or the expectation keys attached to them.
- Marker segment paths such as those of `wireskein analyze --segment` follow the same rule.

### 2.2 Capture assignment

- `captures[].path` is the path of the deepest segment open when the capture was taken. When taken outside any segment, the key itself is omitted.
- Verification treats a capture with `path` as belonging to that segment (and its ancestors).
- A capture without `path` (in a run written by another tool) is assigned to the segment that contains its `host_ns`.
- A segment opened and closed by lines on the probe's clock is the exception: the captures holding it are assigned to it, cut to its time (§2.4).

### 2.3 Checks

Each element of `checks` is an object `{"kind": ..., ...}`. `kind` is one of `becomes`, `square`, `level`, `starts`, `ends`, `only_moving`, `pulses`, `i2c`, `spi`, `qspi`, `uart`, `rs485`, `can`, `voltage`, `phase`, `skew`, `dead_time`, `i2c_timing`, `rgb_led`, `onewire`, `ir`, `lin`, `i2s`, `spdif`, `quadrature`, `sd_spi`, `protocol`. The keys and meaning of each check are in [Testing with captures](capture-test-guide.md) §4 (the functions of the same names in Python's `wireskein.runlog` build these objects).

A key left out of a check takes the default of its builder (the function of the same name in `wireskein.runlog`): `{"kind": "square", "pin": "PA1", "freq_hz": 1000}` is judged as `square("PA1", 1000)` is, `freq_rel` 0.02 and so on. A key the builder cannot go without (`pin`, `freq_hz` here) must be given. So a run written by another tool, and `wireskein verify CAPTURE --checks`, need name only what they mean. A key the check does not take (`txt` for `text`), or a needed one left out, makes it `ng` and the reason says which: a part of a check is never left out in silence. So is a value of another kind than the key takes (`"1000"` for `1000`, a `mode` of 4): the reason names the key and what it takes. `note` is free for a remark of your own, and read by nobody.

Names of the values a check compares (one rule for every check):

| Form | Meaning | Example |
| --- | --- | --- |
| `<quantity>_<unit>` | The expected value | `freq_hz`, `delay_s`, `level_v`, `phase_deg`; a ratio has no unit (`duty`) |
| `<quantity>_rel` | Tolerance relative to the expected value (as `pytest.approx`'s `rel`) | `freq_rel`, `baud_rel`, `period_rel` |
| `<quantity>_abs_<unit>` | Tolerance in the quantity's unit (as `pytest.approx`'s `abs`); a ratio has no unit | `delay_abs_s`, `level_abs_v`, `phase_abs_deg`, `duty_abs` |
| `<quantity>_min_<unit>`, `<quantity>_max_<unit>` | A limit; either side alone | `dead_min_s`, `t0h_max_s`, `reset_min_s`, `break_min_bits`, `ncr_max_bytes`, `errors_max` (a count), `jitter_max` (the standard deviation of the periods over their median, a ratio) |

The quantity is the same word as the expected value's (`freq_hz` → `freq_rel`). Units come last (`_s`, `_hz`, `_v`, `_deg`, `_bits`, `_bytes`); a count or a ratio has none.

- When `threshold` (V, or `(low, high)`) is given, the logic checks (`becomes`, `square`, `level`, `starts`, `ends`, `pulses`, `i2c`, `spi`, `uart`, `phase`, `skew`, `dead_time`, `i2c_timing`, `rgb_led`, `onewire`, `ir`, `lin`, `i2s`, `spdif`, `quadrature`, `sd_spi`, `protocol`) read an analog channel as logic.
- `only_moving` looks at logic channels only.

### 2.4 Lines on the probe's clock

Code on the probe may keep a log on its own clock (oep-probe-arduino's `OepProbeLog.h`, oep-client-python's `oep_client.probe_log`). The lines are kept instead of sent, so it is faster than a UART and needs no pin. `Recorder.probe_lines(rows, lost=...)` writes them into the log.

| Key | Type | Meaning |
| --- | --- | --- |
| `probe_ns` | integer | The line's time on the probe's clock (ns since its boot; the clock of OEP core §7.7's uptime_ns) |
| `boot_id` | integer (OEP's boot_id) | The boot of that clock |
| `probe` | string (optional) | Which probe (e.g. `"oep://30eda0123456"`: the probe's place, its OEP address without the route, so one probe has one value whatever way it was reached) |
| `uncertainty_ns` | number (optional) | Uncertainty of the line's own time (±ns) |

- `host_ns` is always given too (the probe's time converted to the host clock). The segment tree and the order of lines come from `host_ns`.
- Heading lines (`src: "marker"`) open and close segments like any heading. Other lines are `src: "dut"`.
- **A segment whose opening and closing lines both have `probe_ns`** is placed by its position in the captures. When a capture part's `meta.start_ns` is on the same clock (the same `boot_id`; when the line gives `probe`, the capture's `meta.probe.address` is the same, or without it its `meta.source` with the route after `?` dropped), a line's tick is (`probe_ns` − `start_ns`) × the tick rate. A capture holding the segment is assigned to it whatever its recorded `path`, and only the segment's time is cut out and checked.
- The bounds' uncertainty is the capture part's `start_uncertainty_ns` plus the lines' `uncertainty_ns`. A check runs on two windows, the bounds moved out and moved in; when the verdicts differ, it is `unchecked` (the verdict depends on where the bounds fall), never silently `ok`. A segment shorter than its uncertainty is `unchecked`.
- A segment that begins before a capture (or ends after it) is cut at the capture's edge, said in the result's `measured` `clipped`.
- With no capture on the same clock, the segment's expectations are `ng` for having no capture. A capture near in time is never used instead.
- A capture's boot is read from `meta.boot_id`, `meta.probe.boot_id`, or the `boot_id` of `meta.probe.clock`; `Recorder.capture(..., boot_id=...)` puts it in.
- What the probe dropped of its lines (its buffer overflowed, marks skipped) becomes a `src: "lost"` line, and verification gives a `probe_log` `ng`: which segments are right is not known.
- `Recorder.close()` also copies the probe's lines into each capture file's markers (`by: "probe-log"`, [file format](wireskein-format.md) §5.2), so a viewer shows them on the waveform.
- `run.json` is written by `close()` only. A `Recorder` begun in a directory that holds an earlier run renames that one's log to `run.json.old`, so a run that ends before its `close()` is reported as having no `run.json`, not judged by the earlier one.
- Expectations for a segment of the probe's lines are given with `Recorder.expect(path, [checks...])`.
- **The host's headings on the probe's clock.** `Recorder.use_clock(clock, probe=...)` (or `clock=` / `probe=` of `section()` and `heading()`) reads the probe's clock (OEP core §7.7: oep-client-python's `Host.clock`) at each heading and writes it with `probe_ns` (the probe's reading), `boot_id` and `probe`, and `host_ns` the host time the reading stands for (the midpoint of the round trip). So a section the host opens and closes, changing the condition inside it (an op on the probe, a command over the console), is cut out of one long capture as above. The reading is exact on the probe's clock, and the probe handles what the host sends after it later, so the line has no `uncertainty_ns`. A clock that cannot be read leaves the heading without `probe_ns` and adds a `src: "lost"` line (`probe_log` `ng`): the section's bounds are not known.

## 3. Verification results

Verification returns a report (`wireskein verify --json`): `format` (`"wireskein-report/1"`), `run` (the run directory), `meta` (the run's), `results` (one per check, below), `summary` (how many of each status, segments and captures), `tree_issues` (problems of the heading structure), and `log` with `--log` (each line's `host_ns`, `src`, `text`, `probe_ns`).

A result:

| Key | Meaning |
| --- | --- |
| `path` | Segment path |
| `capture` | Capture file name (null if no capture matched) |
| `check` | Check kind (`kind`), or a check of the record itself: `segment` (no segment with the path), `capture` (no capture in the segment, or a capture that lost data), `markers`, `probe_log` |
| `status` | One of the four below |
| `ok` | true if `status` is `ok`, false if `ng`, null otherwise (reading `status` is more reliable) |
| `expected`, `measured`, `reason` | Expectation, measured value, reason |
| `notices` | What the check found that the protocol allows but a test may want to see, one by one: `kind`, `tick` and `part` (where in the capture), and the kind's values ([guide](capture-test-guide.md) §4.9). Always recorded, whatever the status |

Statuses:

| `status` | Meaning | Fails by default |
| --- | --- | --- |
| `ok` | As expected | No |
| `ng` | Differs from the expectation; also no segment, no capture, or lost data | Yes |
| `unchecked` | Could not be checked (pin not in the capture, no voltage conversion, a limit on something the capture never shows, etc.) | **Yes** (No with `--allow-unchecked`) |
| `measured` | Requested as measured only (`uart(baud=None)` etc.). Returns the measured value | No |

- `unchecked` fails by default because most such cases are mistakes in the test or missing wiring or capture.
- The summary (`summary`) is the counts of `ok`, `ng`, `unchecked` and `measured`, the number of notices (`notices`), plus the number of segments and the number of captures.
- `wireskein verify -v` lists each notice under its result; `--mark` (`verify(run, mark=True)`) also writes the notices and the changes `becomes` found into the capture files' markers (`by: "verify"`, [file format](wireskein-format.md) §5.2), replacing verify's earlier ones; and each section's verdict on each capture that holds it (its span, worst status and checks) into the file's `verify/verdicts.json` ([file format](wireskein-format.md) §5.8), so the viewer shows OK / NG on the time axis from the capture file alone.
- The shapes of the report JSON (`--json`) and JUnit XML (`--junit`) follow this table. In JUnit, `ng` is failure, `unchecked` is failure by default (skipped when allowed), and `measured` is passed (with the measured value in system-out).
- Text lines (`lines()`) are for people to read, and their shape is not guaranteed. Programs read the JSON.
- `wireskein.verify.sections(run)` gives every segment with the captures that hold it, cut to it, without judging anything: each `path`, `file`, `label`, `window` (ticks of the capture part; none for a capture assigned whole), `part` and the `capture` of that stretch, or `why` none holds it. Any analysis runs on it (`wireskein states RUN --section PATH`).
