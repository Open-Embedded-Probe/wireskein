# wireskein-view

WireSkein's GUI core: everything a screen of WireSkein needs that does not depend on how it is drawn. Plain Rust,
no GUI toolkit; it builds for wasm32 too. Every frontend (egui native first, a web one later, iced as a prototype)
draws what this crate produces and turns its input into commands. If the core is firm, any number of frontends can
come later (bench/notes/2026-11-25-gui-study.ja.md §18).

## What the core holds

| Module | What |
| --- | --- |
| `document` | A recording opened (.wireskein, .sr, .vcd through wireskein-io; by path, by its bytes, or made up): the part in view (digital lines with their summaries, analog channels), the parts, gaps and losses of the whole, its markers and notes, the analysis once a job gives it; a file's stamp on its disk (`DiskStamp`: `Session::file_changed_on_disk` for a frontend to poll, `Command::Reload` / `KeepOpenVersion`) |
| `job` | Background work as jobs: a line's summary (a block a step, at most `digital::STEP_EDGES` changes, drawn as it grows), analyze ("all" mode, a long part in pieces), decode with a spec's buses (the manual way), a run's verification (`VerifyWork`, a section at a time), the differences of two recordings (`CompareWork`). Progress (and, where the work counts them, units done of all: `JobControl::count`) and cancel shared with the job wherever it runs |
| `analysis` | Claims and their layers (coarse first) as annotation tracks and list rows; confidence (confirmed / likely / ambiguous / as declared, unread activity, restored clocks, glitches removed, cut short) |
| `session` | All the state: the recording, the layout, wave views (time window, zoom and pan with limits, going back, linked or not), the time base, the pointer, a pair of cursors, the selected range and item, the search, the results lists, the language, the keymap. Changed only by `apply(Command)` |
| `command` | Every change as a `Command` (serde, so a session replays from a JSON log); the catalogue of named commands (id, English and Japanese label, default key), `Keymap`, `palette` (fuzzy over both languages) |
| `layout` | Channel names, colours, order, heights, hidden ones, groups (folded), buses with a value lane, the radix (hex, dec, bin, ASCII); `lanes()` gives a wave view's rows top to bottom. Kept in the recording with its markers (`view/layout.json`), and read back from it first (`Session::layout_from_file`) |
| `markers` | As many markers as wanted (name, note, colour, point or span), kept in the file's `markers/markers.json`; notes (append-only `notes/`) |
| `callouts` | Boxes of text over the waves with an arrow to a time on a line, kept in the file's `view/callouts.json` with the markers; their box and arrow as drawn (`box_of`, `arrow_from`, `head`) |
| `measure` | The pulse under the pointer (width, period, frequency, duty), a cursor pair (Δt, frequency, per line edges, rising / falling, duty), next / previous edge (any, rising, falling), next glitch, the nearest edge (snap), a bus's values |
| `search` | Words over the analysis items (`addr=0x50 nack`, `addr>0x40`, `error`, `疑わしい`, `書き込み`), hits by layer and on the overview |
| `list` | A results list's model: a claim's layer, columns, filter, sort, following the waveform or not, radix; as many lists as wanted |
| `overview` | The minimap: activity, errors, doubtful readings, unread activity, hits, markers, selection, the views' windows, the reference's activity (`RefOverview`) and the differences of the two; the strip of parts, gaps and losses along the whole recording |
| `scene` | What a wave view draws in a frame: lanes with their shapes in pixels (digital runs, edges, busy blocks and not-yet-summarised stretches through cached tiles; analog bands; bus values; annotation boxes with the text that fits), the ruler, markers, cursors, pointer, selection, trigger |
| `text` | The UI's strings in English and Japanese (`tr(key, lang)`) |
| `export` | A results list as CSV or JSON; a range as a recording (wireskein-io's writers, markers and annotations cut as `convert` cuts them) |
| `protocols` | The protocols a bus can be decoded as by hand, for a form: each one's roles (from WireSkein's ledger, `src/wireskein/registry.toml`) and the settings a decode spec passes on; `check` says what a bus asked for lacks, `spec` makes the decode spec (`Command::AddManualBus`) |
| `run` | A test run opened (`Command::OpenRun`, feature `native`): run.json read and its capture opened at once, its verification a background job (`job::VerifyWork`, wireskein-verify's `verify_with` a section at a time: its progress in `Session::run_progress`, the sections judged in `run_sections_judged`; the run's captures can be opened meanwhile), then its results and its sections placed on its captures (bands in the scene, NG on the overview, `NextNg`, `ShowSection`) |
| `beside` | The recordings of the devices captured at the same time as the main one (`Document::beside`), all of them under it on its time: found beside its file by the alignment they hold, moved each on its own (`ShiftBeside`, kept in its file by `SaveMarkers`), put away (`CloseBeside`); they go, are cut and come back with the main one, and no differences are looked for. `Session::other` names any recording under the main one: 0 the compared one, from 1 these |
| `compare` | A second recording beside the main one (`Command::OpenReference` / `OpenReferenceBytes`, `CloseReference`), aligned in time: main tick = offset + scale × its tick, found from an alignment either file holds (`attach/alignment.json`'s `files`), the probe's clock (same boot), the wall clock, a marker in each, or by hand (`AlignReference`); its lanes under the main one's in the scene (`LaneKind::RefHeader` / `RefDigital` / `RefAnalog`), the pointer over them (`HoverReference`, `hover_pulse` on the main one's time) and the cursors across both (`reference_measure`); their differences (`Differences`, found by `DiffWork` from both recordings' edges as a job: a line of the same name at another level for longer than the tolerance, `SetDiffTolerance`; `NextDifference` / `PrevDifference` / `ShowDifference`, marks on the overview) |
| `capture` | The capture panel's model (`Command::Capture`): the devices the frontend's registry sees (and the kinds that could not look), a device opened for its facts and `Caps` then let go, the form fitted to those caps (lines with ids and names, analog lines, rate, samples or seconds, one-shot / repeat / stream, trigger (on an analog line at a voltage too) and pretrigger, threshold, reductions, on-loss, where to write, and the settings the device declares beyond these, `Caps::options`, drawn from their kind alone), its problems on their fields (its own checks, then `Caps::check`), a capture as a task with its progress (stage, bytes, backlog against the budget, losses) and stop, the result opened as the recording (in memory, or written as it ends; `Save` later), the last one again, presets by name |
| `live` | A capture's recording as it grows: what the capture's watcher (`Ctl::watching`) hands over, put into lines whose summaries grow as it comes; opened when a capture starts, replaced by its recording when it ends |
| `hints` | The automatic reading steered: what the user says of a claim (`Hint::Not` a reading refused, `Is` a protocol on lines with its baud rate, `Group` lines that are one bus) made into analyze's hints (`reject`, `groups`, `pins`, `buses`; docs/analysis-format.md §4.1) with the definitions directories' device packs (`Definitions`: a directory's `devices/` read, its protocols and marker dialects said to be Python's only). `Command::AddHint` / `RemoveHint` / `ClearHints` / `SetDefinitions` read the part again (the hints wait while buses asked for by hand are decoded); kept in the recording (`view/hints.json`) |
| `terminal` | Terminals of the text read on a bus: a claim's characters, or a relation's two lines (SCPI) in time by side; text cut at newlines, bytes mostly not text in hex cut at silences; a filter, following the view, a line shown on the waveform, copy (`AddTerminal` ..., `terminal_rows`, `terminal_text`, `take_terminal_scroll`) |
| `analysis_export` | The part's analysis written out as a job: the document `wireskein analyze --mode all` writes (a decode's with buses asked for by hand), or `wireskein annotate`'s rows for the file's `decode/annotations.json` (`Command::ExportAnalysis` / `SaveAnnotations`); what a job makes for the frontend comes through `Session::take_delivery` |
| `limits` | The measurements' quantities shown per line and their pass / fail limits (`MeasureCmd::Shown` / `Limit` / `LimitText`, typed in the quantity's unit: `parse_value`), checked as the table is measured (each pulse or cycle, or once over the range), the failures in time, on the overview and stepped through; kept in `view/measures.json` |
| `delay` | The delay of each edge of one line to the next edge of another (`Command::Delays`): rows, statistics, a histogram, edges unmatched, a limit (setup / hold) and its failures; at once when small, else a job |
| `remote` | The automation API's answers to a request a frontend let in (`handle`, `finish_wait`): the state, claims, rows in a range, the measurements of a range, commands as JSON and their outcomes (the desktop app serves it: `wireskein-gui --listen`) |
| `ext` | Extension points left open: derived channels (math, FFT), a device's `Caps` as a generic list of fields |
| `digital`, `analog`, `ann`, `shapes`, `tiles`, `time` | The drawing parts (from proto/gui/view-core): summary layers read per pixel, min / max / mean bands, annotations indexed by time and folded, 256 px tiles at a power-of-two zoom, the time base and ruler |
| `synth` | Made-up recordings (1e9 changes on the fly, an I2C bus) for tests, benches and a demo |

## The contract a frontend follows

1. **Hold a `Session` and send every change as a `Command`.** Input (keys, the wheel, a drag, a click in a list)
   becomes a command: `session.apply(Command::ZoomAt { x, factor })`, `Command::SelectItem { .. }`,
   `session.command_for_key(&chord)` for a key, `session.command_for(id)` for a palette entry. An error leaves the
   state as it was. `Outcome::Text` is an export to save; `Outcome::File` a file to keep (the web: a recording
   opened from bytes with its markers written in, from `SaveMarkers` or a save answered); `Outcome::Ui` is for the
   frontend alone (open the palette, a file dialog, the theme).
2. **Draw what the session gives, each frame.** `session.scene(view, char_px)` for a wave view (`Resize` it to the
   panel's width first; `hover_at(t, y)` turns a pointer into `Hover`, or `HoverReference` over the compared
   recording's lanes), `session.overview(width)` and
   `part_strip(width)` for the minimap, `list_len` / `list_rows(list, first, count)` / `take_scroll` for a list
   (only the rows in view), `hover_pulse` and `cursor_measure` for the measure panel, `palette(query)` and `keys()`,
   `text::tr(key, session.lang)` for strings. Colours of statuses are the frontend's theme; channel colours come
   from the layout. A merge of annotation items (`AnnBox` with no row) and the overview's error marks carry their
   share of bad items (`AnnBox::tally`, `Tally::shares`, `Mark::share`): draw each bad status as tall as its share.
3. **Run the jobs.** Either `session.step_jobs(n)` in the frame (no threads: the web), or
   `session.take_job()` → `job.run()` on a thread of its own → `session.finish_job(job)`. `session.jobs()` gives
   each job's progress; `Command::CancelJob` / `CancelAllJobs` stop them. A job for a recording no longer open is
   dropped when it comes back.
4. **Run the capture tasks** (listing devices, opening one, a capture: they block). Give the session the kinds of
   device first (`set_capture_registry`: wireskein-sources' `builtin()` in the native app, the demo alone in a
   test, none on the web, where the panel says capturing needs the native app). Then `take_capture_task()` →
   `task.run()` on a thread of its own → `finish_capture_task(task)` (true: the capture's recording was opened), or
   `step_capture_tasks()` in place. A capture is not a job: it lasts as long as asked and never waits behind one.
   While one runs, call `session.pump_live()` each frame: the growing recording takes what came, and the views
   follow its end (until one is moved along time; `CaptureCmd::FollowLive`).
5. **Ask before a recording kept nowhere else goes** (a capture in memory, markers not written back): with
   `session.ask_unsaved`, a command that would let it go (open another, a new capture, close, `Command::Quit`)
   then waits, `session.confirm()` says what is unsaved and what waits, and the frontend shows it and sends
   `Command::Unsaved(Answer::Save { path } | Discard | Cancel)`; `take_quit()` says when the app may close.
   `ask_unsaved` is on by default (both frontends draw the question; turn it off only for a frontend that cannot).
   A capture that ends while another recording with something unsaved is open asks too (`Then::OpenCaptured`):
   its recording waits in the session until the answer, which cannot be cancel (`Confirm::can_cancel`), and
   nothing else lets the open one go meanwhile. On the web, markers and notes of a WireSkein file opened from bytes
   count as unsaved: saving them gives the file back with them (`Outcome::File`; its `origin` the URL the bytes came
   from, `Command::OpenBytesFrom`, where a frontend served by `wireskein gui` writes it back; none: a download).
6. **A run the frontend reads** (the web served by `wireskein gui`, which has no disk of its own):
   `Command::OpenRunGiven { dir, captures }` with run.json's captures, `OpenRunCaptureBytes` for each capture it
   fetches (the run kept, as `OpenRunCapture` keeps it), `RunVerified { dir, report, sections }` with the
   verification it was given (verify's JSON report and the run's sections) or its `error`. Sections, bands, NG and
   `ShowSection` on the capture open then work as for a run read from a disk.

Nothing in the core waits on a clock or a thread, so a session is tested without a screen (`tests/session.rs`).

## Features

`native` (on by default): paths on a disk (`Command::OpenPath`, `SaveMarkers`, `AddNote`, `ExportRange`, `OpenRun`
through wireskein-verify). Without
it (`--no-default-features`, the web) recordings come as bytes (`OpenBytes`, `OpenBytesFrom`), markers and notes are
written into them (`SaveMarkers`, `AddNoteAt` with the frontend's time: no clock there), a run comes from the
frontend (`OpenRunGiven`, `RunVerified`), and the commands that need a file answer so. Both build for
`wasm32-unknown-unknown`.

## Bench

`cargo run --release -p wireskein-view --example view_bench -- [TOTAL_CHANGES] [ITEMS] [PER_BUCKET]`: the
prototype's view-bench (summaries, a frame of 16 lines at 8 zooms, tiles while panning, annotations, analog), then
a wave view's scene through a session.
