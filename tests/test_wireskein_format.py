"""The .wireskein layout (docs/wireskein-format.md) checked on what each writer writes, and each reader on what the
other writes.

The writers: Python's (`wireskein.capture.write`, `_fileformat.write`; `fileio.save` under WIRESKEIN_RUST=none;
attach, note, markers and annotations added), the Rust core's (`fileio.save` and attach / note through
wireskein._core), and `wireskein-rs` (`convert --part`, `note`, `attach`, `annotate --save`, `capture` from the demo
device with a loss). The layout is checked with the standard library only (zipfile, json), as another language would
read the file; the readers are Python's (`wireskein.capture.read`, `_fileformat.read_parts`) and Rust's
(`wireskein._core.read_file`, `wireskein-rs info`). The Rust parts are skipped where they are not built.
"""

import contextlib
import importlib.util
import io
import json
import math
import os
import re
import shutil
import subprocess
import sys
import zipfile
from fractions import Fraction
from pathlib import Path

import numpy as np
import pytest

from wireskein import _fileformat as fileformat, _rust, capture as wc, cli
from wireskein.decode import _load as load

ROOT = Path(__file__).resolve().parent.parent
HAS_CORE = importlib.util.find_spec("wireskein._core") is not None
core = pytest.mark.skipif(not HAS_CORE, reason="the Rust core (wireskein._core) not built")


def _binary() -> str | None:
    if os.environ.get("WIRESKEIN_RS"):
        return os.environ["WIRESKEIN_RS"]
    dirs = [Path(os.environ["CARGO_TARGET_DIR"])] if os.environ.get("CARGO_TARGET_DIR") else []
    for d in [*dirs, ROOT / "target"]:
        for kind in ("release", "debug"):
            if (d / kind / "wireskein-rs").is_file():
                return str(d / kind / "wireskein-rs")
    return shutil.which("wireskein-rs")


RS = _binary()
rs_cli = pytest.mark.skipif(RS is None, reason="wireskein-rs not built (cargo build -p wireskein-cli)")


# ---------------- the layout, as the document states it (standard library only) ----------------

MAX_TERM = 2**53 - 1
PART_META = ("start_ns", "start_uncertainty_ns", "trigger_tick", "time_base_slipped")
TIME = re.compile(r"^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(\.\d+)?([+-]\d\d:\d\d|Z)$")     # ISO 8601 with its offset


def _fraction_ok(x, signed=False) -> bool:
    return (isinstance(x, list) and len(x) == 2 and all(isinstance(v, int) and not isinstance(v, bool) for v in x)
            and x[1] >= 1 and x[1] <= MAX_TERM and abs(x[0]) <= MAX_TERM and (signed or x[0] >= 0))


def _int(x) -> bool:
    return isinstance(x, int) and not isinstance(x, bool)


def _events_count(data: bytes) -> int:
    """Events in an `events` channel's data (§4.4: a LEB128 gap, then one byte each)."""
    i = k = 0
    while i < len(data):
        while data[i] & 0x80:
            i += 1
        i += 2
        k += 1
    assert i == len(data), "an event cut short"
    return k


def layout_problems(path) -> list[str]:
    """What breaks docs/wireskein-format.md §2 - §5 in a WireSkein file, as a reader in any language would see it."""
    bad = []
    with zipfile.ZipFile(path) as z:
        infos = z.infolist()
        names = [i.filename for i in infos]
        if len(set(names)) != len(names):
            bad.append("two entries of one name (§5)")
        # §2.1: wireskein.json first, stored, {"format": "wireskein/1"}
        if not infos or infos[0].filename != "wireskein.json" or infos[0].compress_type != zipfile.ZIP_STORED:
            bad.append("wireskein.json is not the first entry, stored (§2.1)")
        if json.loads(z.read("wireskein.json")) != {"format": "wireskein/1"}:
            bad.append("wireskein.json is not {\"format\": \"wireskein/1\"} (§2.1)")
        if (infos[0].header_offset, len(infos[0].filename)) != (0, len("wireskein.json")):
            bad.append("wireskein.json's name not at byte 30 (§2.1)")
        bad += [f"{i.filename}: compression {i.compress_type} (§2: deflate or stored)" for i in infos
                if i.compress_type not in (zipfile.ZIP_STORED, zipfile.ZIP_DEFLATED)]
        # §3: capture.json
        head = json.loads(z.read("capture.json"))
        if not (isinstance(head.get("id"), str) and re.fullmatch(r"[0-9a-f]{32}", head["id"])):
            bad.append(f"id {head.get('id')!r}: 32 lowercase hex digits (§3)")
        if not _fraction_ok(head.get("tick_hz")) or head["tick_hz"][0] == 0:
            bad.append(f"tick_hz {head.get('tick_hz')!r} (§3)")
        layout = head.get("layout")
        if layout not in ("timeline", "segments"):
            bad.append(f"layout {layout!r} (§3)")
        if not isinstance(head.get("complete"), bool):
            bad.append("complete is not a boolean (§3.4)")
        parts = head.get("parts")
        if not isinstance(parts, list) or not parts:
            return bad + ["no parts (§3)"]
        if not isinstance(head.get("meta"), dict):
            bad.append("the capture's meta is not an object (§3)")
        # §3.4: losses
        lost = head.get("lost")
        if head.get("complete") is True and lost is not None:
            bad.append("lost in a complete capture (§3.4: a writer does not put it)")
        if head.get("complete") is False and not (isinstance(lost, list) and lost):
            bad.append("an incomplete capture without its losses (§3.4)")
        for x in lost or []:
            if not (_int(x.get("after_part")) and -1 <= x["after_part"] < len(parts)):
                bad.append(f"loss {x}: after_part (§3.4)")
            if not isinstance(x.get("reason"), str) or not isinstance(x.get("stopped"), bool):
                bad.append(f"loss {x}: reason and stopped (§3.4)")
            if "ticks" in x and not (_int(x["ticks"]) and x["ticks"] >= 0):
                bad.append(f"loss {x}: ticks (§3.4)")
            if x.get("after_part") == len(parts) - 1 and x.get("stopped") is not True:
                bad.append(f"loss {x}: after the last part, so stopped (§3.4: no part follows)")
        files, names0 = set(), None
        for k, p in enumerate(parts):
            if not _int(p.get("ticks")) or p["ticks"] < 0:
                bad.append(f"part {k}: ticks (§3)")
                continue
            if layout == "timeline" and not _int(p.get("tick0")):
                bad.append(f"part {k}: a timeline part without its tick0 (§3.4)")
            if not isinstance(p.get("meta"), dict):
                bad.append(f"part {k}: meta is not an object (§3)")
            chans = p.get("channels", [])
            cn = [c.get("name") for c in chans]
            if len(set(cn)) != len(cn):
                bad.append(f"part {k}: channel names repeat (§3)")
            if names0 is not None and set(cn) != names0:
                bad.append(f"part {k}: channels {sorted(cn)}, part 0 has {sorted(names0)} (§3)")
            names0 = set(cn)
            ends, logic_starts = [], []
            for c in chans:
                bad += [f"part {k} {c.get('name')}: {m}" for m in _channel_problems(z, c, head["tick_hz"], ends,
                                                                                     logic_starts)]
                files.add(c.get("file"))
            if ends and p["ticks"] > max(ends):
                bad.append(f"part {k}: {p['ticks']} ticks, its channels end at {max(ends)} (§3)")
            if ends and p["ticks"] < max(ends) and any(s >= p["ticks"] for s in logic_starts):
                bad.append(f"part {k}: a logic sample begins at or after its {p['ticks']} ticks (§3)")
        # §2, §2.4, §5: every other entry is a defined one
        for n in names:
            if n in ("wireskein.json", "capture.json") or n in files:
                continue
            if n.startswith("attach/"):
                if n == "attach/" or n.startswith("attach//") or ".." in n.split("/"):
                    bad.append(f"{n}: a bad attachment name (§5)")
            elif n.startswith("notes/"):
                if not re.fullmatch(r"notes/\d{4,}\.json", n):
                    bad.append(f"{n}: a note's name (§5)")
                    continue
                note = json.loads(z.read(n))
                if not (isinstance(note.get("time"), str) and TIME.match(note["time"]) and "content" in note):
                    bad.append(f"{n}: a note needs time (ISO 8601 with its offset) and content (§5)")
            elif n == "markers/markers.json":
                bad += _markers_problems(json.loads(z.read(n)), len(parts))
            elif n == "decode/annotations.json":
                bad += _annotations_problems(json.loads(z.read(n)), len(parts))
            else:
                bad.append(f"{n}: not an entry this version defines (§2.4: reserved or unknown)")
        notes = sorted(int(n[6:-5]) for n in names if re.fullmatch(r"notes/\d{4,}\.json", n))
        if notes != list(range(1, len(notes) + 1)):
            bad.append(f"notes numbered {notes} (§5: from 0001, one more each)")
    return bad


def _channel_problems(z, c, tick_hz, ends, logic_starts) -> list[str]:
    bad = []
    enc, n, f = c.get("encoding"), c.get("n"), c.get("file")
    if not isinstance(c.get("name"), str) or not isinstance(f, str) or not _int(n) or n < 0:
        return ["name, file and n (§3)"]
    if f not in z.namelist():
        return [f"its data {f} is not in the zip (§3)"]
    data = z.read(f)
    if "acquisition" in c and not isinstance(c["acquisition"], dict):
        bad.append("acquisition is not an object (§3.1.1)")
    if enc in ("bits", "events", "any_high", "any_low", "change_latch"):
        step, phase = c.get("step"), c.get("phase")
        if not (_int(step) and step >= 1 and _int(phase) and phase >= 0):
            return bad + ["step and phase (§3)"]
        ends.append(phase + n * step)
        if n:
            logic_starts.append(phase + (n - 1) * step)
        if enc == "bits":
            if len(data) != (n + 7) // 8:
                bad.append(f"{len(data)} bytes for {n} samples (§4.1)")
            elif n % 8 and data[-1] >> (n % 8):
                bad.append("bits past n are not 0 (§4.1)")
        elif enc == "events":
            if c.get("start_level") not in (0, 1) or not _int(c.get("events")):
                bad.append("start_level and events (§4.4)")
            elif _events_count(data) != c["events"]:
                bad.append(f"{_events_count(data)} events in the data, {c['events']} in the header (§4.4)")
        else:
            b = 2 if enc == "change_latch" else 1
            if len(data) != (n * b + 7) // 8:
                bad.append(f"{len(data)} bytes for {n} intervals of {b} bits (§4.5)")
            if enc == "change_latch" and c.get("start_level") not in (0, 1):
                bad.append("change_latch without its start_level (§4.5)")
    elif enc in ("analog", "analog-f32"):
        rate, t0 = c.get("rate_hz"), c.get("t0_ticks")
        if not (_fraction_ok(rate) and rate[0] > 0 and _fraction_ok(t0, signed=True)):
            return bad + ["rate_hz and t0_ticks (§3.1)"]
        width = c.get("width") if enc == "analog" else 32
        if enc == "analog" and width not in (8, 16, 32):
            return bad + [f"width {width!r} (§4.2)"]
        if len(data) != n * width // 8:
            bad.append(f"{len(data)} bytes for {n} samples of {width} bits (§4.2, §4.3)")
        tick = Fraction(*tick_hz)
        ends.append(math.ceil(Fraction(*t0) + n * tick / Fraction(*rate)))
    else:
        bad.append(f"encoding {enc!r}: not one this version writes (§4)")
    return bad


def test_what_a_viewer_keeps_in_the_entries_is_passed_over_and_kept(tmp_path):
    """What WireSkein's GUI keeps in the entries beyond what this reader uses: a marker's `hidden` (§5.2), the range
    shown among view/analysis.json's `ranges` (`"shown": true`, §5.9) and view/layout.json's `markers_hidden` (§5.5).
    Read without complaint, kept when the markers are rewritten by a tool, and carried into a range written out."""
    from wireskein._engine.csvio import shown_of_layout
    p = synthetic(tmp_path / "v.wireskein")
    fileformat.set_markers(p, [
        {"t": 20, "label": "a", "by": "viewer", "hidden": True, "part": 0},
        {"t": 30, "end": 60, "label": "b", "by": "viewer", "part": 0},
        {"t": 5, "label": "c", "by": "viewer", "hidden": True, "part": 1}])
    assert [(m["label"], m.get("hidden")) for m in fileformat.markers(p)] == [("a", True), ("b", None), ("c", True)]
    # a tool's markers put beside them: the viewer's as they were, their hiding with them
    fileformat.add_markers(p, [{"t": 40, "label": "tool", "part": 0}], "tool")
    assert [(m["label"], m.get("hidden")) for m in fileformat.markers(p)] == [
        ("a", True), ("b", None), ("c", True), ("tool", None)]
    ranges = {"format": fileformat.VIEW_ANALYSIS_FORMAT, "ranges": [
        {"part": 0, "t": 10, "end": 50},
        {"part": 0, "t": 15, "end": 90, "shown": True},
        {"part": 1, "t": 0, "end": 40, "shown": True}]}
    fileformat.put(p, fileformat.VIEW_ANALYSIS, ranges)
    layout = {"format": "wireskein-view-layout/1", "layout": {"channels": [], "markers_hidden": True}}
    fileformat.put(p, "view/layout.json", layout)
    ex = fileformat.extras(p)
    assert json.loads(ex[fileformat.VIEW_ANALYSIS]) == ranges
    assert json.loads(ex["view/layout.json"]) == layout
    # the layout read for what this reader uses of it: nothing here, and no complaint about the key it does not know
    assert shown_of_layout(ex["view/layout.json"]) == {}
    # ticks 25 to 70 of part 0 written out: the markers there with their hiding, both ranges cut to it (the one
    # shown still marked so), the layout as it was
    cut = fileformat.cut_extras(ex, 0, 25, 70)
    assert [(m["label"], m["t"], m.get("end"), m.get("hidden")) for m in json.loads(cut[fileformat.MARKERS])["markers"]] == [
        ("b", 5, 35, None), ("tool", 15, None, None)]
    assert json.loads(cut[fileformat.VIEW_ANALYSIS])["ranges"] == [
        {"part": 0, "t": 0, "end": 25},
        {"part": 0, "t": 0, "end": 45, "shown": True}]
    assert cut["view/layout.json"] == ex["view/layout.json"]
    # part 1 alone: its hidden marker and its range shown
    cut = fileformat.cut_extras(ex, 1, 0, 100)
    assert [(m["label"], m["t"], m.get("hidden"), m["part"]) for m in json.loads(cut[fileformat.MARKERS])["markers"]] == [
        ("c", 5, True, 0)]
    assert json.loads(cut[fileformat.VIEW_ANALYSIS])["ranges"] == [{"part": 0, "t": 0, "end": 40, "shown": True}]


def _markers_problems(doc, n_parts) -> list[str]:
    bad = [] if doc.get("format") == "wireskein-markers/1" else ["markers format (§5.2)"]
    for m in doc.get("markers", []):
        if not (isinstance(m.get("t"), (int, float)) and isinstance(m.get("label"), str)):
            bad.append(f"marker {m}: t and label (§5.2)")
        part = m.get("part", None if n_parts > 1 else 0)
        if not (_int(part) and 0 <= part < n_parts):
            bad.append(f"marker {m}: its part (§5.2: always given in a file of two parts or more)")
    return bad


def _annotations_problems(doc, n_parts) -> list[str]:
    bad = [] if doc.get("format") == "wireskein-annotations/1" else ["annotations format (§5.3)"]
    for r in doc.get("rows", []):
        if not (isinstance(r.get("name"), str) and isinstance(r.get("items"), list)):
            bad.append(f"row {r.get('name')!r}: name and items (§5.3)")
        part = r.get("part", None if n_parts > 1 else 0)
        if not (_int(part) and 0 <= part < n_parts):
            bad.append(f"row {r.get('name')!r}: its part (§5.3: always given in a file of two parts or more)")
        for it in r.get("items", []):
            if not (_int(it.get("s")) and isinstance(it.get("text"), str)):
                bad.append(f"row {r.get('name')!r}: item {it}: s and text (§5.3)")
                break
    return bad


# ---------------- a synthetic capture of every kind of channel ----------------

TICK = Fraction(1_000_000)


def _part(k: int):
    """One part of 1000 ticks: bits at one tick and at a step of its own, events at one tick and at 4 ticks, the three
    reductions, raw and volts analog. k shifts the waveforms so that the parts differ."""
    rng = np.random.default_rng(10 + k)
    a = (np.arange(1000) // (7 + k) % 2).astype(np.uint8)
    e_ticks = sorted({int(x) for x in rng.integers(1, 1000, 40)})
    c_quanta = sorted({int(x) for x in rng.integers(0, 250, 30)})
    s = (np.arange(124) // 3 % 2).astype(np.uint8)
    hi = (rng.random(100) < 0.3).astype(np.uint8)
    lo = (rng.random(100) < 0.7).astype(np.uint8)
    lvl = np.cumsum(rng.random(100) < 0.2) % 2
    latch = (lvl | (np.diff(np.concatenate(([0], lvl))) != 0) << 1).astype(np.uint8)
    raw = (np.arange(100) * (37 + k) % 4096).astype("<u2")
    raw[:2] = [0, 4095]                                          # clipped at both ends
    lv = 0
    levels = []
    for _ in c_quanta:
        lv ^= 1
        levels.append(lv)
    return [fileformat.Channel("A", fileformat.pack(a.tobytes()), 1000, acquisition={"pin": 3}),
            fileformat.events("E", e_ticks, [(i + 1) % 2 for i in range(len(e_ticks))], [1] * len(e_ticks), 1000),
            fileformat.events("C", c_quanta, levels, [1] * len(c_quanta), 250, step=4),
            fileformat.Channel("S", fileformat.pack(s.tobytes()), 124, step=8, phase=3),
            fileformat.reduced("H", "any_high", hi, 10),
            fileformat.reduced("L", "any_low", lo, 10),
            fileformat.reduced("Q", "change_latch", latch, 10),
            fileformat.AnalogChannel("V", raw.tobytes(), 100, Fraction(100_000), Fraction(0), "analog", 16, 12, 2048,
                                     805664, "V", {"pin": 7, "attenuation_db": 11}),
            fileformat.analog_volts("F", np.linspace(0, 3.3, 50).tolist(), Fraction(50_000), t0_ticks=Fraction(3, 2))]


def synthetic(path, layout="timeline", lost=True) -> Path:
    """Two parts (a timeline with a gap of 500 ticks, or segments), a loss between them, meta of the capture and of
    each part."""
    parts = [wc.Part(None, _part(k), {"start_ns": 10_000 + k * 1_500_000, "start_uncertainty_ns": 250,
                                      **({"trigger_tick": 100} if k == 0 else {"time_base_slipped": True}),
                                      "boot_id": 77},
                     tick0=(0, 1500)[k] if layout == "timeline" else None) for k in range(2)]
    cap = wc.Capture(TICK, parts, layout,
                     [{"after_part": 0, "ticks": 500, "reason": "synthetic: the probe dropped a segment",
                       "stopped": False}] if lost else [],
                     {"source": "synthetic", "probe": {"model": "none", "clock": {"before": {"host_ns": 1}}},
                      "label": "\u00fcn\u00efcode"})
    return wc.write(path, cap)


@contextlib.contextmanager
def rust_parts(value: str | None):
    """WIRESKEIN_RUST set (None: unset, the default: every part Rust's where the core is built)."""
    old = os.environ.get(_rust.RUST_ENV)
    if value is None:
        os.environ.pop(_rust.RUST_ENV, None)
    else:
        os.environ[_rust.RUST_ENV] = value
    try:
        yield
    finally:
        if old is None:
            os.environ.pop(_rust.RUST_ENV, None)
        else:
            os.environ[_rust.RUST_ENV] = old


def add_entries(path, n_parts: int) -> None:
    """An attachment, two notes, markers and annotations added to a file (by the attach and note switched on)."""
    fileformat.attach(path, "setup.json", {"rate": "1M"})
    fileformat.attach(path, "d/readme.txt", "hello")
    fileformat.note(path, "first")
    fileformat.note(path, {"k": [1, 2.5]}, kind="analysis")
    fileformat.add_markers(path, [{"t": 5, "label": "start", "part": n_parts - 1},
                                  {"t": 10, "end": 20, "label": "span", "part": 0}], by="test")
    wc.write_annotations(path, {"format": "wireskein-annotations/1", "source": "test",
                                "rows": [{"name": "r", "items": [{"s": 1, "e": 2, "text": "x", "level": "ok"}],
                                          "part": n_parts - 1}]})


def run_cli(*args) -> tuple[str, str, int]:
    """`wireskein ARGS` in this process: (stdout, stderr, exit code)."""
    out, err, code, old = io.StringIO(), io.StringIO(), 0, sys.argv
    sys.argv = ["wireskein", *map(str, args)]
    try:
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            try:
                cli.main()
            except SystemExit as e:
                code = e.code if isinstance(e.code, int) else 1
                if not isinstance(e.code, int) and e.code is not None:
                    err.write(f"{e.code}\n")
    finally:
        sys.argv = old
    return out.getvalue(), err.getvalue(), code


def rs(*args) -> tuple[str, str, int]:
    r = subprocess.run([RS, *map(str, args)], capture_output=True, text=True, cwd=ROOT)
    return r.stdout, r.stderr, r.returncode


# ---------------- what the readers read, side by side ----------------

def py_read(path) -> dict:
    """Python's reader (standard library and numpy, wireskein.capture): per part its ticks, tick0, meta (the capture's
    and the part's), each logic line's (level before, changes, step, phase) and each analog channel's values."""
    cap = wc.read(path)
    out = {"tick_hz": cap.tick_hz, "layout": cap.layout, "complete": cap.complete, "lost": cap.lost,
           "meta": cap.meta, "id": cap.id, "parts": []}
    for p in cap.parts:
        lines, analog = {}, {}
        for c in p.channels:
            if isinstance(c, wc.Analog):
                analog[c.name] = (c.encoding, [float(v) for v in c.values()], c.rate_hz, c.t0_ticks)
            else:
                init, edges = c.changes()
                lines[c.name] = (int(init), [int(x) for x in edges], c.step, c.phase)
        out["parts"].append({"ticks": p.ticks, "tick0": p.tick0, "meta": p.meta, "lines": lines, "analog": analog})
    return out


def rust_read(path) -> dict:
    """The Rust reader (wireskein-io through wireskein._core), each part on its own, in py_read's shape."""
    from wireskein import _core
    got = _core.read_file(str(path), join=False)
    out = {"tick_hz": Fraction(*got["tick_hz"]), "layout": got["layout"], "complete": got["complete"],
           "lost": got["lost"], "meta": got["meta"], "id": got["id"], "parts": []}
    for p in got["parts"]:
        lines = {x["name"]: (int(x["initial"]), [int(e) for e in x["edges"]], x["step"], x["phase"])
                 for x in p["lines"]}
        analog = {a["name"]: (a["encoding"], [float(v) for v in a["values"]], Fraction(*a["rate_hz"]),
                              Fraction(*a["t0_ticks"])) for a in p["analog"]}
        out["parts"].append({"ticks": p["ticks"], "tick0": p["tick0"], "meta": p["meta"], "lines": lines,
                             "analog": analog})
    return out


def _merged(d: dict) -> dict:
    """py_read with each part's meta as the capture's and the part's together (as the Rust reader gives it)."""
    return {**d, "parts": [{**p, "meta": {**d["meta"], **p["meta"]}} for p in d["parts"]]}


def _changes(lines: dict) -> dict:
    """Each line's level before, changes and step (what both readers give alike)."""
    return {k: v[:3] for k, v in lines.items()}


def _f32(values) -> list[float]:
    return np.asarray(values, np.float32).astype(float).tolist()


# ---------------- the tests ----------------

@pytest.mark.parametrize("layout", ["timeline", "segments"])
def test_python_writer_follows_the_layout(tmp_path, layout):
    p = synthetic(tmp_path / "py.wireskein", layout)
    with rust_parts("none"):
        add_entries(p, 2)
    assert layout_problems(p) == []
    head = fileformat.read_header(p)
    assert head["complete"] is False and head["lost"][0]["after_part"] == 0
    assert [c["encoding"] for c in head["parts"][0]["channels"]] == [
        "bits", "events", "events", "bits", "any_high", "any_low", "change_latch", "analog", "analog-f32"]
    assert all(set(PART_META) & set(x["meta"]) for x in head["parts"]) and not set(PART_META) & set(head["meta"])
    assert [n for n in zipfile.ZipFile(p).namelist() if n.startswith("part/0/")][:2] == ["part/0/ch/0.bits",
                                                                                       "part/0/ch/1.events"]


def test_a_layout_problem_is_seen(tmp_path):
    """The check itself: a file that breaks the layout is caught."""
    p = synthetic(tmp_path / "a.wireskein")
    q = tmp_path / "b.wireskein"
    with zipfile.ZipFile(p) as src, zipfile.ZipFile(q, "w") as dst:
        for i in src.infolist():
            data = src.read(i)
            if i.filename == "capture.json":
                head = json.loads(data)
                head["complete"] = True
                del head["parts"][1]["tick0"]
                data = json.dumps(head).encode()
            dst.writestr(i, data)
        dst.writestr("view/state.json", b"{}")
    got = layout_problems(q)
    assert any("lost in a complete capture" in x for x in got) and any("tick0" in x for x in got)
    assert any("view/state.json" in x for x in got)


@core
@pytest.mark.parametrize("layout", ["timeline", "segments"])
def test_the_rust_reader_reads_what_python_writes(tmp_path, layout):
    p = synthetic(tmp_path / "py.wireskein", layout)
    with rust_parts("none"):
        add_entries(p, 2)
    a, b = _merged(py_read(p)), rust_read(p)
    assert {k: a[k] for k in a if k != "parts"} == {k: b[k] for k in b if k != "parts"}
    for pa, pb in zip(a["parts"], b["parts"], strict=True):
        assert (pa["ticks"], pa["tick0"], pa["meta"]) == (pb["ticks"], pb["tick0"], pb["meta"])
        # (a line kept at a coarser step: Rust's view gives its phase as the tick its changes are read at)
        assert _changes(pa["lines"]) == _changes(pb["lines"])
        assert pa["analog"].keys() == pb["analog"].keys()
        for name, (enc, values, rate, t0) in pa["analog"].items():
            assert pb["analog"][name][0] == enc and pb["analog"][name][2:] == (rate, t0)
            got = pb["analog"][name][1]
            assert (_f32(got) == _f32(values)) if enc == "analog-f32" else (got == values)


@pytest.mark.parametrize("writer", ["python", pytest.param("rust", marks=core)])
def test_one_part_saved_by_each_writer(tmp_path, writer):
    """`wireskein convert --part K` writes through fileio.save: Python's writer under WIRESKEIN_RUST=none, the Rust
    core's (wireskein-io) by default. Both follow the layout and read back as the part they came from."""
    src = synthetic(tmp_path / "src.wireskein")
    with rust_parts("none"):
        add_entries(src, 2)
    out = tmp_path / f"{writer}.wireskein"
    with rust_parts("none" if writer == "python" else None):
        got = run_cli("convert", src, out, "--part", "1")
    assert got[2] == 0, got
    assert (layout_problems(out)) == []
    a, b = py_read(src), py_read(out)
    assert b["parts"][0]["lines"] == a["parts"][1]["lines"]
    assert b["parts"][0]["analog"].keys() == a["parts"][1]["analog"].keys()
    assert b["parts"][0]["ticks"] == a["parts"][1]["ticks"] and b["tick_hz"] == TICK and b["id"] == a["id"]
    # the part's own facts in the part's meta, the capture's in the capture's
    assert set(PART_META) & set(b["parts"][0]["meta"]) and not set(PART_META) & set(b["meta"])
    h = fileformat.read_header(out)          # a key of no fixed place kept, in the one part's meta or the capture's
    assert {**h["meta"], **h["parts"][0]["meta"]}["boot_id"] == 77
    names = zipfile.ZipFile(out).namelist()
    assert "attach/setup.json" in names and "notes/0002.json" in names    # carried over as they are (§2.2)


def test_a_loss_after_the_last_part_is_stopped(tmp_path):
    """A loss after the last part (a stream's end dropped) is written stopped: true, whatever the source said: no part
    follows it (§3.4). One before another part keeps what the source said. (The Rust writer's: wireskein-io's
    tests/write.rs.)"""
    src = synthetic(tmp_path / "src.wireskein")
    cap = wc.read(src)
    cap.lost = [{"after_part": 0, "reason": "a", "stopped": False}, {"after_part": 1, "reason": "b", "stopped": False}]
    with rust_parts("none"):
        out = wc.write(tmp_path / "py.wireskein", cap)
    assert layout_problems(out) == []
    lost = fileformat.read_header(out)["lost"]
    assert [x["stopped"] for x in lost] == [False, True]


@pytest.mark.parametrize("writer", ["python", "rust"])
@pytest.mark.parametrize("ext", ["sr", "vcd"])
def test_a_failed_capture_stays_one_in_another_format(tmp_path, writer, ext):
    if writer == "rust" and RS is None:
        pytest.skip("no wireskein-rs")
    cap = wc.Capture(TICK, [wc.Part(None, [_part(0)[0]], {}, tick0=0)], "timeline",
                     [{"after_part": 0, "reason": "the probe dropped a segment", "stopped": True}], {})
    run = run_cli if writer == "python" else rs
    f = wc.write(tmp_path / "a.wireskein", cap)
    for src, dst in ((f, tmp_path / f"b.{ext}"), (tmp_path / f"b.{ext}", tmp_path / "c.wireskein")):
        out, err, code = run("convert", src, dst)
        assert code == 0, err
    head = fileformat.read_header(tmp_path / "c.wireskein")
    assert head["complete"] is False
    assert [(x["reason"], x["stopped"]) for x in head["lost"]] == [("the probe dropped a segment", True)]
    out, err, code = run("convert", f, tmp_path / "b.csv")
    assert code == 0 and "note: a CSV has no place to say that the capture lost data" in out


@pytest.mark.parametrize("writer", ["python", "rust"])
def test_what_cannot_be_written_leaves_the_file_that_was_there(tmp_path, writer):
    """A capture of two parts has no place in a .sr or a VCD: the older file of that name stays, nothing beside it."""
    if writer == "rust" and RS is None:
        pytest.skip("no wireskein-rs")
    f = synthetic(tmp_path / "a.wireskein")
    for name in ("b.sr", "b.vcd"):
        (tmp_path / name).write_bytes(b"older")
        _, _, code = (run_cli if writer == "python" else rs)("convert", f, tmp_path / name)
        assert code != 0 and (tmp_path / name).read_bytes() == b"older"
    assert sorted(x.name for x in tmp_path.iterdir()) == ["a.wireskein", "b.sr", "b.vcd"]


def test_an_entry_that_could_not_be_added_leaves_the_file_as_it_was(tmp_path):
    f = synthetic(tmp_path / "a.wireskein")
    was = f.read_bytes()
    with pytest.raises(OSError, match="full"), fileformat.appending(f) as z:
        z.writestr("attachments/big.txt", "x" * 100_000)
        raise OSError("the disk is full")
    assert f.read_bytes() == was
    with pytest.raises(OSError, match="full"), fileformat.whole_or_not(f) as at:
        at.write_bytes(b"half")
        raise OSError("the disk is full")
    assert f.read_bytes() == was and [x.name for x in tmp_path.iterdir()] == ["a.wireskein"]
    fileformat.attach(f, "n.txt", "one")
    fileformat.attach(f, "n.txt", "two", replace=True)
    assert fileformat.read_header(f)["parts"] and [x.name for x in tmp_path.iterdir()] == ["a.wireskein"]


@pytest.mark.parametrize("writer", ["python", "rust"])
def test_a_vcd_starts_an_analog_channel_at_its_first_sample_kept(tmp_path, writer):
    """Samples before the capture's start have no place in a VCD: the others stay where they were."""
    if writer == "rust" and RS is None:
        pytest.skip("no wireskein-rs")
    values = [k / 8 for k in range(50)]
    a = fileformat.analog_volts("F", values, Fraction(TICK) / 20, t0_ticks=Fraction(-50))
    f = wc.write(tmp_path / "a.wireskein", wc.Capture(TICK, [wc.Part(None, [_part(0)[0], a], {}, tick0=0)], "timeline"))
    out, err, code = (run_cli if writer == "python" else rs)("convert", f, tmp_path / "b.vcd")
    assert code == 0, err
    back = load(tmp_path / "b.vcd").analog[0]
    assert (back.t0_ticks, [float(v) for v in list(back.volts())[:2]]) == (10, [values[3], values[4]])


def test_a_parts_own_facts_given_with_the_capture_go_to_its_first_part(tmp_path):
    """start_ns and the like given in the capture's meta with parts go to the first part's meta (§3.3), as the Rust
    writer puts them; the other parts' meta, of any keys, is written as it is (the Rust writer's: in
    test_one_part_saved_by_each_writer)."""
    parts = [wc.Part(None, _part(k), {"boot_id": 5} if k else {}, tick0=(0, 1500)[k]) for k in range(2)]
    cap = wc.Capture(TICK, parts, "timeline", [], {"start_ns": 123, "trigger_tick": 9, "probe": {"model": "none"}})
    out = wc.write(tmp_path / "x.wireskein", cap)
    assert layout_problems(out) == []
    head = fileformat.read_header(out)
    assert head["parts"][0]["meta"] == {"start_ns": 123, "trigger_tick": 9}
    assert head["parts"][1]["meta"] == {"boot_id": 5}
    assert head["meta"] == {"probe": {"model": "none"}}


@pytest.mark.parametrize("writer", ["python", pytest.param("rust", marks=core),
                                    pytest.param("wireskein-rs", marks=rs_cli)])
def test_entries_added_by_each_writer(tmp_path, writer):
    """attach and note by Python's code, by the Rust core's (the default where it is built) and by wireskein-rs; the
    markers and annotations by Python's (and annotate --save by wireskein-rs). The capture itself is untouched."""
    p = synthetic(tmp_path / "f.wireskein")
    before = {n: zipfile.ZipFile(p).read(n) for n in zipfile.ZipFile(p).namelist()}
    if writer == "wireskein-rs":
        for args in (["attach", p, "setup.json", "--text", '{"rate": "1M"}'], ["attach", p, "d/readme.txt", "--text",
                     "hello"], ["note", p, "first"], ["note", p, '{"k": [1, 2.5]}', "--json", "--kind", "analysis"],
                     ["annotate", p, "--save"]):
            assert rs(*args)[2] == 0, args
        fileformat.add_markers(p, [{"t": 5, "label": "start", "part": 1}], by="test")
    else:
        with rust_parts("none" if writer == "python" else None):
            add_entries(p, 2)
    assert layout_problems(p) == []
    after = zipfile.ZipFile(p)
    assert all(after.read(n) == v for n, v in before.items())
    assert [n["content"] for n in fileformat.notes(p)] == ["first", {"k": [1, 2.5]}]
    assert fileformat.notes(p)[1]["kind"] == "analysis"
    assert fileformat.attachments(p)["d/readme.txt"] == b"hello"


@rs_cli
def test_rust_capture_with_a_loss(tmp_path):
    """wireskein-rs capture from the demo device (no hardware), its stream dropping a chunk: parts of a timeline, the
    loss recorded (§3.4), the layout kept; Python's reader reads the counter the device sends (line k is bit k of
    the sample's index), in every part at its tick0."""
    out = tmp_path / "demo.wireskein"
    got = rs("capture", "--source", "demo:?lines=8&drop=3&chunk=16k", "--channels", "A=D0,B=D5", "--rate", "1M",
             "--mode", "stream", "--duration", "100ms", "--on-loss", "continue", "-o", out)
    assert got[2] == 1 and "INCOMPLETE" in got[1], got           # kept what was taken; the capture failed
    assert layout_problems(out) == []
    head = fileformat.read_header(out)
    assert head["complete"] is False and head["layout"] == "timeline" and len(head["parts"]) >= 2
    assert all([c["acquisition"]["pin"] for c in part["channels"]] == [0, 5] for part in head["parts"])   # Dk: pin k
    gap = head["parts"][1]["tick0"] - head["parts"][0]["tick0"] - head["parts"][0]["ticks"]
    assert head["lost"][0]["after_part"] == 0 and head["lost"][0]["ticks"] == gap > 0
    cap = wc.read(out)
    first = cap.meta.get("counter_start", 0)
    for p in cap.parts:
        ticks = np.arange(p.ticks)
        for name, bit in (("A", 0), ("B", 5)):
            init, edges = p.channel(name).changes()
            level = (init + np.searchsorted(edges, ticks, side="right")) % 2
            assert (level == ((first + p.tick0 + ticks) >> bit) & 1).all(), (p.tick0, name)
    if HAS_CORE:
        a, b = _merged(py_read(out)), rust_read(out)
        assert [_changes(x["lines"]) for x in a["parts"]] == [_changes(x["lines"]) for x in b["parts"]]
        assert (a["lost"], a["complete"]) == (b["lost"], b["complete"])


@rs_cli
@pytest.mark.parametrize("layout", ["timeline", "segments"])
def test_wireskein_rs_reads_and_writes_what_python_writes(tmp_path, layout):
    """wireskein-rs info reads Python's file (the loss shown at the top, exit 0), and convert --part writes a file
    of the layout that Python's reader reads as the part it came from."""
    p = synthetic(tmp_path / "py.wireskein", layout)
    with rust_parts("none"):
        add_entries(p, 2)
    out, err, code = rs("info", p)
    assert code == 0 and out.splitlines()[1].startswith("INCOMPLETE: 1 loss"), (out, err)
    for k in (0, 1):
        q = tmp_path / f"rs{k}.wireskein"
        assert rs("convert", p, q, "--part", k)[2] == 0
        assert (layout_problems(q)) == []
        assert py_read(q)["parts"][0]["lines"] == py_read(p)["parts"][k]["lines"]
    assert rs("convert", p, tmp_path / "all.wireskein")[2] == 1      # several parts: --part names one



def _level(lines: dict, name: str, t: int) -> int:
    """A logic line's level at tick t (py_read's lines; a line at one tick)."""
    init, edges, step, _ = lines[name]
    assert step == 1
    return (init + int(np.searchsorted(edges, t, side="right"))) % 2


@pytest.mark.parametrize("window", [None, (200, 700)])
@pytest.mark.parametrize("writer", ["python", pytest.param("rust", marks=core),
                                    pytest.param("wireskein-rs", marks=rs_cli)])
def test_convert_part_keeps_markers_of_its_part(tmp_path, writer, window):
    """convert --part K (and --from / --to) carries the markers and annotation rows of what it writes, at its ticks
    (§5.4): those of other parts and outside the window left out, the rest of part 0 and pointing at the same samples
    as in the source; a span cut to the window, an item across its edge left out; attach/alignment.json's offsets at
    the new tick 0; notes and other attachments as they were."""
    src = synthetic(tmp_path / "src.wireskein")
    with rust_parts("none"):
        add_entries(src, 2)
        fileformat.add_markers(src, [{"t": 333, "label": "mid", "part": 1},
                                     {"t": 651, "label": "late", "part": 1},
                                     {"t": 150, "end": 250, "label": "edge", "part": 1},
                                     {"t": 900, "label": "out", "part": 1}], by="more")
        wc.write_annotations(src, {"format": "wireskein-annotations/1", "source": "test", "rows": [
            {"name": "r", "near": "A", "part": 1, "items": [
                {"s": 1, "e": 2, "text": "x"}, {"s": 301, "e": 317, "text": "in"},
                {"s": 690, "e": 710, "text": "across"}, {"s": 455, "text": "point"}]},
            {"name": "other", "near": None, "part": 0, "items": [{"s": 3, "text": "p0"}]}]})
        fileformat.attach(src, "alignment.json", {"format": "wireskein-alignment/1", "channels": {
            "V": {"offset_ticks": 1.5, "scale": 1.25, "reference": "A", "via": "V"}},
            "files": {"x.wireskein": {"capture_id": "x", "offset_ticks": 7, "scale": 2}}})
    out = tmp_path / "one.wireskein"
    cut = ["--from", f"{float(window[0] / TICK):.9f}", "--to", f"{float(window[1] / TICK):.9f}"] if window else []
    if writer == "wireskein-rs":
        got = rs("convert", src, out, "--part", "1", *cut)
    else:
        with rust_parts("none" if writer == "python" else None):
            got = run_cli("convert", src, out, "--part", "1", *cut)
    assert got[2] == 0, got
    assert layout_problems(out) == []
    s0, s1 = window or (0, py_read(src)["parts"][1]["ticks"])
    a, b = py_read(src)["parts"][1]["lines"], py_read(out)["parts"][0]["lines"]
    assert py_read(out)["parts"][0]["ticks"] == s1 - s0

    marks = {m["label"]: m for m in fileformat.markers(out)}         # read without error
    before = {m["label"]: m for m in fileformat.markers(src) if m.get("part", 0) == 1}
    assert set(marks) == ({"start", "mid", "late", "edge", "out"} if window is None else {"mid", "late", "edge"})
    for label, m in marks.items():
        assert m.get("part", 0) == 0
        t0 = max(before[label]["t"], s0)
        assert m["t"] == t0 - s0
        for name in ("A", "E"):                         # the same samples as in the source
            assert _level(b, name, m["t"]) == _level(a, name, t0), (label, name)
    assert marks["edge"]["end"] == 250 - s0                         # a span cut to the window
    assert marks["mid"]["t"] != before["mid"]["t"] or window is None

    doc = wc.annotations(out)
    assert [r["name"] for r in doc["rows"]] == ["r"] and doc["rows"][0].get("part", 0) == 0
    items = {it["text"]: it for it in doc["rows"][0]["items"]}
    assert set(items) == ({"x", "in", "across", "point"} if window is None else {"in", "point"})
    src_items = {it["text"]: it for it in wc.annotations(src)["rows"][0]["items"]}
    for text, it in items.items():
        for k in ("s", "e"):
            if k in it:
                assert it[k] == src_items[text][k] - s0
                assert _level(b, "A", it[k]) == _level(a, "A", src_items[text][k]), (text, k)

    al = json.loads(fileformat.attachments(out)["alignment.json"])
    assert al["channels"]["V"]["offset_ticks"] == pytest.approx(1.5 + 0.25 * s0)
    assert al["files"]["x.wireskein"]["offset_ticks"] == 7 + 2 * s0
    assert [n["content"] for n in fileformat.notes(out)] == ["first", {"k": [1, 2.5]}]
    assert fileformat.attachments(out)["d/readme.txt"] == b"hello"


@pytest.mark.parametrize("writer", ["python", pytest.param("rust", marks=core),
                                    pytest.param("wireskein-rs", marks=rs_cli)])
def test_convert_pins_leaves_near_of_a_line_not_written(tmp_path, writer):
    """convert --pins: a row placed under a line not written has no `near` (null, §5.3), the rest as it was."""
    src = tmp_path / "src.wireskein"
    wc.write(src, wc.Capture(TICK, [wc.Part(None, _part(0), {})], "timeline", [], {}))
    wc.write_annotations(src, {"format": "wireskein-annotations/1", "rows": [
        {"name": "a", "near": "A", "items": [{"s": 4, "text": "x"}]},
        {"name": "e", "near": "E", "items": [{"s": 5, "text": "y"}]}]})
    out = tmp_path / "pins.wireskein"
    if writer == "wireskein-rs":
        got = rs("convert", src, out, "--pins", "E")
    else:
        with rust_parts("none" if writer == "python" else None):
            got = run_cli("convert", src, out, "--pins", "E")
    assert got[2] == 0, got
    assert layout_problems(out) == []
    assert [(r["name"], r.get("near"), r["items"]) for r in wc.annotations(out)["rows"]] == [
        ("a", None, [{"s": 4, "text": "x"}]), ("e", "E", [{"s": 5, "text": "y"}])]


@pytest.mark.parametrize("io_part", ["none", pytest.param(None, marks=core)])
def test_a_part_the_file_does_not_have(tmp_path, io_part):
    """--part K past the file's parts: said as wireskein-rs says it (exit 1), not a traceback; never another part. One
    below 0 is no part of any file: the option is refused by both (exit 2)."""
    src = synthetic(tmp_path / "src.wireskein")
    with rust_parts(io_part):
        past, below = (run_cli("convert", src, tmp_path / "o.wireskein", "--part", k) for k in ("2", "-1"))
    said = [("wireskein", past, below)]
    if RS is not None:
        said.append(("wireskein-rs", *(rs("convert", src, tmp_path / "o.wireskein", "--part", k) for k in ("2", "-1"))))
    for name, past, below in said:
        assert past[1:] == (f"{name} convert: {src}: no part 2 (its parts: 0 to 1)\n", 1)
        assert below[2] == 2 and below[1].endswith(
            f"{name} convert: error: argument --part: the parts are numbered from 0\n"), below
    assert not (tmp_path / "o.wireskein").exists()


def test_a_viewers_mask_read_as_the_viewer_reads_it(tmp_path):
    """view/mask.json (§5.11): read as wireskein-view's `mask::MaskFile::from_value` reads it (the same entry as its
    tests/mask_file.rs `what_does_not_read_is_left_out`): what does not read left out; carried as it is into a part or
    a range written out (a sweep's, not ticks)."""
    p = synthetic(tmp_path / "m.wireskein")
    assert fileformat.view_mask(p) is None
    entry = {"format": "wireskein-view-mask/1", "mask": {
        "line": "Q", "band": False, "y_tol": -1, "x_tol": "2 us",
        "kept": {"line": "Q", "span": 200, "lo": [0, 1], "hi": [1]},
        "polygons": [[[0.1, 0], [0.2, 0], [0.2, 1]], [[0.1, 0], [0.2, 0]], [[0.1, 0], [1.5, 0], [0.2, 1]], "x",
                     [[0.5, 0], [0.6, 0], [0.6, 1], [0.5, 1]]]}}
    fileformat.put(p, fileformat.VIEW_MASK, entry)
    m = fileformat.view_mask(p)
    assert m == {"line": "Q", "band": False, "y_tol": None, "x_tol": None, "kept": None,
                 "polygons": [[[0.1, 0.0], [0.2, 0.0], [0.2, 1.0]],
                              [[0.5, 0.0], [0.6, 0.0], [0.6, 1.0], [0.5, 1.0]]]}
    # a band kept that reads, the reaches; another format or not an object: none
    good = {"format": "wireskein-view-mask/1", "mask": {"y_tol": 0.1, "x_tol": 2e-6,
                                                        "kept": {"line": "Q", "span": 200, "lo": [0, 1], "hi": [1, 2]}}}
    m = fileformat.view_mask_of(json.dumps(good).encode())
    assert (m["band"], m["y_tol"], m["x_tol"], m["line"], m["polygons"]) == (True, 0.1, 2e-6, None, [])
    assert m["kept"] == {"line": "Q", "span": 200.0, "lo": [0.0, 1.0], "hi": [1.0, 2.0]}
    assert fileformat.view_mask_of(b'{"format": "wireskein-view-mask/2", "mask": {}}') is None
    assert fileformat.view_mask_of(b'{"format": "wireskein-view-mask/1", "mask": []}') is None
    assert fileformat.view_mask_of(b"not json") is None
    # a range cut: the entry as it was
    text = json.dumps(entry).encode()
    assert fileformat.cut_extras({fileformat.VIEW_MASK: text}, 0, 10, 40)[fileformat.VIEW_MASK] == text
