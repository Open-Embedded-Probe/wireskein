"""WireSkein's parts in Rust (bench/notes/2026-11-24-rust-plan.ja.md §28, §51): the module wireskein._core, built
into the wheel from crates/wireskein-py, used in place of the Python implementation of a part. Every part is Rust's
by default; the Python implementations stay, chosen by name, to compare the two and as a way out.

    WIRESKEIN_RUST=io,verify     (comma-separated: only these parts Rust's; "all" for every part; "none" for none,
                                  the Python package as it was - nothing imports wireskein._core)
    unset or empty               every part Rust's, unless WIRESKEIN_ENGINE=python (then none, as "none"); where
                                  wireskein._core was not built (the sources run without `uv sync`) none, said once

The parts:
    engine   the engine (the claims): the same as WIRESKEIN_ENGINE=rust (wireskein._engines), which stays
    io       a capture file read into the changes view: a WireSkein file's parts (wireskein._engine.fileio.load /
             load_parts, so load_runs, decode, verify, annotate ... read through it; the header, its meta and the
             attachments still read by Python, so the views are the same objects), a .sr (srio.read_sr: the
             session's extra and the entries carried with it read by Python) and a VCD (vcdio.read_vcd)
    write    a capture written: fileio.save (a WireSkein file), srio.write_sr, vcdio.write_vcd (so decode's and
             wireskein.capture's saving, `wireskein convert` ...) by wireskein-io's writers, the readers' pair
    verify   wireskein.verify.verify: the whole report from wireskein-verify (its checks read with the Rust engine);
             mark=True writes the markers with Python's code unless `mark` is on too; with definitions directories (protocols
             declared in them) or the engine's extra protocol tables (staged.PROTOCOL_TABLES) verify stays Python's
    analyze  wireskein.decode.analyze_file (and so `wireskein analyze`): the document from wireskein-analysis (the
             Rust engine, the Rust upper stage, the report beside each claim, a long part read in pieces, its items
             written out; pins, analog channels read as logic at a threshold, a marker segment, select, depth,
             alternatives - the Rust core keeps no runner-up; device patterns, and the device packs of definitions
             directories, as hints' devices and device_dirs); a definitions directory declaring protocols
             (protocols/*.toml) and the engine's extra protocol tables stay Python's
    decode   wireskein.decode.decode_file (and so `wireskein decode`): the document from wireskein-analysis, every bus
             read by the Rust engine (RVSWD / SWIO and buses sharing lines too, which Python reads with its own
             engine), a long part in pieces, the items written out, the spec's device patterns and the definitions
             directories' device packs; declared protocols and the engine's extra protocol tables stay Python's
    split    the sources a long capture is read from a block at a time (wireskein.split.FileSource for a WireSkein
             file's part, SrSource for a .sr: decode's and survey's Python ways) by wireskein-io's stream
    mark     verify(mark=True) (`wireskein verify --mark`): the markers written into each capture file by
             wireskein-verify
    states   wireskein.states.of_line (so of_capture, of_file, of_sections, `wireskein states`): wireskein-analysis
    survey   wireskein.survey.survey_file (`wireskein survey`): wireskein-analysis, a WireSkein file of one part read a
             block at a time from the file, anything else read whole; a plan of no split stays Python's
    annotate wireskein.annotate.build_file (`wireskein annotate`): each part decoded by the Rust core (as analyze
             with the Rust engine), its rows made in Rust (`wireskein annotate --threshold` too), device patterns and
             the definitions directories' device packs too; another step before decoding, declared protocols and the
             engine's extra protocol tables stay Python's
    align    wireskein.align.find and between (`wireskein align`): the offset and scale of an analog channel, or of
             another capture, from the edges of one signal on both, by wireskein-analysis's align
    segments `wireskein segments`: the marker segment tree (markers.find and describe) by wireskein-analysis, the
             claims the Rust core's (Python reads them with its own engine), device patterns and the definitions
             directories' device packs and marker dialects too; declared protocols and the engine's extra protocol
             tables stay Python's
    note     wireskein._fileformat.note (`wireskein note`, a capture's --note): the entry appended to the capture's
             log by wireskein-io, its time the local time with its offset from UTC
    attach   wireskein._fileformat.attach (`wireskein attach`, an alignment saved, ...): the file stored as
             attach/NAME by wireskein-io (the data encoded by Python as before)
    capture  the oep source (wireskein.sources.oep, so `wireskein capture --source oep:...`): the probe opened, its
             lease taken (the session a killed run left ended first) and the capture run and put together by
             wireskein-oep (USB vendor bulk with many IN transfers queued, HID, its CDC port, TCP, DNS-SD, or a
             serial port with its link raised by port_speed and its record as oep-client-python keeps it; logic and
             analog lines, a line named by its label S.N or S@P, a capture group) in place of oep-client-python's
             acquire; a broker, tcp://HOST without a port, a bare usb, and HID and CDC off Linux stay
             oep-client-python's; the probe is
             reached through the driver of the source's kind (wireskein-sources: `oep:` the OEP driver, `demo:` the
             demo device, which has no Python implementation and is Rust's whether or not this is set)

A part switched on whose Rust cannot do what was asked falls back to Python without a word (the result is the same
kind); a part named in WIRESKEIN_RUST without wireskein._core built is an error."""
from __future__ import annotations

import json
import os
from fractions import Fraction
from pathlib import Path

from .given import no_part

RUST_ENV = "WIRESKEIN_RUST"
PARTS = ("engine", "io", "write", "verify", "analyze", "decode", "split", "mark", "states", "survey", "annotate",
         "align", "segments", "note", "attach", "capture")


def parts() -> frozenset:
    """The parts that are Rust's: those WIRESKEIN_RUST names, or every part when it is unset or empty (none under
    WIRESKEIN_ENGINE=python, or where wireskein._core was not built)."""
    v = os.environ.get(RUST_ENV, "").strip().lower()
    if not v:
        if os.environ.get("WIRESKEIN_ENGINE", "").strip().lower() == "python" or not built():
            return frozenset()
        return frozenset(PARTS)
    names = {x.strip() for x in v.split(",") if x.strip()}
    if names == {"none"}:
        return frozenset()
    if "all" in names:
        names = (names - {"all"}) | set(PARTS)
    bad = sorted(names - set(PARTS))
    if bad:
        raise ValueError(f"{RUST_ENV}={v!r}: {', '.join(bad)}: parts are {', '.join(PARTS)} (or all, or none)")
    return frozenset(names)


def named() -> bool:
    """Whether WIRESKEIN_RUST names the parts (rather than the default)."""
    return bool(os.environ.get(RUST_ENV, "").strip())


def on(part: str) -> bool:
    """Whether `part` is Rust's (WIRESKEIN_RUST, or the default: every part)."""
    return part in parts()


_built: bool | None = None


def built() -> bool:
    """Whether wireskein._core is there (built into the wheel; in a source tree, by `uv sync`). Where it is not, the
    default is Python's for every part, said once on stderr."""
    global _built
    if _built is None:
        import importlib.util
        _built = importlib.util.find_spec("wireskein._core") is not None
        if not _built:
            import sys
            print("wireskein: the Rust core (wireskein._core) is not built here (uv sync builds it): every part is "
                  "Python's", file=sys.stderr)
    return _built


class NoCore(RuntimeError):
    """The Rust core was asked for and is not there."""


def core():
    """The module wireskein._core (an error that says how to get it when it is not built)."""
    try:
        from . import _core
    except ImportError as e:
        raise NoCore(f"{RUST_ENV}={os.environ.get(RUST_ENV, '')} needs the Rust core (wireskein._core), built "
                     f"into the wheel (from a source tree: uv sync, or pip install .): {e}") from None
    return _core


# ---------------- io ----------------

def _decoded(head: dict, got: dict) -> list:
    """The decoded channels of one part (as fileio.decode gives them, in the header's order) from what the Rust reader
    read of it; each channel's acquisition from the header."""
    import numpy as np
    from ._engine.model import AnalogTrace, Channel, EventTrace
    lines = {x["name"]: x for x in got["lines"]}
    events = {x["name"]: x for x in got["events"]}
    analog = {x["name"]: x for x in got["analog"]}
    out = []
    for c in head["channels"]:
        name, enc, acq = c["name"], c.get("encoding"), dict(c.get("acquisition", {}))
        if enc in ("analog", "analog-f32"):
            a = analog[name]
            dtype = np.float32 if enc == "analog-f32" else {8: np.uint8, 16: "<u2", 32: "<u4"}[c.get("width", 16)]
            out.append(AnalogTrace(name, np.asarray(a["values"]).astype(dtype), Fraction(*c["rate_hz"]),
                                   Fraction(*c["t0_ticks"]), enc, c.get("width", 16), c.get("value_bits"),
                                   c.get("zero"), c.get("scale_nv"), c.get("unit", "V"), acq))
        elif name in events and (enc == "change_latch" or (enc == "events" and c["step"] != 1)):
            e = events[name]
            if enc == "change_latch":
                acq = {**acq, "reduction": enc}
            out.append(EventTrace(name, e["step"], e["phase"], e["n"], e["start_level"], e["quanta"], e["levels"],
                                  e["counts"], acq))
        elif enc in ("bits", "events", "any_high", "any_low") and name in lines:
            x = lines[name]
            if enc in ("any_high", "any_low"):
                acq = {**acq, "reduction": enc}
            out.append(Channel(name, int(x["initial"]), x["edges"], x["step"], x["phase"], acq))
    return out


def load(path, part: int | None = None):
    """fileio.load through the Rust reader: one part of a WireSkein file (a capture of several needs `part`)."""
    from . import _fileformat as fileformat
    from ._engine import fileio
    raw = fileformat.read_header(path)
    n = len(raw["parts"])
    if part is None:
        if n > 1:
            raise ValueError(f"{path}: {n} parts ({raw.get('layout')}): read one with part=, or all with read_parts()")
        part = 0
    if not 0 <= part < n:
        raise ValueError(f"{path}: {no_part(part, n)}")
    head = fileformat.part_view(raw, part)
    got = core().read_file(str(path), part=part)
    return fileio.view(head, _decoded(head, got["parts"][0]), path)


def load_parts(path) -> list:
    """fileio.load_parts through the Rust reader: every part of a WireSkein file, in order."""
    from . import _fileformat as fileformat
    from ._engine import fileio
    raw = fileformat.read_header(path)
    got = core().read_file(str(path), join=False)
    ex = fileformat.extras(path)
    out = []
    for k, p in enumerate(got["parts"]):
        head = fileformat.part_view(raw, k)
        out.append(fileio.view(head, _decoded(head, p), path, ex))
    return out


# ---------------- verify ----------------

def verifies() -> bool:
    """Whether verify is Rust's: switched on, and no definitions directory (protocols declared in one are checked by
    Python's verify only)."""
    if not on("verify"):
        return False
    from . import plugins
    from ._engine import staged
    return not plugins.definitions() and not staged.PROTOCOL_TABLES


RUST_LEAVES = "not read on the wire by the Rust verify yet"


def left_to_python(rep: dict) -> bool:
    """Whether the Rust report left a check unchecked that Python's verify reads (a protocol declared in WireSkein
    itself, read on the wire by the Python engine's declared readers): then the whole report is Python's."""
    return any(r.get("status") == "unchecked" and RUST_LEAVES in (r.get("reason") or "")
               for r in rep.get("results", []))


def verify(run_dir, step=None) -> dict:
    """The report of a recorded run from wireskein-verify (as wireskein.verify.verify gives it, its log kept). step:
    step(done, total) as wireskein-verify's verify_with calls it (each expected section judged); a false answer stops
    it (wireskein.verify.Cancelled), an exception it raises comes through as it is."""
    if step is None:
        return json.loads(core().verify(str(run_dir)))
    try:
        return json.loads(core().verify(str(run_dir), step))
    except ValueError as e:
        if str(e) == "cancelled":                       # wireskein_verify::report::CANCELLED
            from .verify import Cancelled
            raise Cancelled("cancelled") from None
        raise


# ---------------- analyze ----------------

def _device_dirs() -> list[str] | None:
    """The device packs' directories of the definitions directories (each one's devices/, as _upper._device_packs
    reads them), for the Rust core's hints (device_dirs); None when a definitions directory declares protocols
    (protocols/*.toml: read by Python's engine only) or the engine has extra protocol tables (staged.PROTOCOL_TABLES)."""
    from . import plugins
    from ._engine import staged
    ds = plugins.definitions()
    if staged.PROTOCOL_TABLES or any(next((d / "protocols").glob("*.toml"), None) for d in ds):
        return None
    return [str(d / "devices") for d in ds if (d / "devices").is_dir()]


def _hints(hints: dict | None, dirs: list[str]) -> dict | None:
    """The hints as the Rust core takes them: the definitions directories' device packs as device_dirs."""
    return {**(hints or {}), "device_dirs": dirs} if dirs and (hints is None or isinstance(hints, dict)) else hints

def _split_spec(split) -> str | None | bool:
    """A split option as the Rust document takes it ("key=value,...", "off", None: the defaults), False when it cannot."""
    if split is None or split is True:
        return None
    if split is False or split == "off":
        return "off"
    if isinstance(split, str):
        return split
    if isinstance(split, dict):
        return ",".join(f"{k}={';'.join(map(str, v)) if isinstance(v, (list, tuple)) else v}"
                        for k, v in split.items())
    return False


def analyzes(path, hints, mode, select, alternatives, depth, window_s, segment, markers_hint, events, thresholds,
             split, pins, items) -> bool:
    """Whether analyze_file with these options is Rust's: switched on, and nothing asked that the Rust document does
    not have."""
    if not on("analyze"):
        return False
    return (mode in ("final", "all", "select") and depth in ("transport", "frames", "protocol", "device")
            and _split_spec(split) is not False and Path(path).is_file() and _device_dirs() is not None)


def _dialects() -> str:
    """The marker dialects (markers.load_dialects: WireSkein's and the definitions directories') as JSON."""
    from ._engine import markers
    return json.dumps({name: {k: ([{x: y for x, y in m.items() if x != "_re"} for m in v] if k == "marker" else v)
                              for k, v in d.items()} for name, d in markers.load_dialects().items()}, default=str)


def analyze_file(path, hints: dict | None, mode: str, window_s, part, split, pins=None, thresholds=None,
                 items=None, segment=None, markers_hint=None, events=False, select=None, alternatives=False,
                 depth="protocol") -> dict:
    """The analysis document from wireskein-analysis (as decode.analyze_file gives it, with analysis_seconds; select
    makes the mode "select", alternatives adds nothing: the Rust core keeps no runner-up)."""
    import time
    from . import __version__
    t0 = time.perf_counter()
    doc = json.loads(core().analyze_file(
        str(path), json.dumps(_hints(hints, _device_dirs() or [])), part, mode, tuple(map(float, window_s)) if window_s else None,
        _split_spec(split), list(pins) if pins else None, _thresholds_json(thresholds),
        None if items is None else str(items), None if items is None else str(items), segment,
        None if markers_hint is None else json.dumps(markers_hint), _dialects() if segment else None, bool(events),
        list(select) if select else None, depth, bool(alternatives)))
    doc["wireskein"] = __version__
    doc["hints"] = hints                        # as given (not the definitions directories' device_dirs)
    doc["analysis_seconds"] = round(time.perf_counter() - t0, 3)
    return doc


# ---------------- decode ----------------

def decodes(path, spec, split) -> bool:
    """Whether decode_file with this spec is Rust's: switched on, a file, a split it can take, nothing the Rust core
    does not read (a definitions directory's declared protocols, the engine's extra protocol tables: _device_dirs)."""
    if not on("decode"):
        return False
    return (Path(path).is_file() and isinstance(spec, dict) and _split_spec(split) is not False
            and _device_dirs() is not None)


def decode_file(path, spec: dict, split, pins, items) -> dict:
    """The decode document from wireskein-analysis (as decode.decode_file gives it): every bus read by the Rust core,
    RVSWD / SWIO and buses sharing lines too."""
    from . import __version__
    from ._engine.export import dumps
    dirs = _device_dirs() or []
    doc = json.loads(core().decode_file(str(path), dumps({**spec, "device_dirs": dirs} if dirs else spec),
                                        _split_spec(split), list(pins) if pins else None,
                                        None if items is None else str(items),
                                        None if items is None else str(items)))
    doc["wireskein"] = __version__
    return doc


# ---------------- split: the sources read a block at a time ----------------

def _source(make, first, rate: float, meta: dict):
    """A wireskein.split.Source over wireskein._core's Blocks (`first`; made again by `make` for each read after)."""
    from . import split

    class RustSource(split.Source):
        def __init__(self):
            self._first = first
            self.names, self.n = list(self._first.names), int(self._first.n)
            self.initial = {k: int(v) for k, v in zip(self.names, self._first.initial)}
            self.rate, self.meta = rate, meta

        def blocks(self):
            got, self._first = (self._first or make()), None
            for t1, es in got:
                yield int(t1), dict(zip(self.names, es))

    return RustSource()


def file_source(path, part: int = 0, pins=None):
    """split.FileSource through wireskein-io's stream (each bits line decompressed by a thread of its own, a block at a
    time); ValueError where a line is not bits / events at one tick a sample, as FileSource's."""
    from . import _fileformat as ff
    from ._engine import fileio
    head = ff.part_view(ff.read_header(path), part)
    pins = list(pins) if pins else None
    make = lambda: core().file_blocks(str(path), part, pins)       # noqa: E731
    first = make()
    if first is None:
        raise ValueError("a line of its own step: read whole")
    return _source(make, first, float(ff.tick_hz(head)), fileio.view(head, [], path).meta)


def sr_source(path, pins=None):
    """split.SrSource through wireskein-io's stream; ValueError for analog channels or lines of their own step, and
    for pins the session does not have, as SrSource's."""
    pins = list(pins) if pins else None
    make = lambda: core().sr_blocks(str(path), pins)               # noqa: E731
    first = make()
    if first is None:
        raise ValueError("analog channels or lines of their own step: read whole")
    return _source(make, first, float(first.rate), {"file": str(path)})


# ---------------- mark ----------------

def mark(run_dir, rep: dict) -> None:
    """verify's markers written into each capture file by wireskein-verify (as verify._mark writes them)."""
    core().mark(str(run_dir), json.dumps(rep, default=str))


# ---------------- io: a .sr and a VCD ----------------

def read_sr(path):
    """srio.read_sr through the Rust reader: the logic lines (each at its own step), the analog channels; what the
    session's extra (wireskein/sr-extra.json) says of the capture and the entries carried with it read here, as
    read_sr gives them in meta."""
    import zipfile
    import numpy as np
    from ._engine.model import AnalogTrace, Capture, Channel
    from ._engine.srio import EXTRA
    got = core().read_file(str(path))
    with zipfile.ZipFile(path) as z:
        names = z.namelist()
        extra = json.loads(z.read(EXTRA)) if EXTRA in names else {}
        if extra.get("format") != "wireskein-sr-extra/1":
            extra = {}
        listed = set(extra.get("extras", []))
        carried = {n: z.read(n) for n in names if n.startswith(("attach/", "notes/")) or n in listed}
    p = got["parts"][0]
    meta = {"sr_file": str(path), "unitsize": got["meta"]["unitsize"]}
    rate = float(Fraction(*got["tick_hz"]))
    if extra.get("tick_hz"):
        meta["tick_hz"] = Fraction(*extra["tick_hz"])
        rate = float(meta["tick_hz"])
    meta.update(extra.get("meta", {}))
    if extra.get("id"):
        meta["capture_id"] = extra["id"]
    if carried:
        meta["extras"] = carried
    channels = [Channel(x["name"], int(x["initial"]), x["edges"], int(x["step"]), int(x["phase"]), x["acquisition"])
                for x in p["lines"]]
    analog = []
    for a in p["analog"]:
        rate_hz, t0 = Fraction(*a["rate_hz"]), Fraction(*a["t0_ticks"])
        if a["encoding"] == "analog":                       # written by write_sr: the raw values come back
            dt = {8: np.uint8, 16: "<u2", 32: "<u4"}[a["width"]]
            analog.append(AnalogTrace(a["name"], a["values"].astype(dt), rate_hz, t0, "analog", a["width"],
                                      a["value_bits"], a["zero"], a["scale_nv"], a["unit"], a["acquisition"]))
        elif a["name"] in extra.get("analog", {}):          # analog-f32 written by write_sr: its own rate
            analog.append(AnalogTrace(a["name"], a["values"].astype(np.float32), rate_hz, t0, "analog-f32",
                                      unit=a["unit"], acquisition=a["acquisition"]))
        else:
            analog.append(AnalogTrace(a["name"], a["values"].astype(np.float32), rate_hz, Fraction(0), "analog-f32"))
    return Capture(rate, int(p["ticks"]), channels, meta=meta, analog=analog)


def read_vcd(path):
    """vcdio.read_vcd through the Rust reader."""
    import numpy as np
    from ._engine.model import AnalogTrace, Capture, Channel
    got = core().read_file(str(path))
    p = got["parts"][0]
    tick = Fraction(*got["tick_hz"])
    own = dict(got["meta"])
    late = {k: own.pop(k) for k in ("vcd_x_or_z", "vcd_not_read") if k in own}
    meta = {"vcd_file": str(path), "tick_hz": tick, **own}
    if got["id"]:
        meta["capture_id"] = got["id"]
    meta.update(late)
    channels = [Channel(x["name"], int(x["initial"]), x["edges"], int(x["step"]), int(x["phase"]), x["acquisition"])
                for x in p["lines"]]
    analog = [AnalogTrace(a["name"], a["values"] if a["unit"] == "raw" else a["values"].astype(np.float32),
                          Fraction(*a["rate_hz"]), Fraction(*a["t0_ticks"]), "analog-f32", unit=a["unit"],
                          acquisition=a["acquisition"]) for a in p["analog"]]
    return Capture(float(tick), int(p["ticks"]), channels, meta=meta, analog=analog)


def read_wave(path, part: int | None = None):
    """A channel as an oscilloscope or Logic 2 saves it (.isf, .trc, .bin; wireskein-io's `waves`): one stretch."""
    all = wave_parts(path)
    if part is None and len(all) > 1:
        raise ValueError(f"{path}: {len(all)} parts ({all[0].meta['layout']}): name one (--part K, part=K, from 0)")
    if not 0 <= (part or 0) < len(all):
        raise ValueError(f"{path}: {no_part(part, len(all))}")
    return all[part or 0]


def wave_parts(path) -> list:
    """Each stretch of time of such a file (an oscilloscope's segments, one a trigger)."""
    got = core().read_file(str(path))
    return [_wave_part(path, got, p) for p in got["parts"]]


def _wave_part(path, got: dict, p: dict):
    import numpy as np
    from ._engine.model import AnalogTrace, Capture, Channel
    n, tick = len(got["parts"]), Fraction(*got["tick_hz"])
    channels = [Channel(x["name"], int(x["initial"]), x["edges"], int(x["step"]), int(x["phase"]), x["acquisition"])
                for x in p["lines"]]
    analog = [AnalogTrace(a["name"], a["values"].astype(np.float32), Fraction(*a["rate_hz"]), Fraction(*a["t0_ticks"]),
                          "analog-f32", unit=a["unit"], acquisition=a["acquisition"]) for a in p["analog"]]
    meta = {f"{got['kind']}_file": str(path), "tick_hz": tick, **got["meta"]}
    if n > 1:
        meta |= {"part": p["part"], "n_parts": n, "layout": got["layout"], "tick0": p["tick0"]}
    return Capture(float(tick), int(p["ticks"]), channels, meta=meta, analog=analog)


# ---------------- write ----------------

def write(path, cap, meta: dict, form: str):
    """fileio.save (form "wireskein"), srio.write_sr ("sr"), vcdio.write_vcd ("vcd") through wireskein-io's writers:
    the same file as Python's for its readers. meta: the capture file's metadata (as the writer is given it)."""
    import numpy as np
    from . import _fileformat as fileformat
    tick = cap.meta.get("tick_hz", cap.rate)
    tick = fileformat._fraction(tick) if form == "wireskein" else Fraction(tick).limit_denominator(10**9)
    meta = dict(meta)
    meta.pop("capture_id", None)
    if form == "wireskein":
        for k in ("complete", "lost", "layout", "part", "n_parts"):
            meta.pop(k, None)
        kept = {t.name for t in cap.events}             # their Channel view is not written; the events are
        lines = [c for c in cap.channels if c.name not in kept]
        events, analog = list(cap.events), list(cap.analog)
    else:
        lines, events, analog = list(cap.channels), [], list(cap.analog)
    info = {"tick_hz": [tick.numerator, tick.denominator], "ticks": int(cap.n_samples),
            "id": cap.meta.get("capture_id"), "lost": (cap.meta.get("lost") or []) if form == "wireskein" else [],
            "meta": meta,
            # a .sr's or a VCD's extra keeps a reduced line's acquisition whole (its reduction named in it)
            "lines": [{"step": int(c.step), "phase": int(c.phase),
                       "reduction": c.acquisition.get("reduction") if form == "wireskein" else None,
                       "acquisition": {k: v for k, v in c.acquisition.items()
                                       if k != "reduction" or form != "wireskein"}} for c in lines],
            "events": [{"step": int(t.step), "phase": int(t.phase), "n": int(t.n), "start_level": int(t.start_level),
                        "reduction": t.acquisition.get("reduction"),
                        "acquisition": {k: v for k, v in t.acquisition.items() if k != "reduction"}} for t in events],
            "analog": [{"encoding": a.encoding, "rate_hz": [a.rate_hz.numerator, a.rate_hz.denominator],
                        "t0_ticks": [a.t0_ticks.numerator, a.t0_ticks.denominator], "width": a.width,
                        "value_bits": a.value_bits, "zero": a.zero, "scale_nv": a.scale_nv, "unit": a.unit,
                        "acquisition": a.acquisition} for a in analog]}
    extras = [(k, bytes(v)) for k, v in cap.meta.get("extras", {}).items()] if form != "vcd" else []
    i64 = lambda x: np.ascontiguousarray(x, np.int64)               # noqa: E731
    u8 = lambda x: np.ascontiguousarray(x, np.uint8)                # noqa: E731
    core().write_file(str(path), json.dumps(info, default=str),
                      [(c.name, int(c.initial), i64(c.edges)) for c in lines],
                      [(t.name, i64(t.quanta), u8(t.levels), u8(t.counts)) for t in events],
                      [(a.name, np.ascontiguousarray(a.values, np.float64)) for a in analog], extras, form)
    return Path(path)


# ---------------- states ----------------

def states_of_line(edges, initial, n, rate, step, tol, min_periods, max_odd) -> list:
    """states.of_line from wireskein-analysis (the stretches as Python gives them)."""
    import numpy as np
    return json.loads(core().states_of_line(np.ascontiguousarray(edges, np.int64), int(initial), int(n), float(rate),
                                            int(step), float(tol), int(min_periods),
                                            None if max_odd is None else int(max_odd)))


# ---------------- survey ----------------

def _plan_spec(plan) -> str | None | bool:
    """A survey's plan as the Rust overview takes it (None: no plan; "": the split's defaults), False when it cannot
    (a plan of no split)."""
    if plan is None:
        return None
    s = _split_spec(plan)
    if s is False or s == "off":
        return False
    return s or ""


def surveys(plan) -> bool:
    """Whether survey_file with this plan is Rust's: switched on, and a plan it can give."""
    return on("survey") and _plan_spec(plan) is not False


def survey_file(path, pins, bins: int, top: int, plan, part: int | None = None) -> dict:
    """survey.survey_file from wireskein-analysis (its "wireskein" put by Python)."""
    from . import __version__
    doc = json.loads(core().survey_file(str(path), list(pins) if pins else None, int(bins), int(top),
                                        _plan_spec(plan), part))
    cap = doc.pop("capture")
    return {**doc, "wireskein": __version__, "capture": cap}


# ---------------- annotate ----------------

def annotates(path, hints, prepare) -> bool:
    """Whether annotate.build_file is Rust's: switched on, a file, no step before decoding, nothing the Rust core
    does not read (a definitions directory's declared protocols, the engine's extra protocol tables: _device_dirs)."""
    if not on("annotate"):
        return False
    return prepare is None and Path(path).is_file() and _device_dirs() is not None


def annotations_file(path, hints: dict | None, part, thresholds: dict | None = None) -> dict:
    """The annotations document from wireskein-analysis (as annotate.build_file gives it); thresholds: analog
    channels also read as logic first (`wireskein annotate --threshold`, {name: V | (LOW, HIGH)})."""
    from . import __version__
    return json.loads(core().annotations_file(str(path), json.dumps(_hints(hints, _device_dirs() or [])), part, f"wireskein {__version__} analyze",
                                              _thresholds_json(thresholds)))


def _thresholds_json(thresholds: dict | None) -> str | None:
    th = {k: list(map(float, v)) if isinstance(v, (list, tuple)) else None if v is None else float(v)
          for k, v in (thresholds or {}).items()}
    return json.dumps(th) if th else None


# ---------------- segments ----------------

def segments_runs(path, hints) -> bool:
    """Whether `wireskein segments` is Rust's: switched on, a file, nothing the Rust core does not read (a
    definitions directory's declared protocols, the engine's extra protocol tables: _device_dirs)."""
    if not on("segments"):
        return False
    return Path(path).is_file() and _device_dirs() is not None


def segments_file(path, hints: dict | None, thresholds: dict | None, markers_hint: dict | None, results: bool,
                  events: bool) -> dict | None:
    """The marker segment tree from wireskein-analysis (as markers.describe gives it, the claims the Rust core's), or
    None when no marker stream is found."""
    got = core().segments_file(str(path), json.dumps(_hints(hints, _device_dirs() or [])), _thresholds_json(thresholds),
                               None if markers_hint is None else json.dumps(markers_hint), _dialects(), bool(results),
                               bool(events))
    return None if got is None else json.loads(got)


# ---------------- note, attach ----------------

def note(path, content, fields: dict) -> int:
    """_fileformat.note by wireskein-io: the entry appended to the capture's log, its time the local time with its
    offset from UTC (written there), the content and fields as Python's json.dumps gives them (default=str)."""
    return int(core().note(str(path), json.dumps(content, ensure_ascii=False, default=str),
                           json.dumps(fields, ensure_ascii=False, default=str)))


def attach(path, name: str, data: bytes, replace: bool) -> None:
    """_fileformat.attach by wireskein-io (the data as Python stores it: _fileformat._encode)."""
    core().attach(str(path), name, bytes(data), bool(replace))


# ---------------- align ----------------

def _ratio(x) -> tuple[int, int]:
    """A rate or a tick as (num, den) in 64 bits (exact where it fits)."""
    f = Fraction(x)
    if max(abs(f.numerator), f.denominator) >= 2 ** 62:
        f = f.limit_denominator(10 ** 9)
    return f.numerator, f.denominator


def _analog_args(a) -> tuple:
    import numpy as np
    return (a.name, a.encoding, np.ascontiguousarray(a.values, np.float64), _ratio(a.rate_hz), _ratio(a.t0_ticks),
            int(a.width), a.value_bits, None if a.zero is None else float(a.zero),
            None if a.scale_nv is None else float(a.scale_nv))


def _entry(text: str) -> dict:
    return {k: (float("inf") if v == "Infinity" else v) for k, v in json.loads(text).items()}


def align_find(cap, reference: str, via: str, threshold, window_ticks, max_ppm: float, uncertainty) -> dict:
    """align.find's entry for a channel from wireskein-analysis (the reference's channel and the analog trace found
    by the caller; uncertainty: the probe's start uncertainties in ticks, or None)."""
    import numpy as np
    from ._engine import analog
    ref = cap.channel(reference)
    trace = next(a for a in cap.analog if a.name == via)
    low, high = analog.thresholds(threshold)
    return _entry(core().align_find(np.ascontiguousarray(ref.edges, np.int64), int(ref.initial), int(ref.step),
                                    reference, _analog_args(trace), _ratio(cap.meta.get("tick_hz", cap.rate)),
                                    low, high, None if window_ticks is None else float(window_ticks),
                                    None if uncertainty is None else float(uncertainty), int(cap.n_samples),
                                    float(max_ppm)))


def align_between(ref_cap, reference: str, cap, via: str, threshold, window_ticks, max_ppm: float) -> dict:
    """align.between from wireskein-analysis: `reference` a logic channel of ref_cap, `via` one of cap (analog read at
    threshold)."""
    import numpy as np
    from ._engine import analog
    try:
        ref = ref_cap.channel(reference)
    except KeyError:
        ref = None
    if ref is None:
        if any(a.name == reference for a in ref_cap.analog):
            raise ValueError(f"{reference} is analog: give a threshold")
        raise ValueError(f"{reference}: no such channel")
    try:
        ch = cap.channel(via)
    except KeyError:
        ch = None
    kw = {}
    if ch is not None:
        kw["logic"] = (np.ascontiguousarray(ch.edges, np.int64), int(ch.initial), int(ch.step))
    else:
        trace = next((a for a in cap.analog if a.name == via), None)
        if trace is None:
            raise ValueError(f"{via}: no such channel")
        if threshold is None:
            raise ValueError(f"{via} is analog: give a threshold")
        kw.update(analog=_analog_args(trace), tick_hz=_ratio(cap.meta.get("tick_hz", cap.rate)),
                  threshold=analog.thresholds(threshold))
    tick_ref, tick = float(ref_cap.meta.get("tick_hz", ref_cap.rate)), float(cap.meta.get("tick_hz", cap.rate))
    return _entry(core().align_between(np.ascontiguousarray(ref.edges, np.int64), int(ref.initial), int(ref.step),
                                       reference, via, tick_ref, tick, int(ref_cap.n_samples),
                                       window_ticks=None if window_ticks is None else float(window_ticks),
                                       max_ppm=float(max_ppm), **kw))


# ---------------- capture: the oep source ----------------

def _broker(unit: str) -> bool:
    """Whether a broker serves this probe (host guide §7.2: OEP_BROKER, or the user's file for it): then
    oep-client-python reaches it."""
    import sys
    import tempfile
    if os.environ.get("OEP_BROKER"):
        return True
    if sys.platform == "win32":
        base = Path(os.environ.get("LOCALAPPDATA") or Path.home() / "AppData" / "Local") / "oep" / "brokers"
    elif sys.platform == "darwin":
        base = Path(os.environ.get("TMPDIR") or tempfile.gettempdir()) / "oep" / "brokers"
    elif os.environ.get("XDG_RUNTIME_DIR"):
        base = Path(os.environ["XDG_RUNTIME_DIR"]) / "oep" / "brokers"
    else:
        base = Path(os.environ.get("TMPDIR") or "/tmp") / f"oep-{os.getuid()}" / "brokers"
    return (base / f"{unit.lower()}.json").exists()


def oep_route(target: str) -> str | None:
    """How the Rust OEP client reaches `target`: "any" (an OEP address without a route: its USB device by its serial -
    vendor bulk, HID, its CDC port - else DNS-SD), "usb" / "bulk" / "hid" / "cdc" / "net" (that route), "tcp" (a route
    over TCP, or tcp://HOST without a port: the port DNS-SD finds on that host), "bare-usb" (`usb`: the one probe on
    the project's VID:PID), "serial" (a serial port by its path - /dev/..., anything not another form, or
    ?via=tty:PATH), or None when it does not (a broker; a serial port off POSIX, as COM3; HID and CDC off Linux: those
    are oep-client-python's; tcp:... and usb:..., refused there)."""
    import sys
    t = target.strip()
    if not t or t.startswith(("tcp:", "usb:")) and not t.startswith("tcp://"):
        return None
    if t.startswith("tcp://"):
        return "tcp"
    if t == "usb":
        return "bare-usb"
    if not t.lower().startswith("oep://"):
        return "serial" if os.name == "posix" else None
    place, _, query = t[len("oep://"):].partition("?")
    unit = place.split("/")[0]
    if not unit or _broker(unit):
        return None
    if not query:
        return "any"
    if not query.startswith("via="):
        return None
    via = query[len("via="):]
    if via in ("usb", "bulk", "net") or (via in ("hid", "cdc") and sys.platform.startswith("linux")):
        return via
    if via.startswith("tcp:") and via.count(":") >= 2:
        return "tcp"
    if via.startswith("tty:") and len(via) > len("tty:") and os.name == "posix":
        return "serial"
    return None


def captures(target: str, req) -> bool:
    """Whether the oep source's capture is Rust's: switched on, and the probe on a route the Rust client opens."""
    if not on("capture"):
        return False
    return oep_route(target) is not None


def _request_doc(req) -> dict:
    return {"channels": [list(c) for c in req.channels], "rate_hz": int(req.rate_hz), "samples": int(req.samples or 0),
           "trigger": list(req.trigger) if req.trigger else None, "pretrigger": req.pretrigger, "arm": req.arm,
           "timeout_s": float(req.timeout_s), "resolution": {k: [m, int(d)] for k, (m, d) in req.resolution.items()},
           "mode": req.mode, "duration_s": req.duration_s, "segments": req.segments, "on_loss": req.on_loss,
           "spool_dir": req.spool_dir, "glitch_filter_ns": req.glitch_filter_ns,
           "threshold_v": getattr(req, "threshold_v", None),
           "analog": [[n, cid, fe] for n, cid, fe in req.analog], "analog_rate_hz": req.analog_rate_hz,
           "analog_samples": req.analog_samples, "fast": None if req.fast is None else [int(r) for r in req.fast],
           "soft_trigger": getattr(req, "soft_trigger", None), "keep": getattr(req, "keep", "all")}


def source_capture(source: str, req) -> tuple[dict, list]:
    """One capture from `source` ("<kind>:<address>") by the Rust driver of its kind (wireskein-sources: oep,
    demo): (the document, the channels' data)."""
    text, datas = core().capture_source(source, json.dumps(_request_doc(req)), "wireskein capture")
    return json.loads(text), datas


def captures_file(source: str) -> bool:
    """Whether `wireskein capture` from `source` is the Rust core's from end to end (capture_file: taken, written
    and said as `wireskein-rs capture` does, so both give the same file and lines): the demo device, Saleae's, an
    oscilloscope, a PicoScope and Digilent's (they have no Python implementation, so whatever WIRESKEIN_RUST says);
    an OEP probe on a route the Rust client opens (oep_route) and
    sigrok-cli's devices (an analog line among --channels, A0, taken as analog) while capture is Rust's
    (WIRESKEIN_RUST, by default). Otherwise - WIRESKEIN_RUST without capture, an OEP probe only oep-client-python
    reaches (a broker, COM3) - the Python sources take and write it (sources.capture)."""
    kind, _, target = source.partition(":")
    if not built():
        return False
    if kind in ("demo", "saleae", "scope", "picoscope", "digilent", "ikalogic", "ppk2", "meter", "readings"):
        return True
    if kind == "oep":
        return on("capture") and oep_route(target) is not None
    return kind == "sigrok" and on("capture")


def capture_file(source: str, request: dict, out, note: str | None = None,
                 preset: dict | None = None) -> tuple[list, bool, bool]:
    """One capture from `source` written to `out` by the Rust core as `wireskein-rs capture` does (request: as
    _request_doc gives it; preset: a preset's form, its request made by the core with request's fast and timeout_s,
    its entries kept): (its lines as capture says them, [(on stderr, text)], whether data was lost, whether Ctrl-C
    stopped it: what was taken till then is written)."""
    text, failed, stopped = core().capture_file(source, json.dumps(request), str(out), "wireskein capture", note,
                                       json.dumps(preset) if preset is not None else None)
    return [(bool(e), t) for e, t in json.loads(text)], bool(failed), bool(stopped)


def capture_files(jobs: list[dict]) -> tuple[list[tuple[list, bool]], bool]:
    """Several captures at the same time ([{source, request: as _request_doc gives it, out, note}]), each written to
    its file, the later ones laid onto the first by this computer's clock: ([(its lines, [(on stderr, text)], whether
    it failed)], whether Ctrl-C stopped them)."""
    text, stopped = core().capture_files(json.dumps(jobs), "wireskein capture")
    return [([(bool(e), t) for e, t in lines], bool(failed)) for lines, failed in json.loads(text)], bool(stopped)


def oep_capture(target: str, req) -> tuple[dict, list]:
    """One capture from an OEP probe by wireskein-oep (as oep-client-python's acquire.capture_at), the oep kind's
    driver: (the document, the channels' data)."""
    return source_capture("oep:" + target, req)


def source_list(kind: str | None = None) -> dict:
    """The devices the Rust drivers see now ({"found": [{source, label, ...}], "failed": [[kind, error]]}), of one
    kind or all (`wireskein capture --list`)."""
    return json.loads(core().source_list(kind))


def source_settled(source: str) -> dict:
    """What an oscilloscope (scope:HOST) is set to: channels and analog (its lines that are on), rate_hz, samples."""
    return json.loads(core().source_settled(source))


def report_begin(by: str, command: list[str], to=None) -> None:
    """A device is about to be asked something: what is said to it is kept, for a report (`to`: written there whatever
    it ends in)."""
    core().report_begin(by, [str(c) for c in command], None if to is None else str(to))


def report_end(problem: str | None = None) -> list[str]:
    """It has ended (`problem`: in what): the report written where one is due, and what to say of it."""
    return list(core().report_end(problem))


def source_kinds() -> list[str]:
    """The kinds of device the Rust drivers know."""
    return list(core().source_kinds())
