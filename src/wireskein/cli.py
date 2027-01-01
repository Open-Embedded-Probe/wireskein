"""The `wireskein` command.

    wireskein analyze CAPTURE [--mode final|all|select] [--select PATH ...]
                              [--hint JSON|@file.json] [--alternatives] [--out FILE]
    wireskein segments CAPTURE [--results] [--markers JSON]
    wireskein verify RUN_DIR [--junit FILE] [--json FILE] [--quiet] [--suite NAME]
    wireskein verify CAPTURE --checks JSON|@FILE [...]   one capture against a list of checks
    wireskein summary FILE|RUN_DIR... [--json] [--part K] [--hint JSON|@FILE|saved]
    wireskein convert IN OUT            (any file read here -> WireSkein, or .sr / VCD / CSV by the name)
    wireskein capture --source oep:PORT|sigrok:DRIVER --channels NAME=ID,... --rate 20M --samples 1M
                      [--trigger NAME:rise|fall|both|high|low | NAME:rise|fall|high|low:VOLTS] [--pretrigger N]
                      [--note TEXT] -o OUT.wireskein
    wireskein capture --source demo:|oep:... --channels ... --rate R --soft-trigger SPEC [--pretrigger N|T]
                      (--post N|T | --samples N) [--segments K (0: until --duration)] [--duration T] -o OUT
    wireskein info FILE.wireskein       channels, rates, metadata, attachments, notes
    wireskein measure FILE|RUN_DIR [--part K] [--from S] [--to S] [--sections] [--section GLOB]
                      [--measures FILE.py] [--setup FILE [--save]] [--json] [--all]
                                        the items of one's own of view/measures.json worked out (as the apps);
                                        by section the window from each one's start; exit 1 when a limit fails
    wireskein image FILE -o OUT.svg [--from T] [--to T] [--lines D0,D1] [--theme light|dark|mono|auto]
                    [--width PX] [--height PX] [--plain] [--part K] [--lang en|ja]
                                        the waveform alone as a picture (SVG); mono: black and greys, for print
    wireskein gui [FILE | DIR] [--port N] [--no-browser]   the web app in the browser (localhost only)
    wireskein note FILE.wireskein TEXT [--json] [--kind K]
    wireskein attach FILE.wireskein NAME [SRC | --text TEXT] [--replace]
    wireskein annotate FILE.wireskein [--save] [--hint JSON]   decoding results as rows for the viewer
    wireskein align FILE.wireskein --reference LOGIC --via ANALOG --threshold V|LOW,HIGH
                    [--max-offset 300us] [--apply-to A,B] [--save]   analog tracks onto the logic ticks
    wireskein align B.wireskein --to A.wireskein --reference A_LOGIC --via B_CHANNEL [--save]
                                                               another probe's capture onto A's ticks

CAPTURE is a WireSkein file (.wireskein), a sigrok .sr file, a VCD, a CSV of times and values, or a
wave as an oscilloscope or Logic 2 saves it (.isf, .trc, .bin).
Files are told apart by their content, not their name; an output is a .sr when its name ends in .sr.
Paths for --select: "<protocol>.<layer>" with wildcards, e.g. i2c.transactions,
uart.lines, spi.transfers, rvswd.dm, *.final, i2c.* .

Marker lines ("# test", "## step", "##" closes; see decl/markers/) split the
capture into a segment tree; --segment PATH on analyze restricts to one.

RUN_DIR is a run recorded with wireskein.runlog; verify exits 1 when a check fails.

Hints restrict what is tried; the result is still scored by the plugins' checks:
    --hint '{"protocols": ["i2c", "uart"]}'
    --hint '{"pins": {"D6": {"protocol": "uart", "baud": 115200}, "D3": {"protocol": "i2c", "role": "scl"}}}'
"""

from __future__ import annotations

import argparse
import contextlib
import itertools
import json
import math
import os
import re
import zipfile
import sys
from fractions import Fraction
from pathlib import Path

from . import __version__, given
from ._engine import export, markers



OUT_HELP = "write the document to this file, not to stdout"
HINT_HELP = ('protocols to try: names ("rvswd", "uart,spi"), buses ("uart(TX,9600) i2c(SCL,SDA)"), or JSON ({"protocols": [...], "pins": {pin: {"protocol", '
             '"role", "baud"}}, ...}), or @file.json, or saved (the hints the recording keeps, view/hints.json)')


def parse_hint(text: str | None) -> dict | None:
    """--hint: JSON, @file.json, protocol names alone ("rvswd", "uart,spi": {"protocols": [...]}), or buses written
    short ("uart(TX,9600)": {"buses": [...]})."""
    if not text:
        return None
    text = _text_of(text)
    t = text.strip()
    if t[:1] in "{[":
        try:
            doc = json.loads(t)
        except json.JSONDecodeError as e:
            raise ValueError(f"--hint: not JSON ({e.msg} at {e.pos}); give JSON, @file.json or protocol names")
        given.hints(doc)
        return doc
    if short := given.short_spec(t, "--hint"):
        return short
    names = [x.strip() for x in t.split(",") if x.strip()]
    if not names or not all(x.replace("_", "").replace(".", "").isalnum() for x in names):
        raise ValueError(f"--hint: {text!r} is neither JSON nor protocol names, nor buses as i2c(SCL,SDA)")
    given.known_protocols(names)
    return {"protocols": names}


def _text_of(text: str) -> str:
    """An option's text: as it is, or the file's that @FILE names."""
    if not text.startswith("@"):
        return text
    try:
        return Path(text[1:]).read_text(encoding="utf-8")
    except OSError as e:
        raise ValueError(_said(e)) from None


def parse_markers(text: str | None) -> dict | None:
    """--markers: JSON or @file.json."""
    if not text:
        return None
    try:
        return json.loads(_text_of(text))
    except json.JSONDecodeError:
        raise ValueError('--markers: not JSON; give {"pin": "D6", "dialect": "heading"}, or @file.json') from None


def _said(e: BaseException) -> str:
    """An error in words: a file that is not there without its number."""
    if isinstance(e, FileNotFoundError):
        # (the Rust core's has its text alone)
        name = e.filename or ((m := re.fullmatch(r"\[Errno 2\] [^:]*: '(.*)'", str(e))) and m[1])
        if name:
            return f"{name}: no such file"
    return str(e)


def _no_place(path, stdout: bool = True) -> str | None:
    """Why no file can be written there, told before the work and not after it; None: one can (`stdout`: `-` is it)."""
    if str(path) == "-" and not stdout:
        return "-: a recording is written to a file, not to stdout"
    folder = Path(path).parent
    if str(path) == "-":
        return None
    if not folder.is_dir():
        return f"{path}: there is no folder {folder}"
    if Path(path).is_dir():
        return f"{path}: a directory, not a file"
    if not os.access(path if os.path.exists(path) else folder, os.W_OK):
        return f"{path}: may not be written there (permission denied)"
    return None


OUTS = ("-o", "--output", "--out")                         # the option of the file to write, by its three names
WRITTEN = ("out", "output", "items", "junit", "json")      # the arguments that name a file to write


def _over_input(args) -> str | None:
    """Why this is not run: it would write over a file it reads (`analyze a.wireskein --out a.wireskein`)."""
    def files(names) -> list[Path]:
        given = [getattr(args, k) for k in names]
        of = [v for x in given for v in (x if isinstance(x, list) else [x])]
        return [Path(v) for v in of if isinstance(v, (str, Path)) and os.path.isfile(v)]
    read = files(k for k in vars(args) if k not in WRITTEN)
    for to in files(k for k in WRITTEN if hasattr(args, k)):
        if any(to.samefile(r) for r in read):
            return f"{to}: the file it reads is not written over; name another"
    return None


def _px(text: str) -> float:
    try:
        x = float(text)
    except ValueError:
        x = 0.0
    if not 0 < x < float("inf"):
        raise argparse.ArgumentTypeError(f"{text}: a number of px over 0 is needed")
    return x


def _bins(text: str) -> int:
    if (n := int(text)) < 1:
        raise argparse.ArgumentTypeError("at least 1")
    return n


def _top(text: str) -> int:
    if (n := int(text)) < 0:
        raise argparse.ArgumentTypeError("0 or more")
    return n


def _part(text: str) -> int:
    if (n := int(text)) < 0:
        raise argparse.ArgumentTypeError("the parts are numbered from 0")
    return n


_part.__name__ = "int"                                     # (what argparse calls the type of a word that is none)


def _out(text: str) -> Path:
    """An option's file to write."""
    if why := _no_place(text):
        raise argparse.ArgumentTypeError(why)
    return Path(text)


def load(path: Path):
    from .decode import _load
    return _load(path)


def states_cmd(args) -> None:
    from . import states
    args.pin = [x for t in args.pin or [] for x in _pins(t) or []] or None
    if args.section is not None or (args.file / "run.json").exists():
        doc = states.of_sections(args.file, args.section or "*", args.pin, args.tol, args.min_periods,
                                 args.max_odd or None)
    else:
        try:
            doc = states.of_file(args.file, args.pin, args.part, args.tol, args.min_periods, args.max_odd or None,
                                 _thresholds(args.threshold))
        except ValueError as e:
            sys.exit(f"wireskein states: {_said(e)}")
        for p in doc["parts"]:
            _say_found(p, f"part {p['part']}: " if len(doc["parts"]) > 1 else "", True)
    print(json.dumps(doc, indent=1) if args.json else "\n".join(states.text(doc)))


def measure_cmd(args) -> None:
    """The items of one's own the recording keeps (view/measures.json) worked out by the apps' core, as
    `wireskein-rs measure` gives them (the same code: wireskein._core.measure_file)."""
    from . import _rust
    files = args.measures or [p for p in os.environ.get("WIRESKEIN_MEASURES", "").split(os.pathsep) if p]
    if args.save and args.setup is None:
        args.parser.error("argument --save: give --setup FILE")
    for f in args.measures or ():
        if not Path(f).is_file():
            raise ValueError(f"{f}: no such file")
    js, text, failed = _rust.core().measure_file(str(args.file), args.part, args.start, args.end, files,
                                                 sys.executable, args.all, args.sections, args.section,
                                                 None if args.setup is None else str(args.setup), args.save)
    out = js if args.json or args.all else text
    if args.out:
        Path(args.out).write_text(out, encoding="utf-8")
    else:
        sys.stdout.write(out)
    if failed:                                   # a limit not held: said, exit 1 (as verify's NG)
        print(f"wireskein measure: {failed}", file=sys.stderr)
        raise SystemExit(1)


def image_cmd(args) -> None:
    """The waveform alone as an SVG picture, drawn by the apps' core, as `wireskein-rs image` gives it (the same code:
    wireskein._core.picture_file)."""
    kind = Path(args.out).suffix[1:].upper()
    if kind in ("PNG", "JPG", "JPEG", "GIF", "PDF", "WEBP", "BMP"):
        args.parser.error(f"argument -o/--output/--out: {args.out}: the picture is an SVG, not a {kind}")
    from . import _rust
    lines = [x.strip() for x in (args.lines or "").split(",") if x.strip()]
    try:
        svg = _rust.core().picture_file(str(args.file), args.part, args.start, args.end, lines, args.plain,
                                        args.width, args.height, args.theme, args.lang)
    except ValueError as e:
        raise SystemExit(f"wireskein image: {e}") from None
    if str(args.out) == "-":
        sys.stdout.write(svg)
    else:
        Path(args.out).write_bytes(svg.encode("utf-8"))


def info(args) -> None:
    from . import _fileformat as fileformat
    if fileformat.sniff(args.file) is None:
        raise ValueError(f"{args.file}: {fileformat.not_known(args.file)}")
    if fileformat.sniff(args.file) != "wireskein":
        raise ValueError(f"{args.file}: `info` shows a WireSkein file (.wireskein), and this is another format's: "
                         "`wireskein FILE` says what it holds")
    raw = fileformat.read_header(args.file)
    parts = fileformat.read_parts(args.file)
    tick = fileformat.tick_hz(raw)
    many = len(parts) > 1
    total = parts[-1][0].get("tick0", 0) + parts[-1][0]["ticks"] if raw.get("layout") == "timeline" else \
        sum(h["ticks"] for h, _ in parts)
    print(f"{args.file}: {fileformat.FORMAT}, tick {float(tick):g} Hz ({tick}), {total} ticks "
          f"({total / float(tick):.6g} s), id {raw.get('id', '-')}"
          + (f", {len(parts)} parts ({raw.get('layout')})" if many else ""))
    if not raw.get("complete", True):     # a loss makes the capture a failure (wireskein-format §3.4): say it first
        for line in _loss_lines(raw):
            print(line)
    if raw.get("meta"):
        print("meta: " + json.dumps(raw["meta"], ensure_ascii=False, default=str))
    for head, chans in parts:
        if many:
            pm = raw["parts"][head["part"]].get("meta") or {}
            print(f"part {head['part']}: {head['ticks']} ticks" + (f" from tick {head['tick0']}" if "tick0" in head else "")
                  + (f", meta {json.dumps(pm, ensure_ascii=False, default=str)}" if pm else ""))
        _info_part(head, chans, tick, raw, many)
    _info_files(args)


def _info_part(head, chans, tick, raw, many) -> None:
    from . import _fileformat as fileformat
    for c in chans:
        if isinstance(c, fileformat.AnalogChannel):
            conv = (f"raw {c.width}-bit" + (f" ({c.value_bits} valid)" if c.value_bits else "")
                    + (f", {c.unit} = (raw - {c.zero:g}) x {c.scale_nv:g} n{c.unit}" if c.zero is not None and c.scale_nv is not None
                       else ", no volt conversion")) if c.encoding == "analog" else f"float32 {c.unit}"
            print(f"  {c.name:12s} {c.n:>12d} samples  {c.encoding:10s} {float(c.rate_hz):g} Hz from tick "
                  f"{float(c.t0_ticks):g}  {conv}")
            if c.encoding == "analog" and c.value_bits and c.zero is not None and c.scale_nv is not None:
                top = (1 << c.value_bits) - 1
                vals = c.values()
                lo, hi = sum(v <= 0 for v in vals), sum(v >= top for v in vals)
                lo_v, hi_v = -c.zero * c.scale_nv * 1e-9, (top - c.zero) * c.scale_nv * 1e-9
                if c.scale_nv < 0:                    # an inverting frontend: code 0 is the high end
                    lo, hi, lo_v, hi_v = hi, lo, hi_v, lo_v
                print(f"  {'':12s} range {lo_v:.3f}..{hi_v:.3f} {c.unit}" + (
                    f": {lo} samples clipped at <= {lo_v:.3f}, {hi} at >= {hi_v:.3f} (not voltages)" if lo or hi else ""))
        elif isinstance(c, fileformat.ReducedChannel):
            extra = ""
            if c.encoding == "change_latch":
                counts = c.latches()[2]
                extra = f", {len(counts)} changed" + (f", {int((counts > 1).sum())} and came back" if
                                                      (counts > 1).any() else "")
            print(f"  {c.name:12s} {c.n:>12d} intervals {c.encoding} at {c.step} ticks an interval from tick "
                  f"{c.phase}{extra}")
        elif isinstance(c, fileformat.EventsChannel):
            counts = c.decode()[2]
            hidden = sum(1 for k in counts if k > 1)
            print(f"  {c.name:12s} {c.n:>12d} quanta   events {c.count} at {c.step} ticks a quantum from tick {c.phase}"
                  + (f" ({hidden} quanta hold more than one change)" if hidden else "")
                  + ("" if c.step > 1 else " (lossless)"))
        else:
            rate = float(tick) / c.step
            print(f"  {c.name:12s} {c.n:>12d} samples  step {c.step:<4d} phase {c.phase:<4d} {rate:g} Hz")
        if c.acquisition:
            print(f"  {'':12s} acquisition: {json.dumps(c.acquisition, ensure_ascii=False)}")
    for c in fileformat.skipped(head):
        print(f"  {c['name']:12s} encoding {c['encoding']!r}: not read by this version")
    pmeta = raw["parts"][head["part"]].get("meta") or {}
    if pmeta and not many:
        print("part meta: " + json.dumps(pmeta, ensure_ascii=False, default=str))
    for line in _meta_notes(head.get("meta") or {}, tick):
        print("  " + line)


def _info_files(args) -> None:
    from . import _fileformat as fileformat
    for name, data in fileformat.attachments(args.file).items():
        print(f"attach/{name}: {len(data)} bytes")
    for k, n in enumerate(fileformat.notes(args.file), 1):
        extra = {x: v for x, v in n.items() if x not in ("time", "content")}
        body = n["content"] if isinstance(n["content"], str) else json.dumps(n["content"], ensure_ascii=False)
        print(f"note {k} {n['time']}" + (f" {json.dumps(extra, ensure_ascii=False)}" if extra else "") + f": {body}")


def _meta_notes(meta: dict, tick) -> list[str]:
    """What the meta keys with a set meaning say about this capture (docs/wireskein-format.ja.md §3.3)."""
    out = []
    if meta.get("time_base_slipped"):
        out.append("time_base_slipped: the probe knows some samples were taken late (its sampling fell behind, "
                   "e.g. at its buffer limit), so times in this capture may be stretched there; verify still "
                   "decides, and a failed check says the probe reported a slip")
    if isinstance(meta.get("trigger_tick"), int):
        out.append(f"trigger_tick {meta['trigger_tick']}: the trigger at tick {meta['trigger_tick']} "
                   f"({meta['trigger_tick'] / float(tick) * 1e6:.3f} us from the start)")
    if isinstance(meta.get("start_uncertainty_ns"), (int, float)):
        out.append(f"start_ns is the probe clock of the first sample, +- {meta['start_uncertainty_ns'] / 1000:g} us")
    return out


@contextlib.contextmanager
def _added_to(file):
    """Something stored in a WireSkein file: one that is none, or may not be written, said in words."""
    from . import _fileformat as fileformat
    if fileformat.sniff(file) is None:
        raise ValueError(f"{file}: {fileformat.not_known(file)}")
    try:
        yield fileformat
    except FileExistsError as e:
        raise ValueError(str(e).replace("exists (replace=True to overwrite)",
                                        "is there already (--replace puts the new one in its place)")) from None
    except OSError as e:
        if "[Errno 13]" in str(e):
            raise ValueError(f"{file}: not allowed to write it") from None
        raise
    except zipfile.BadZipFile:
        raise ValueError(f"{file}: not a WireSkein file (no {fileformat.IDENT})") from None


def note_cmd(args) -> None:
    content = json.loads(args.text) if args.json else args.text
    with _added_to(args.file) as fileformat:
        print(fileformat.note(args.file, content, **({"kind": args.kind} if args.kind else {})))


def attach_cmd(args) -> None:
    if args.src is not None and args.text is not None:
        raise ValueError("give SRC (a file) or --text, not both")
    if args.src is None and args.text is None:                   # (the file alone: kept under its own name)
        if not os.path.isfile(args.name):
            raise ValueError(f"{args.name}: no such file: give the file to store, or --text TEXT")
        args.src, args.name = Path(args.name), os.path.basename(args.name)
    from . import _fileformat
    try:
        data = args.src.read_bytes() if args.src else args.text
    except OSError:
        raise ValueError(f"{args.src}: {_fileformat.not_known(args.src)}") from None
    with _added_to(args.file) as fileformat:
        fileformat.attach(args.file, args.name, data, replace=args.replace)


def _probe_errors() -> tuple:
    """The OEP client's errors (all under OepError: Rejected, Failed, Expired when a lease ran out, ...),
    when it is installed, so a capture that fails on the probe ends in one line."""
    try:
        from oep_client.message import OepError
    except ImportError:
        return ()
    return (OepError,)


def _thresholds(items: list[str] | None) -> dict:
    """["RX=1.65", "SDA=1.0,2.3", "AUX=off"] -> {"RX": 1.65, "SDA": (1.0, 2.3), "AUX": None}; "off": {"*": None}."""
    out = {}
    for it in items or []:
        if it == "off":
            out["*"] = None
            continue
        name, sep, v = it.partition("=")
        if not sep:
            raise ValueError(f"--threshold {it!r}: give NAME=V, NAME=LOW,HIGH, NAME=off or off")
        if v == "off":
            out[name] = None
            continue
        try:
            vals = [float(x) for x in v.split(",")]
        except ValueError:
            raise ValueError(f"--threshold {it!r}: give NAME=V, NAME=LOW,HIGH, NAME=off or off") from None
        out[name] = vals[0] if len(vals) == 1 else tuple(vals)
    return out


def _decode_thresholds(items: list[str]) -> dict:
    """decode's --threshold as its spec's `thresholds`: {"RX": 1.65, "SDA": [1.0, 2.3]}. Only the channels the spec
    names are read, so there is none to leave out."""
    out = {}
    for name, v in _thresholds(items).items():
        if v is None:
            raise ValueError("--threshold off: decode reads only the channels its spec names; give NAME=V or "
                             "NAME=LOW,HIGH")
        if isinstance(v, tuple):
            if len(v) != 2:
                raise ValueError(f"thresholds: {name}: give V or [LOW, HIGH] in volts")
            v = v[0] if v[0] == v[1] else list(v)
        out[name] = v
    return out


def decode_cmd(args) -> None:
    from .decode import decode_file
    src = args.spec[1:] if args.spec.startswith("@") else args.spec
    try:
        if not src.lstrip().startswith(("{", "[")):
            if Path(src).is_file():
                src = Path(src).read_text(encoding="utf-8")
            elif short := None if args.spec.startswith("@") else given.short_spec(src):
                src = json.dumps(short)
            else:
                raise ValueError(f"--spec: neither JSON nor a file, nor buses as i2c(SCL,SDA): {src}")
        try:
            spec = json.loads(src)
        except json.JSONDecodeError as e:
            raise ValueError(f"--spec: not JSON: {e}") from None
        given.spec(spec)
        if args.threshold:
            spec = {**spec, "thresholds": {**(spec.get("thresholds") or {}), **_decode_thresholds(args.threshold)}}
        doc = decode_file(args.capture, spec, args.split, _pins(args.pins), args.items)
    except (ValueError, FileNotFoundError, zipfile.BadZipFile) as e:
        sys.exit(f"wireskein decode: {_said(e)}")
    lost = _incomplete(args.capture, doc)
    _warn(doc, "buses")
    text = export.dumps(doc)
    if args.out:
        args.out.write_text(text, encoding="utf-8")
        print(f"{len(text)} bytes -> {args.out}", file=sys.stderr)
    else:
        print(text)
    if lost:                     # a capture that lost data: its document written all the same, the exit 1
        sys.exit(1)


def _upper_checks(r: dict) -> str:
    """The checks an upper reading made of what a claim read (decode.read_fit), as a line tells them."""
    return f", {r.get('upper_broken', 0)} of {r['upper_checked']} upper checks failed" if r.get("upper_checked") else ""


def _require(text: str) -> tuple[str, list]:
    """--require "i2c(SCL,SDA)", "i2c(scl=SCL,sda=SDA)" or "uart": a bus required, (protocol, [(role, line), ...])."""
    import re
    try:
        if re.fullmatch(r"\s*\w+\s*", text):
            given.known_protocols([text.strip()], "")
            return text.strip(), []
        buses = (given.short_spec(text, "") or {}).get("buses", [])
    except ValueError as e:
        raise argparse.ArgumentTypeError(str(e).removeprefix(": ")) from None
    if len(buses) != 1:
        raise argparse.ArgumentTypeError(f"not PROTOCOL or PROTOCOL(LINE,...), one bus: {text!r}")
    if "params" in buses[0]:
        raise argparse.ArgumentTypeError(f"a bus and its lines, without settings ({', '.join(buses[0]['params'])}): "
                                         f"{text!r}")
    return buses[0]["protocol"], list(buses[0]["pins"].items())


def _missing(doc: dict, required: list) -> list[str]:
    """The buses required that a part read does not have (a claim of the protocol, confirmed or likely, on the lines
    given), as stderr says them."""
    out = []
    for p in doc.get("parts", []):
        for proto, roles in required:
            if not any(c.get("protocol") == proto and c.get("verdict") in ("confirmed", "likely")
                       and all((c.get("roles") or {}).get(r) == line for r, line in roles)
                       for c in p.get("claims", [])):
                name = f"{proto}({', '.join(f'{r}={line}' for r, line in roles)})" if roles else proto
                out.append(f"wireskein analyze: required bus not found: {name} in part {p.get('part')}")
    return out


def _counts(x: dict) -> str:
    """The items of a claim's or bus's result, a layer each: "2 transactions", "20 lines" ("nothing": none)."""
    out = []
    for k, v in (x.get("result") or {}).items():
        if k == "items" and isinstance(v, dict) and "counts" in v:       # (written to a file: --items)
            out += [f"{n} {layer}" for layer, n in v["counts"].items() if layer != "uninterpreted"]
        elif isinstance(v, list):
            out.append(f"{len(v)} {k}")
        elif isinstance(v, dict):
            s = v["s"] if "s" in v else v.get("t")
            if isinstance(s, list):
                out.append(f"{len(s)} {k}")
    return ", ".join(out) or "nothing"


def _body(x: dict, split: bool) -> str:
    """How a claim or bus read, after its name: its frames that fit, or read and ok, with what it did not read; a part
    read in pieces without a reading, its items and the pieces (empty: nothing to tell but its upper checks)."""
    r = x.get("reading")
    if not r:
        if not split:
            return ""
        us, s = x.get("uninterpreted_summary"), _counts(x)
        if x.get("fit_pieces"):
            s += f" read in {len(x['fit_pieces'])} pieces"
        if us:
            s += f"; {us['count']} stretches unread ({us['edges']} changes)" if us.get("count") else "; nothing unread"
        return s
    if "frames" not in r:                   # a reading of its framing only (I2C, UART: decode.read_fit)
        return (f"{r['fit']} of {r['framed']} frames fit" if "framed" in r else "") + _upper_checks(r)
    line = f"{r['frames']} frames read, {r['ok']} ok"
    line += "".join(f", {r[k]} {w}" for k, w in (("unanswered", "unanswered"),
                                                   ("restored", "with a lost clock restored"),
                                                   ("repaired", "with glitch clocks dropped")) if r.get(k))
    line += _upper_checks(r)
    if "unread" in r:
        line += f"; {r['unread']} stretches unread ({r['unread_edges']} changes)" if r["unread"] else "; nothing unread"
    return line


def _say_found(part: dict, prefix: str, off: bool) -> None:
    """The analog channels of a part read as logic without volts given, a line each on stderr (off: they can be left
    out)."""
    for name, th in part.get("thresholds_found", {}).items():
        less = f", {name}=off leaves it out" if off else ""
        print(f"{prefix}{name}: an analog channel, read as logic at {'..'.join(f'{x:g}' for x in th)} V (found from "
              f"its samples; --threshold {name}=LOW,HIGH sets it{less})", file=sys.stderr)


def _warn(doc: dict, key: str) -> None:
    """How each bus (decode, key "buses") or claim (analyze, "claims") of each part read, a line each on stderr (with
    its verdict; `part K: ` before it when the capture has several parts or the part was read in pieces; within a
    window, the items in it and then how the part read), and what to do when it did not read well: a clock too fast
    for the rate (capture faster), or noise (docs/capturing.md)."""
    many = ((doc.get("capture") or {}).get("parts") or 1) > 1
    for p in doc.get("parts", []):
        split = "split" in p
        prefix = f"part {p.get('part')}: " if many or split else ""
        _say_found(p, prefix, key == "claims")      # (decode reads only what its spec names: nothing to leave out)
        for x in p.get(key, []):
            _warn_one(x, prefix, "window" in p, split)
        if key == "claims" and "other_lines" in p:
            from .summary import other_lines_text
            to, hz = (p.get("split") or {}).get("other_lines_to"), (doc.get("capture") or {}).get("tick_hz")
            for line in other_lines_text(p["other_lines"], bool(p[key]), to * hz[1] / hz[0] if to and hz else None):
                print(prefix + line, file=sys.stderr)
        _say_doubtful(p, prefix)
        _say_findings(p, prefix, (doc.get("capture") or {}).get("tick_hz"))


def _say_doubtful(part: dict, prefix: str) -> None:
    """The pieces of a long part its buses' roles read badly or not at all, a line on stderr: how many, the first and
    why (all of them: the document's `split`)."""
    s = part.get("split")
    bad = s.get("doubtful") if isinstance(s, dict) else None
    if bad:
        a, b = bad[0]["seconds"]
        print(f"{prefix}{len(bad)} of {len(s['pieces'])} pieces DOUBTFUL, the first at {a:g} .. {b:g} s: "
              f"{bad[0]['why']}", file=sys.stderr)


def _say_findings(part: dict, prefix: str, tick_hz) -> None:
    """What is worth a look in a part, a line for each kind on each bus on stderr: how many, on which lines, where the
    first is and how long."""
    from .summary import FOUND
    groups: dict = {}
    for f in part.get("findings", []):
        groups.setdefault((f["claim"], f["kind"]), []).append(f)
    for (_, kind), fs in groups.items():
        f = fs[0]
        what = FOUND.get(kind, kind)
        many = f" x{len(fs)}, the first" if len(fs) > 1 else ""
        if "addr" in f:
            what += f" (0x{f['addr']:02x})"
        us = 1e6 * tick_hz[1] / tick_hz[0]
        print(f"{prefix}worth a look: {what}{many} on {' '.join(f['lines'])} at {f['s'] * us:g} us, "
              f"{(f['e'] - f['s']) * us:g} us long", file=sys.stderr)


def _say_reads_as(x: dict) -> None:
    """What the lines of a bus that hardly read do read as: "i2c(scl=SCL, sda=SDA) confirmed", a UART with its baud."""
    for c in x.get("reads_as", []):
        baud = (c.get("params") or {}).get("baud")
        print(f"  its lines read as {c['protocol']}({', '.join(f'{r}={p}' for r, p in c['roles'].items())})"
              f"{f' at {int(baud + 0.5)} baud' if baud else ''} {c['verdict']}", file=sys.stderr)


def _warn_one(x: dict, prefix: str, window: bool, split: bool) -> None:
    r = x.get("reading")
    name = (f"{prefix}{x['protocol']}("
            f"{', '.join(f'{k}={v}' for k, v in (x.get('pins') or x.get('roles') or {}).items())})")
    ru = x.get("roles_unknown")
    if ru:
        print(f"{name}: {', '.join(ru['given'])} not a role of {x['protocol']} (its roles: "
              f"{', '.join(ru['roles'])})", file=sys.stderr)
    if not r and x.get("decoded") is False:
        why = None if ru else given.roles(x["protocol"], x.get("pins") or {})
        # (a bus the spec names: said, never left out)
        print(f"{name}: not read{': ' + why if why else ''}", file=sys.stderr)
        _say_reads_as(x)
        return
    if not r and not split:
        return
    verdict = x.get("verdict") if "verdict" in x else (x.get("fit") or {}).get("verdict")
    head = f"{name} {verdict}" if isinstance(verdict, str) else name
    b = _body(x, split)
    if window:
        b = f"{_counts(x)} in the window" + (f"; over the part: {b}" if b else "")
    print(f"{head}:{b}" if not b or b.startswith(",") else f"{head}: {b}", file=sys.stderr)
    _say_reads_as(x)
    if not r or "frames" not in r:          # (a reading of its framing only tells no more)
        return
    us = x.get("undersampled")
    if us:
        print(f"  speed: {us['frames']} frames at a clock too fast for {us['rate_hz'] / 1e6:g} MS/s (period "
              f"{us['period_ns']:g} ns, high {us['high_ns']:g} ns, low {us['low_ns']:g} ns): a clock may fall "
              f"between samples; capture at {us['least_rate_hz'] / 1e6:g} MS/s at least, "
              f"{us['best_rate_hz'] / 1e6:g} MS/s best (docs/capturing.md §2)", file=sys.stderr)
        for g in x.get("clock_speeds", []):
            print(f"    {g['freq_hz'] / 1e6:.3g} MHz (high {g['high_ns']:g} ns, low {g['low_ns']:g} ns): "
                  f"{g['frames']} frames, ticks {g['s']}..{g['e']}" + ("" if g["rate_ok"] else ", too fast"),
                  file=sys.stderr)
    if r.get("same_sample"):
        print(f"  waveform: SDA changed in the same sample as an SCL edge {r['same_sample']} times (setup or hold "
              f"under a sample): it may read as a START or STOP that is not there; the controller's waveform, or "
              f"a rate too low for it", file=sys.stderr)
    filt = (f"; the probe's glitch filter of {r['glitch_filter_ns']} ns can lock up or oscillate on slow, noisy "
            f"edges" if r.get("glitch_filter_ns") else "")
    for s in r.get("stopped", []):
        print(f"  line: {s['line']} stopped changing at tick {s['tick']}, while the bus's other lines changed "
              f"{s['others_after']} times more (an input stuck or a line come loose{filt})", file=sys.stderr)
    osc: dict = {}
    for s in r.get("oscillating", []):
        osc.setdefault(s["line"], []).append(s)
    for line, ss in osc.items():
        span = (f"from tick {ss[0]['s']} to {ss[0]['e']}" if len(ss) == 1 else
                f"{len(ss)} times, first from tick {ss[0]['s']}")
        print(f"  line: {line} oscillates, {sum(s['changes'] for s in ss)} changes a sample or two apart, {span}"
              f"{filt}", file=sys.stderr)
    if r.get("noisy"):
        what = [f"{r['glitch_share']:.1%} of the clock's changes are glitches"] if r.get("glitch_share") else []
        what += [f"{v:.1%} of {k}'s are ringing" for k, v in (r.get("ringing_share") or {}).items() if v]
        print(f"  noise: {', '.join(what)} (read past where it could be; a reflection, a neighbouring line "
              f"picked up, or a ground far away: docs/capturing.md §3)", file=sys.stderr)


def _load_for_decoding(path, args):
    """load(), with the analog channels named by --threshold, and those that are digital signals, read as logic."""
    from .decode import _with_analog
    return _with_analog(load(path), _thresholds(getattr(args, "threshold", None)))


def survey_cmd(args) -> None:
    from . import survey
    # a recording that lost data said first (INCOMPLETE on stderr), whatever the survey makes of it
    lost = _incomplete(args.capture) if args.capture.is_file() else False
    try:
        doc = survey.survey_file(args.capture, _pins(args.pins), args.bins, args.top,
                                 (args.split or True) if args.plan else None, args.part)
    except (ValueError, FileNotFoundError, zipfile.BadZipFile) as e:
        sys.exit(f"wireskein survey: {_said(e)}")
    text = export.dumps(doc)
    if args.out:
        args.out.write_text(text, encoding="utf-8")
        print(f"{len(text)} bytes -> {args.out}", file=sys.stderr)
    print(text if args.json else "\n".join(survey.text(doc)))
    if lost:
        sys.exit(1)


class _Window(argparse.Action):
    """--window FROM TO where a command has --from and --to: both at once."""

    def __call__(self, parser, args, values, option_string=None):
        setattr(args, self.const[0], values[0])
        setattr(args, self.const[1], values[1])


def _window_too(p, start: str, end: str, type_=None) -> None:
    p.add_argument("--window", nargs=2, action=_Window, const=(start, end), type=type_, dest=argparse.SUPPRESS,
                   metavar=("FROM", "TO"), help="--from and --to at once")


def _from_to(p) -> None:
    """--from and --to where a command has --window: the same said apart (`_main` puts them together)."""
    for x in ("from", "to"):
        p.add_argument(f"--{x}", dest=f"window_{x}", type=_time, default=None, metavar="T",
                       help="--from T --to T: as --window" if x == "from" else "see --from")


def _pins(text) -> list[str] | None:
    return [x.strip() for x in text.split(",") if x.strip()] if text else None


SPLIT_HELP = ("a capture of more changes than max_edges is read in pieces cut where the lines are quiet: "
              '"off" (read whole), or KEY=VALUE,... of max_edges, search_from, gap_min, similar, min_edges, '
              "overlap_edges, noise_max, noise_share, watch=A;B, ignore=A;B, cuts=T1;T2 (wireskein.split)")
LINES = ("--pins", "--pin", "--lines")          # (the channels to read: one option by three names, in every command)
PINS_HELP = "only these channels, comma-separated (the others are dropped before anything reads them)"


def _seconds(text: str) -> float:
    """"300us", "1.5ms", "2s", "0.001" -> seconds."""
    import re
    m = re.fullmatch(r"\s*([\d.]+)\s*(ns|us|µs|ms|s)?\s*", text)
    if not m:
        raise ValueError(f"not a time: {text!r}")
    return float(m.group(1)) * {"ns": 1e-9, "us": 1e-6, "µs": 1e-6, "ms": 1e-3, "s": 1.0, None: 1.0}[m.group(2)]


def _length(text: str) -> float:
    """--duration, in seconds: as `_seconds`, and "10m" (or "10min"), "1h"."""
    import re
    m = re.fullmatch(r"\s*(\d+\.?\d*|\.\d+)\s*(m|min|h)\s*", text)
    s = float(m.group(1)) * (3600.0 if m.group(2) == "h" else 60.0) if m else _seconds(text)
    if not s:
        raise ValueError(f"--duration {text}: more than 0 is needed")
    return s


def _time(text: str) -> float:
    """A time of the command line, in seconds: a number, or one with its unit ("1.5ms", "300us")."""
    try:
        x = float(text)
    except ValueError:
        try:
            x = _seconds(text)
        except ValueError:
            x = float("nan")
    if not math.isfinite(x):
        raise argparse.ArgumentTypeError(f"not a time: {text}")
    return x


def _shift(text: str) -> float:
    """A time that may be before 0 ("-300us"), in seconds."""
    t = text.strip()
    return -_time(t[1:]) if t[:1] == "-" else _time(t.removeprefix("+"))


def annotate_cmd(args) -> None:
    from . import annotate
    hints = hint_or_saved(args.hint, args.file)
    th = _thresholds(getattr(args, "threshold", None))
    from . import _rust
    if _rust.annotates(args.file, hints, None):               # WIRESKEIN_RUST=annotate (wireskein._rust)
        doc = _rust.annotations_file(args.file, hints, None, th)
    else:
        from .decode import _with_analog
        doc = annotate.build_file(args.file, hints, lambda cap: _with_analog(cap, th))
    for r in doc["rows"]:
        bad = sum(i["level"] != "ok" for i in r["items"])
        part = f"part {r['part'] + 1}: " if "part" in r else ""
        print(f"{part}{r['name']:24s} under {r.get('near', '-'):8s} {len(r['items']):6d} items" + (f", {bad} not ok" if bad else ""))
    if not doc["rows"]:
        print("nothing decoded")
    if args.save:
        annotate.save(args.file, doc)
        print(f"saved as {annotate.ENTRY}")


def align_cmd(args) -> None:
    from . import align
    by = [n for n in ("clock", "offset", "move") if getattr(args, n) not in (None, False)]
    if by:                                                    # by the clock or by hand: no signal looked at
        n, given = f"--{by[0]}", [f"--{k}" for k in ("reference", "via", "threshold") if getattr(args, k)]
        if len(by) > 1 or given:
            raise SystemExit(_usage_error("align", f"argument {n}: not with {(given or [f'--{by[-1]}'])[0]}"))
        if not args.to:
            raise SystemExit(_usage_error("align", f"argument {n}: with --to"))
        if args.clock:
            e = align.by_clock(args.file, args.to)
        elif args.offset is not None:
            e = align.by_hand(args.file, args.to, at=args.offset)
        else:
            e = align.by_hand(args.file, args.to, by=args.move)
        print(align.said(args.file, args.to, e))
        if args.save:
            align.save_between(args.file, args.to, e)
            print(f"saved in attach/{align.NAME} (files: {Path(args.to).name})")
        return
    if not (args.reference and args.via):
        raise SystemExit(_usage_error("align", "give FILE, --reference and --via"))
    from .decode import _load as load
    cap = load(args.file)
    th = [float(v) for v in args.threshold.split(",")] if args.threshold else None
    if args.to:                                               # onto another file's ticks (spec §5.1.1)
        ref = load(args.to)
        window = _seconds(args.max_offset) * ref.rate if args.max_offset else None
        e = align.between(ref, args.reference, cap, args.via, (th if len(th) > 1 else th[0]) if th else None,
                          window, args.max_ppm)
        print(f"{args.file} onto {Path(args.to).name}: tick 0 at {e['offset_us']:+.3f} us, clock "
              f"{e['scale_ppm']:+.2f} +- {e['scale_ppm_uncertainty']:.2f} ppm, {e['matched']}/{e['overlap_edges']} "
              f"edges matched, residual {e['residual_ticks'] / ref.rate * 1e6:.3f} us")
        if args.save:
            align.save_between(args.file, args.to, e)
            print(f"saved in attach/{align.NAME} (files: {Path(args.to).name})")
        return
    if th is None:
        raise ValueError("give --threshold (the analog channel is read as logic)")
    window = _seconds(args.max_offset) * cap.rate if args.max_offset else None
    apply_to = args.apply_to.split(",") if args.apply_to else None
    a = align.find(cap, args.reference, args.via, th if len(th) > 1 else th[0], window, apply_to)
    c = a["channels"][args.via]
    print(f"{args.via} against {args.reference}: start {c['start_shift_us']:+.3f} us, "
          f"scale {c['scale_ppm']:+.1f} +- {c['scale_ppm_uncertainty']:.1f} ppm, "
          f"{c['matched']}/{c['overlap_edges']} edges matched, residual {c['residual_ticks'] / cap.rate * 1e6:.3f} us")
    if c["overlap_edges"] < 0.9 * c["edges"]:
        print(f"note: {args.reference} has edges over {c['overlap_s'] * 1e3:.3g} ms only; {c['edges'] - c['overlap_edges']} "
              f"of the {c['edges']} edges of {args.via} lie outside it (the scale comes from that span)")
    print(f"applies to: {', '.join(a['channels'])}")
    if args.save:
        align.save(args.file, a)
        print(f"saved as attach/{align.NAME}")


def _channels(logic: int, analog: int = 0) -> str:
    """How many channels, in words: "1 logic channel", "8 logic + 1 analog channels"."""
    kinds = [f"{analog} analog"] if analog else []
    if logic or not analog:
        kinds.insert(0, f"{logic} logic")
    return f"{' + '.join(kinds)} channel{'s' if logic + analog != 1 else ''}"


def _count(cap) -> str:
    kept = {t.name for t in cap.events}
    return _channels(len([c for c in cap.channels if c.name not in kept]) + len(cap.events), len(cap.analog))


def gui_cmd(args) -> None:
    from . import gui
    gui.main(args.path, args.port, not args.no_browser)


def _usage_error(cmd: str, msg: str) -> int:
    """A usage error found after parsing (argparse's form and exit code 2)."""
    print(f"usage: wireskein {cmd} ... (see wireskein {cmd} -h)\nwireskein {cmd}: error: {msg}", file=sys.stderr)
    return 2


def _volts(text: str) -> float:
    try:
        return float(text.rstrip("Vv"))
    except ValueError:
        raise argparse.ArgumentTypeError(f"invalid volts: {text!r}") from None


def _soft_trigger(args) -> dict | None:
    """--soft-trigger SPEC with its window (--pretrigger, --post or --samples in all) and --segments (0: until
    --duration) as Request.soft_trigger."""
    if not args.soft_trigger:
        return None
    from . import sources
    pre = args.pretrigger or "0"
    if args.post:
        post = args.post
    elif args.samples:
        if pre.rstrip().endswith("s"):
            raise ValueError("--soft-trigger: a --pretrigger time goes with --post (samples or a time after it)")
        n, p = sources.parse_count(args.samples), sources.parse_count(pre)
        if n <= p:
            raise ValueError("--soft-trigger: --samples in all must be more than --pretrigger")
        post = n - p
    else:
        raise ValueError("--soft-trigger: give --post (samples or a time after it) or --samples")
    count = 1 if args.segments is None else args.segments
    if count == 0 and not args.duration:
        raise ValueError("--soft-trigger with --segments 0 (until stopped): give --duration")
    if not args.duration:
        print("note: " + (f"waiting for {args.soft_trigger}" if args.soft_trigger.strip() != "end" else "taking")
              + " until Ctrl-C (--duration S: at most S seconds)", file=sys.stderr, flush=True)
    return {"spec": args.soft_trigger, "pretrigger": pre, "post": post, "count": count or None}


PRESET_NOT_WITH = ("channels", "analog", "analog_rate", "analog_samples", "rate", "samples", "trigger", "mode",
                   "segments", "duration", "glitch_filter", "on_loss", "pretrigger", "soft_trigger", "post", "arm",
                   "threshold", "keep")


def preset_settings(file, name: str | None) -> dict:
    """The form of a preset of the app's presets file ({"wireskein_presets": 1, "presets": [{"name", "settings"}]},
    exported from the capture panel): the one named, or the only one."""
    try:
        doc = json.loads(Path(file).read_text(encoding="utf-8"))
    except FileNotFoundError:
        raise ValueError(f"--preset {file}: no such file") from None
    except (OSError, ValueError) as e:
        raise ValueError(f"--preset {file}: {e}") from None
    n = doc.get("wireskein_presets") if isinstance(doc, dict) else None
    if n != 1:
        raise ValueError(f"--preset {file}: " + (f"wireskein_presets {n}" if n is not None else "no wireskein_presets"))
    ps = [x for x in doc.get("presets") or [] if isinstance(x, dict)]
    names = ", ".join(str(x.get("name")) for x in ps)
    if name is not None:
        got = next((x for x in ps if x.get("name") == name), None)
        if got is None:
            raise ValueError(f"--preset-name {name}: not in {file} (it has {names})")
    elif len(ps) == 1:
        got = ps[0]
    else:
        raise ValueError(f"--preset {file}: {len(ps)} presets ({names}): choose one with --preset-name")
    return got.get("settings") or {}


def _preset_args(args, st: dict) -> None:
    """A preset's form as capture's options (as the app's core makes its request: crates/wireskein-view
    capture::request_of); what this engine does not take from a form is refused."""
    given = [f"--{k.replace('_', '-')}" for k in PRESET_NOT_WITH if getattr(args, k) is not None]
    if given:
        raise SystemExit(_usage_error("capture", f"argument {given[0]}: not with --preset (the preset's form is used; "
                                      "give --source, -o, --note, --fast, --timeout)"))
    for key, what in (("reductions", "lines reduced"), ("soft", "a software trigger")):
        if st.get(key):
            raise ValueError(f"--preset: {what} (the Rust engine's wireskein-rs capture --preset takes it)")
    lines = [x for x in st.get("lines") or [] if x.get("on")]
    analog = [x for x in st.get("analog") or [] if x.get("on")]
    name = {x["id"]: str(x.get("name") or x["id"]).strip() for x in lines + analog}
    # the buses' lines as the core checks them (plan::problem): on the device, taken, in one bus each
    every = {x["id"] for x in st.get("lines") or []}
    seen: dict[str, str] = {}
    for b in st.get("buses") or []:
        for role, i in b.get("pins") or []:
            if i not in every:
                raise ValueError(f"{i}: the device has no such channel")
            if i not in name:
                raise ValueError(f"{i} ({role.upper()}) is not taken")
            if i in seen:
                raise ValueError(f"{i} is in two buses ({seen[i]}, {b['protocol']})")
            seen[i] = b["protocol"]
    args.source = args.source or st.get("source") or None
    if lines:
        args.channels = ",".join(f"{name[x['id']]}={x['id']}" for x in lines)
    if analog:
        args.analog = ",".join(f"{name[x['id']]}={x['id']}" for x in analog)
    rate = int(st.get("rate_hz") or 1_000_000)
    mode = st.get("mode") or "OneShot"
    modes = {"OneShot": "oneshot", "Repeat": "repeat", "Stream": "stream"}
    if mode not in modes:
        raise ValueError(f"--preset: mode {mode} (the Rust engine's wireskein-rs capture --preset takes it)")
    args.mode = modes[mode]
    length = st.get("length") or {"Samples": 100_000}
    secs = length.get("Seconds")
    samples = int(length["Samples"]) if "Samples" in length else round(max(float(secs), 0.0) * rate)
    args.rate = str(rate)
    if args.mode == "stream":
        args.duration = f"{secs if secs is not None else samples / rate:g}s"
    else:
        args.samples = str(samples)
    if args.mode == "repeat":
        args.segments = int(st.get("segments") or 2)
    t = st.get("trigger")
    if t and args.mode != "stream":
        external = t["line"] == sources.EXTERNAL and all(x["id"] != t["line"] for x in lines + analog)
        if t["line"] not in name and not external:
            raise ValueError(f"--preset: the trigger's line {t['line']} is not taken")
        volts = st.get("trigger_volts") if external or any(x["id"] == t["line"] for x in analog) else None
        args.trigger = f"{name.get(t['line'], t['line'])}:{t['kind']}" + (f":{volts}" if volts is not None else "")
        if st.get("pretrigger"):
            args.pretrigger = str(int(st["pretrigger"]))
    if st.get("threshold_v") is not None:
        args.threshold = float(st["threshold_v"])
    args.on_loss = "stop" if st.get("on_loss_stop", True) else "continue"
    for k, v in (st.get("options") or {}).items():
        if k == "arm_now":
            args.arm = "now" if v else "pretrigger"
        elif k == "timeout_s" and not args.timeout_given:
            args.timeout = float(v)
        elif k == "glitch_filter_ns":
            args.glitch_filter = int(v)
        elif k != "timeout_s":
            raise ValueError(f"--preset: the device's setting {k} (the Rust engine's wireskein-rs capture --preset "
                             f"takes it)")


def preset_entries(st: dict) -> dict:
    """The recording's entries a preset's form gives a capture (crates/wireskein-view plan::entry_files): what to
    measure as analysis hints (view/hints.json) and the pass conditions (view/conditions.json)."""
    from . import summary
    names = {x["id"]: str(x.get("name") or x["id"]).strip() for x in st.get("lines") or []}
    pins, buses = {}, []
    for b in st.get("buses") or []:
        roles = [(r, names.get(i, i)) for r, i in b.get("pins") or []]
        if not roles:
            continue
        bus = {"protocol": b["protocol"], "pins": dict(sorted(roles))}
        f = b.get("speed")
        key = {"uart": "baud", "i2c": "freq_hz", "spi": "freq_hz", "can": "bitrate"}.get(b["protocol"])
        if key and isinstance(f, (int, float)) and f > 0:
            bus["params"] = {key: round(f) if key == "baud" else float(f)}
        buses.append(bus)
        for r, line in roles:
            pins[line] = {"protocol": b["protocol"], "role": r, **({"baud": bus["params"]["baud"]}
                                                                    if key == "baud" and "params" in bus else {})}
    out = {}
    if pins:
        out["view/hints.json"] = {"format": "wireskein-view-hints/1",
                                  "hints": {"buses": buses, "pins": dict(sorted(pins.items()))}}
    c = {k: True for k in summary.CONDITIONS if (st.get("conditions") or {}).get(k)}
    if c:
        out["view/conditions.json"] = {"format": summary.CONDITIONS_FORMAT, "conditions": c}
    return out


UNTIL_STOPPED_S = 1e9            # a stream's duration that is none (wireskein-capture's soft::UNTIL_STOPPED_S)


def _capture_several(each: list) -> None:
    """`capture --source A ... -o a.wireskein --and --source B ...`: each part's device at the same time, each into a
    recording of its own, the later ones laid onto the first by this computer's clock."""
    from . import _rust
    if not _rust.built():
        raise RuntimeError("--and: devices taken together are the Rust core's, and this install has none")
    jobs: list[dict] = []
    for args in each:
        for o in ("list", "preset"):
            if getattr(args, o):
                raise SystemExit(_usage_error("capture", f"argument --{o}: not with --and"))
        if args.source and not args.output and jobs:           # beside the first, named by its kind
            first, kind = Path(jobs[0]["out"]), args.source.split(":", 1)[0]
            names = (first.with_name(f"{first.stem}.{kind}{'' if n == 1 else f'-{n}'}.wireskein")
                     for n in itertools.count(1))
            args.output = next(p for p in names if str(p) not in [j["out"] for j in jobs])
        args.together = jobs
        n = len(jobs)
        try:
            capture_cmd(args)
        except ValueError as e:
            raise ValueError(f"{args.source}: {e}") from None
        if len(jobs) == n:
            raise ValueError(f"{args.source}: taken by Python's sources, one device at a time (no --and)")
    told, stopped = _rust.capture_files(jobs)
    if stopped:
        print("note: stopped by Ctrl-C: the capture ends where it was stopped", file=sys.stderr, flush=True)
    for err, text in (line for lines, _ in told for line in lines):
        print(text, file=sys.stderr if err else sys.stdout, flush=True)
    if any(failed for _, failed in told):
        raise SystemExit(1)


def _capture_by_rust(args, request: dict, preset: dict | None) -> None:
    """The capture taken, written and said by the Rust core as `wireskein-rs capture` does (_rust.capture_file): its
    lines as it gives them; then a preset's pass conditions judged on the recording; exit 1 on lost data or a verdict
    that fails."""
    from . import _rust, _fileformat as fileformat
    if args.together is not None:                             # one of several: taken with the others (_capture_several)
        args.together.append({"source": args.source, "request": request, "out": str(args.output), "note": args.note})
        return
    lines, failed, stopped = _rust.capture_file(args.source, request, args.output, args.note, preset)
    if stopped:
        print("note: stopped by Ctrl-C: the capture ends where it was stopped", file=sys.stderr, flush=True)
    for err, text in lines:
        print(text, file=sys.stderr if err else sys.stdout, flush=True)
    judged_ng = False
    wsk = fileformat.sniff(args.output) == "wireskein"
    if preset and wsk and any((preset.get("conditions") or {}).get(k) for k in ("all_found", "no_errors", "no_loss")):
        from . import summary
        s = _summary_of_file(Path(args.output), None, "saved", None)
        print("\n".join(summary.text(s)))
        judged_ng = summary.failed(s)
    if failed or judged_ng:
        raise SystemExit(1)


# what the demo device is taken with where the options do not say: its lines by what is on them, a rate that reads them,
# a tenth of a second
DEMO = {"buses": ("channels", "TX=D0,SCL=D1,SDA=D2,SCLK=D3,MOSI=D4,MISO=D5,CS=D6,RX=D7", "10M"),
        "counter": ("channels", "D0,D1,D2,D3,D4,D5,D6,D7", "1M"),
        "analog": ("analog", "TX=A0,SCL=A1,SDA=A2,SINE=A3", "5M")}


def _demo_filled(args) -> None:
    """The demo device's options with what was not given filled in (`DEMO`), told on stderr."""
    from . import sources
    kind, _, of = args.source.partition(":")
    name, _, query = of.partition("?")
    if kind in ("scope", "meter", "readings"):
        return _scope_filled(args)
    if kind != "demo":
        return
    if (name or "counter") not in DEMO:
        raise ValueError(f"demo:{name}: the demo device's waveform is `counter`, `buses` or `analog`")
    option, lines, rate = DEMO[name or "counter"]
    filled = {}
    if args.channels is None and args.analog is None:
        there = next((int(o[6:]) for o in query.split("&") if re.fullmatch(r"lines=\d+", o)), 8)
        filled[option] = ",".join(lines.split(",")[:there])
    given_rate = args.rate or args.analog_rate
    if not given_rate:
        filled["rate"] = rate
    once = args.mode in (None, "oneshot") and args.soft_trigger is None
    if once and not (args.samples or args.analog_samples or args.duration):
        filled["samples"] = str(max(sources.parse_count(given_rate or rate) // 10, 1))
    if args.mode == "stream" and args.soft_trigger is None and not args.duration and args.together is None:
        filled["duration"] = "0.1"
    _fill(args, filled)


def _scope_filled(args) -> None:
    """An oscilloscope's or a meter's options with what was not given filled in by what it is set to, told on stderr."""
    from . import _rust
    lines = args.channels is not None or args.analog is not None
    rate = args.rate or args.analog_rate
    long = args.samples or args.analog_samples or args.duration or args.mode == "stream"
    if lines and rate and long:
        return
    s = _rust.source_settled(args.source)
    filled = {} if lines else {k: ",".join(s[k]) for k in ("channels", "analog") if s[k]}
    if not rate:
        filled["rate"] = str(s["rate_hz"])
    if not long:
        filled["samples"] = str(s["samples"])
    _fill(args, filled)


def _without_effect(args) -> None:
    """An option that what else is given leaves without effect is not passed over: the capture would not be the one
    asked for."""
    soft = args.soft_trigger is not None
    if args.mode == "stream" and not soft:
        for k in ("samples", "analog_samples"):
            if getattr(args, k) is not None:
                raise ValueError(f"--{k.replace('_', '-')}: a stream is as long as --duration says")
    if args.post is not None and not soft:
        raise ValueError("--post: with --soft-trigger")
    if args.trigger is None and not soft:
        for k in ("pretrigger", "arm"):
            if getattr(args, k) is not None:
                raise ValueError(f"--{k}: with --trigger" + (" or --soft-trigger" if k == "pretrigger" else ""))


def _fill(args, filled: dict) -> None:
    if filled:
        print("not given, so taken with " + " ".join(f"--{k} {v}" for k, v in filled.items()), file=sys.stderr)
        for k, v in filled.items():
            setattr(args, k, v)


def capture_cmd(args) -> None:
    """What is said to the device is kept as it goes (the Rust core's `report`): into the file of `--report`, or by itself
    where a device fails. An error raised carries what to say of it (`report`, a list of lines)."""
    from . import _rust
    to = next((a.report for a in [args, *(args.beside or [])] if a.report), None)
    if not _rust.built():
        if to:
            raise RuntimeError("--report: what is said to a device is kept by the Rust core, and this install has none")
        return _captured(args)
    _rust.report_begin("wireskein", sys.argv[1:], to)
    try:
        _captured(args)
    except SystemExit:
        for line in _rust.report_end():
            print(line, file=sys.stderr)
        raise
    except BaseException as e:
        e.report = _rust.report_end(str(e))
        raise
    for line in _rust.report_end():
        print(line, file=sys.stderr)


def _captured(args) -> None:
    from . import _rust, sources
    if args.beside:
        each, args.beside = [args, *args.beside], None
        return _capture_several(each)
    if args.source == "demo" and not args.list:
        args.source = "demo:"
    preset = None
    by_rust = False                  # a preset's form made into its request by the Rust core
    if args.preset and not args.list:
        args.timeout_given = args.timeout is not None
        preset = preset_settings(args.preset, args.preset_name)
        source = args.source or preset.get("source") or None
        if source and _rust.captures_file(source):
            given = [f"--{k.replace('_', '-')}" for k in PRESET_NOT_WITH if getattr(args, k) is not None]
            if given:
                raise SystemExit(_usage_error("capture", f"argument {given[0]}: not with --preset (the preset's form "
                                              "is used; give --source, -o, --note, --fast, --timeout)"))
            args.source, by_rust = source, True
        else:
            _preset_args(args, preset)
    elif args.preset_name:
        raise SystemExit(_usage_error("capture", "argument --preset-name: with --preset"))
    if args.preset is None and not args.list:
        _without_effect(args)
    if args.timeout is None:
        args.timeout = 10.0
    args.on_loss = args.on_loss or "stop"
    args.arm = args.arm or "pretrigger"
    if args.list:
        from . import _rust
        kind = args.source.split(":", 1)[0] if args.source else None
        if not _rust.built():
            raise RuntimeError("--list asks the Rust drivers, and this install has no Rust core")
        doc = _rust.source_list(kind)
        for f in doc["found"]:
            print(f"{f['source']}\t{f['label']}")
        for k, e in doc["failed"]:
            print(f"{k}: {e}", file=sys.stderr)
        return
    if not args.source or not args.output:
        raise SystemExit(_usage_error("capture", "the following arguments are required: "
                                      + ", ".join(n for n, v in (("--source", args.source), ("-o/--output", args.output))
                                                  if not v)))
    if why := _no_place(args.output, stdout=False):       # told before the probe is opened, not after the capture
        raise ValueError(why)
    kind, sep, _ = args.source.partition(":")
    if not sep:
        raise ValueError(f"{args.source}: a source is KIND:ADDRESS (oep:oep://UNIT_ID, demo:counter; "
                         "capture --list names those found)")
    if kind not in sources.BUILTIN:
        raise ValueError(f"unknown source {kind!r} (known: {', '.join(sorted(sources.BUILTIN))})")
    for opt in ("rate", "samples", "analog_rate", "analog_samples"):
        if (v := getattr(args, opt)) and not sources.parse_count(v):
            raise ValueError(f"--{opt.replace('_', '-')} {v}: more than 0 is needed")
    if by_rust:
        fast = sources.parse_fast(args.fast)
        return _capture_by_rust(args, {"channels": [], "rate_hz": 0, "timeout_s": float(args.timeout),
                                       "fast": None if fast is None else list(fast)}, preset)
    _demo_filled(args)
    logic = sources.parse_channels(args.channels or "")
    rate = args.rate or (args.analog_rate if not logic else None)        # analog only: its own rate / samples do
    samples = args.samples or (args.analog_samples if not logic else None)
    soft = _soft_trigger(args)
    mode = args.mode or ("stream" if soft else "oneshot")     # a software trigger is a stream's
    stream = mode == "stream"
    # how long, as a time: so many samples, where nothing streams
    lasts = _length(args.duration) if args.duration else None
    timed = lasts is not None and not stream and soft is None
    if timed and samples:
        raise ValueError("--duration: --samples says how long (one of the two)")
    if timed and rate:
        samples = str(max(round(lasts * sources.parse_count(rate)), 1))
    if not (logic or args.analog):
        raise ValueError("give the lines to take" + ("" if rate and samples or stream else ", --rate and --samples")
                         + ", such as --channels TX=D0,RX=D1" + ("" if stream else " --rate 1M --samples 100k"))
    if stream and soft is not None and not rate:
        raise ValueError("--soft-trigger: give --rate")
    along = stream and soft is None and args.together is not None and not args.duration    # until the others are done
    if stream and soft is None and not (rate and (args.duration or along)):
        raise ValueError("--mode stream: give --rate and --duration")
    if not stream and (not rate or not samples):
        need = "--rate" if logic else "--analog-rate (or --rate)"
        if not timed:
            need += " and --samples (or --duration)" if logic else " and --analog-samples (or --samples, --duration)"
        raise ValueError(f"give {need}")
    req = sources.Request(
        channels=logic, rate_hz=sources.parse_count(rate),
        samples=sources.parse_count(samples) if samples and soft is None else 0,
        mode=mode, duration_s=UNTIL_STOPPED_S if along else None if timed else lasts, on_loss=args.on_loss,
        segments=args.segments if soft is None else None, soft_trigger=soft,
        trigger=sources.parse_trigger(args.trigger) if args.trigger else None,
        pretrigger=sources.parse_count(args.pretrigger) if args.pretrigger and soft is None else None,
        timeout_s=args.timeout,
        arm=args.arm,
        analog=sources.parse_analog(args.analog) if args.analog else [],
        analog_rate_hz=sources.parse_count(args.analog_rate) if args.analog_rate else None,
        analog_samples=sources.parse_count(args.analog_samples) if args.analog_samples else None,
        resolution=sources.parse_resolution(args.channels or ""), fast=sources.parse_fast(args.fast), glitch_filter_ns=args.glitch_filter,
        threshold_v=args.threshold, keep=args.keep or "all")
    if req.keep == "losses" and not _rust.captures_file(args.source):
        raise ValueError(f"--keep losses: a tally is the Rust drivers' (the demo device, an OEP probe on a route the "
                         f"Rust client opens, sigrok-cli's devices): {args.source} is taken by Python's sources")
    if _rust.captures_file(args.source):         # (a stream spooled beside the output, as wireskein-rs does)
        return _capture_by_rust(args, _rust._request_doc(req), preset)
    if args.together is not None:
        return
    out = sources.capture(args.source, req, args.output)
    from . import _fileformat as fileformat
    wsk = fileformat.sniff(out) == "wireskein"
    for entry, doc in (preset_entries(preset) if preset and wsk else {}).items():
        fileformat.put(out, entry, json.dumps(doc, indent=1))
    if args.note:
        from . import _fileformat as fileformat
        if fileformat.sniff(out) == "wireskein":
            fileformat.note(out, args.note)
    from . import _fileformat as fileformat
    raw = fileformat.read_header(out) if fileformat.sniff(out) == "wireskein" else None
    if raw:                 # from the header alone: a long stream's channels are not read back to say what it holds
        chans = [c for p in raw["parts"][:1] for c in p["channels"]]
        rate, meta = float(Fraction(*raw["tick_hz"])), raw.get("meta", {})
        n_analog = sum(str(c.get("encoding", "")).startswith("analog") for c in chans)
        what = _channels(len(chans) - n_analog, n_analog)
    else:
        from .decode import _load as load
        cap = load(out)
        rate, meta, what = cap.rate, cap.meta, _count(cap)
    from .summary import fmt_rate
    n_parts = len(raw["parts"]) if raw else 1
    total = sum(p["ticks"] for p in raw["parts"]) if raw else cap.n_samples
    if n_parts > 1:
        print(f"{out}: {what}, {n_parts} parts, {total} ticks taken at {fmt_rate(rate)} ({total / rate:.6g} s)")
    else:
        print(f"{out}: {what}, {total} ticks at {fmt_rate(rate)} ({total / rate:.6g} s)")
        if raw:
            _fewer(raw, req)
    link = (meta.get("probe") or {}).get("link")
    if link:
        print("link: " + _link_line(link))
    data = (meta.get("probe") or {}).get("data")
    if data:                # format 1: what the probe sent against what the setting makes of it, and format 0
        want = data.get("expected_bytes", data.get("worst_bytes"))
        print(f"data: format {data['format']}, {data['bytes'] / 1000:.1f} KB ("
              + (f"expected {want / 1000:.1f} KB, " if want is not None else "")
              + f"format 0 {data['format0_bytes'] / 1000:.1f} KB), blocks of {data['block']} samples")
    data_rate = (meta.get("probe") or {}).get("data_rate")
    if data_rate:           # what the setting sends a second (OEP capture §3.3): the host's margin to judge
        print(f"data rate: {data_rate / 1e6:.3g} MB/s")
    asked = meta.get("requested_rate")
    if asked and abs(rate - asked) > 1e-6 * asked:   # the probe rounds to a rate it keeps (capture §3.3)
        print(f"note: the probe took {rate:.10g} Hz (asked {asked:.10g}): the nearest it keeps")
    buf = (meta.get("probe") or {}).get("stream_buffer")
    if buf and buf.get("tolerable_delay_s") is not None:
        ms = buf["tolerable_delay_s"] * 1e3
        print(f"buffer: {buf['bytes']} B on the probe: this host may pause {ms:.3g} ms before it drops"
              + (" (short: a busy host will lose data; a lower --rate or fewer channels gives more)"
                 if ms < BUFFER_WARN_MS else ""))
    st = meta.get("stream")
    if st:
        # (a stream whose link failed part way has what was taken, without its frames and read time)
        kb = st.get("bytes", 0) / 1000
        frames, read_s = st.get("frames"), st.get("read_s")
        print(f"stream: {kb:.1f} KB"
              + (f" in {frames} frames" if frames is not None else "")
              + (f" over {read_s:.2f} s" if read_s is not None else "")
              + (f" ({kb / read_s:.1f} KB/s)" if read_s else "")
              + (f"; the link failed: {st['failed']}" if st.get("failed") else ""))
    soft_meta = meta.get("soft_trigger") or ((raw or {}).get("meta") or {}).get("soft_trigger")
    if soft_meta:
        kept = soft_meta.get("kept", 0)
        print(f"soft trigger: {soft_meta.get('spec')}: {kept} window{'s' if kept != 1 else ''} kept"
              + (f" ({soft_meta['short']} cut short)" if soft_meta.get("short") else "")
              + f", {soft_meta.get('evaluated_samples', 0)} samples evaluated ({soft_meta.get('found', 0)} matches)")
        if soft_meta.get("skipped_samples") or soft_meta.get("missed"):
            print(f"note: the trigger's evaluator was slower than the stream: it skipped "
                  f"{soft_meta.get('skipped_samples', 0)} samples ({soft_meta.get('missed', 0)} triggers found too "
                  f"late); the data is whole, the search was not", file=sys.stderr)
    odd = ((raw or {}).get("meta", {}).get("repeat") or {}).get("without_trigger")
    if odd:                                      # the probe's: rearm 1 asks a trigger for every segment (capture §2.1)
        print(f"note: {len(odd)} of the {len(raw['parts'])} acquisitions came without a trigger (parts "
              f"{', '.join(map(str, odd[:8]))}{', ...' if len(odd) > 8 else ''}): the probe took them straight after "
              f"the one before", file=sys.stderr)
    judged_ng = False
    if preset and wsk and any((preset.get("conditions") or {}).get(k) for k in ("all_found", "no_errors", "no_loss")):
        # the pass conditions: the recording summarised (with what to measure as its hints) and judged
        from . import summary
        s = _summary_of_file(Path(out), None, "saved", None)
        print("\n".join(summary.text(s)))
        judged_ng = summary.failed(s)
    if raw and not raw.get("complete", True):    # a loss is a failure (wireskein-format §3.4): kept, but said and exit 1
        for line in _loss_lines(raw):
            print(line, file=sys.stderr)
        if (link or {}).get("reader") == "usb-sync":
            print("  the USB link was read one transfer at a time: pip install 'oep-client-python[usb-async]' "
                  "(queued reads ride out the host's pauses)", file=sys.stderr)
        print(f"{out}: kept what was taken; the capture failed", file=sys.stderr)
        raise SystemExit(1)
    if judged_ng:
        raise SystemExit(1)


LOSS_LINES = 3      # the first losses shown in full; the rest summed
BUFFER_WARN_MS = 5  # a stream whose probe holds less than this is said to be short of buffer


def _loss_lines(raw: dict) -> list[str]:
    """INCOMPLETE lines for a capture's losses: how many and how long in all, the first few, and the last one's
    reason when it differs (it carries the probe's counters)."""
    lost = raw.get("lost", [])
    ticks = sum(x.get("ticks", 0) for x in lost)
    taken = sum(p["ticks"] for p in raw.get("parts", []))
    head = f"INCOMPLETE: {len(lost)} loss{'es' if len(lost) != 1 else ''}"
    if ticks:
        head += f", {ticks} ticks lost against {taken} taken ({ticks / (ticks + taken) * 100:.2g} %)"
    out = [head]
    shown = lost[:LOSS_LINES] + ([lost[-1]] if len(lost) > LOSS_LINES else [])
    for x in shown:
        out.append(f"  after part {x['after_part']}: {x['reason']}" + (f" ({x['ticks']} ticks)" if x.get("ticks") else "")
                   + (", stopped there" if x.get("stopped") else ""))
    if len(lost) > LOSS_LINES + 1:
        out.insert(1 + LOSS_LINES, f"  ... {len(lost) - LOSS_LINES - 1} more")
    return out


def _incomplete(path, doc: dict | None = None) -> bool:
    """A recording that lost data said on stderr as `capture` says it (its INCOMPLETE lines: from its header, else
    from what its document says); whether it did."""
    from . import _fileformat as fileformat
    lines = []
    if fileformat.sniff(path) == "wireskein":
        raw = fileformat.read_header(path)
        if raw.get("complete") is False:
            lines = _loss_lines(raw)
    elif doc and (doc.get("capture") or {}).get("complete") is False:
        lines = _loss_lines({"lost": doc["capture"].get("lost") or [], "parts": doc.get("parts") or []})
    for line in lines:
        print(line, file=sys.stderr)
    return bool(lines)


def saved_hints(path) -> dict | None:
    """The hints a recording keeps (view/hints.json, docs/wireskein-format.md §5.6: its `hints`); None when it keeps
    none (or not of a format this version reads)."""
    try:
        with zipfile.ZipFile(path) as z:
            v = json.loads(z.read("view/hints.json"))
    except (KeyError, OSError, ValueError, zipfile.BadZipFile):
        return None
    ok = isinstance(v, dict) and v.get("format") == "wireskein-view-hints/1" and isinstance(v.get("hints"), dict)
    return v["hints"] if ok else None


def hint_or_saved(text: str | None, path) -> dict | None:
    """--hint as parse_hint reads it, or `saved`: the hints the recording keeps, none when it keeps none (said on
    stderr: the analysis goes on unnarrowed)."""
    if text != "saved":
        return parse_hint(text)
    h = saved_hints(path)
    if h is None:
        print(f"note: no saved hints in {path}", file=sys.stderr)
    return h


def _summary_of_file(target: Path, part: int | None, hint: str | None, window, thresholds: dict | None = None,
                     pins: list[str] | None = None) -> dict:
    """A recording analysed (final mode: part `part`, or the first) and summarised, with the hints `hint` (as --hint
    takes them, `saved` too); judged by the pass conditions it keeps (view/conditions.json, wireskein-format §5.12:
    the capture's form asked them), the buses to measure being those its saved hints name. pins: those channels alone."""
    from . import summary
    rec = summary.rec_of(target)
    n, k = len(rec["ticks"]), part or 0
    if k >= max(n, 1):
        raise ValueError(f"{target}: {given.no_part(k, n)}")
    hints = hint_or_saved(hint, target)
    from .decode import analyze_file
    doc = analyze_file(target, hints, "final", [], False, "protocol", window, None, None, False, thresholds or {},
                       k if n > 1 else None, None, pins, None)
    if not window:
        for m in given.not_read(doc, hints):
            print(m, file=sys.stderr)
    r = summary.recording(target.name, rec["tick_hz"], rec["ticks"][k] if rec["ticks"] else 0, n, k,
                          [c for c in (rec["channels"][k] if rec["channels"] else []) if not pins or c in pins],
                          rec["lost"])
    s = summary.of_document(r, doc)
    c = summary.saved_conditions(target)
    if c and any(c.values()):          # the pass conditions the capture's form gave it
        summary.add_conditions(s, c, summary.expected_of_hints(saved_hints(target)))
    return s


def summary_cmd(args) -> None:
    """Each a recording analysed (final mode) or a test run verified, summarised (wireskein-summary/1); of several, one
    that cannot be read is said and the others go on."""
    good = True
    for k, target in enumerate(args.target):
        if k and not args.json:
            print(flush=True)
        try:
            good &= _summary_one(target, args)
        except (ValueError, OSError, zipfile.BadZipFile) as e:
            if len(args.target) == 1 or isinstance(e, BrokenPipeError):
                raise
            print(f"wireskein summary: {e}", file=sys.stderr)
            good = False
    if not good:
        sys.exit(1)


def _summary_one(target: Path, args) -> bool:
    """One of them, printed; whether it is whole and passes."""
    from . import summary
    run = target if target.is_dir() else target.parent if target.name == "run.json" else None
    if run is not None:
        from . import verify
        s = summary.of_report(verify.verify(run))
    else:
        s = _summary_of_file(target, args.part, args.hint, args.window, _thresholds(args.threshold),
                             _pins(args.pins))
    if s.get("recording") and not s["recording"]["complete"]:
        _incomplete(target)
    print(export.dumps(s) if args.json else "\n".join(summary.text(s)))
    return not summary.failed(s, args.allow_unchecked)


def _link_line(link: dict) -> str:
    """How the probe's link went: the rate in force and the trials, the open and the read (meta.probe.link)."""
    parts = []
    if "rate" in link and not link.get("rate"):        # no serial speed here (USB, TCP): say why only
        parts.append(f"not raised ({link.get('why', 'no serial port')})")
    elif "rate" in link:
        tried = [f"{t['rate']} {t['result']}" for t in link.get("trials", []) if t["result"] != "committed"]
        parts.append(f"{link['rate']} baud" + (" (raised)" if link.get("raised") else " (the boot speed)")
                     + (f", tried {'; '.join(tried)}" if tried else "") + (f", {link['why']}" if link.get("why") else "")
                     + (f", skipped {', '.join(map(str, link['skipped']))} (failed before)" if link.get("skipped") else "")
                     + "".join(f", {d['from']} -> {d['to'] or 'the boot speed'}"
                               f" {'in its probation' if d['probation'] else 'in use'} ({d['why']})"
                               for d in link.get("step_downs", []))
                     + (f", stepped down while in use ({link['stepped_down']})"
                        if link.get("stepped_down") and not link.get("step_downs") else "")
                     + (f", retried {link['retried']} (all failed before)" if link.get("retried") else "")
                     + (", rates from what this port and probe did before" if link.get("remembered") else ""))
    parts.append(f"opened in {link['open_s']:.2f} s")
    kb = link["read_bytes"] / 1000
    rate = f" ({kb / link['read_s']:.1f} KB/s)" if link["read_s"] > 0 else ""
    parts.append(f"read {kb:.1f} KB in {link['read_s']:.2f} s{rate}")
    return ", ".join(parts)


def _fewer(raw: dict, req) -> None:
    """Say when the probe gave fewer samples than asked (its buffer limit; an early trigger, with fewer before it): easy
    to miss otherwise. From the header."""
    early, at = 0, (raw["parts"][0].get("meta") or {}).get("trigger_tick")
    if req.trigger and req.pretrigger and at is not None and at < req.pretrigger:
        early = req.pretrigger - at
        print(f"note: the trigger came early: {at} samples before it of the {req.pretrigger} asked")
    for c in raw["parts"][0]["channels"]:
        enc, n, name = c.get("encoding", ""), c.get("n", 0), c.get("name")
        if enc.startswith("analog"):
            less = -(-early * (req.analog_samples or 0) // (req.samples or 1))
            if req.analog_samples and n + less < req.analog_samples:
                print(f"note: {name}: {n} samples of the {req.analog_samples} asked (the probe's limit)")
        elif enc == "bits" and c.get("step", 1) == 1:
            if req.samples and n + early < req.samples:
                print(f"note: {name}: {n} samples of the {req.samples} asked (the probe's limit)")
        elif enc in ("bits", "events"):
            end = c.get("phase", 0) + n * c.get("step", 1)
            if req.samples and end + early < req.samples:          # kept at a coarser step: it covers fewer ticks
                print(f"note: {name}: covers {end} of the {req.samples} samples asked (the probe's limit)")


def convert_cmd(args) -> None:
    convert(args)
    kind = Path(args.output).suffix.lower()
    if kind not in (".wireskein", ".sr", ".vcd", ".csv"):
        print(f"note: {args.output} is a WireSkein file: OUT.sr, OUT.vcd or OUT.csv writes one of those")


def convert(args) -> None:
    from .decode import _load as load_file, _save as save
    from .summary import fmt_rate
    inputs = getattr(args, "inputs", None) or [args.input]
    args.input, said = inputs[0], ", ".join(map(str, inputs))
    if why := _no_place(args.output, stdout=False):
        raise ValueError(why)
    part = getattr(args, "part", None)
    every = getattr(args, "every", None)
    if every is not None and Path(args.output).suffix.lower() != ".csv":
        raise ValueError("--every: rows at an interval are a CSV's (OUT.csv)")
    from . import _fileformat as fileformat
    if Path(args.output).is_file():
        # `convert F0001CH*.CSV`, no output named: the last of the files is not written over
        from ._engine import csvtable
        with open(args.output, "rb") as f:
            head = f.read(csvtable.HEAD)
            own = fileformat.wave(head) or csvtable.looks_like(head)
            if own and not head.startswith(b"time_s,tick,"):
                raise ValueError(f"{args.output}: an instrument's file is not written over; name a new file last")
    if part is None and fileformat.sniff(args.input) == "wireskein":
        head = fileformat.read_header(args.input)
        if len(head["parts"]) > 1:
            raise ValueError(f"{args.input} has {len(head['parts'])} parts ({head['layout']}): --part K writes one of "
                             f"them (from 0); a .sr or a VCD holds one gapless run")
    t0, t1 = getattr(args, "from_s", None), getattr(args, "to_s", None)
    cap = None
    if len(inputs) > 1:
        from ._engine.csvjoin import read_joined
        cap = read_joined(inputs)
    elif fileformat.sniff(args.input) == "sr":
        from ._engine import srio
        import zipfile
        with zipfile.ZipFile(args.input) as z:
            cfg = srio.metadata(z)
            rate = srio.rate_of(cfg["device 1"], args.input)
        s0 = int(round((t0 or 0) * rate))
        s1 = int(round(t1 * rate)) if t1 is not None else None
        if Path(args.output).suffix.lower() not in (".sr", ".vcd", ".csv"):
            # straight through, a chunk at a time: any length, in a chunk's memory
            got = srio.convert_sr(args.input, args.output, s0, s1, excerpt=t0 is not None or t1 is not None,
                                  pins=_pins(getattr(args, "pins", None)))
            if got is not None:
                out, n, names, r = got
                print(f"{args.input} -> {out}: {_channels(len(names))}, {n} ticks at {fmt_rate(r)}")
                return
    if cap is None or len(inputs) > 1:
        if cap is None:
            cap = load_file(args.input, part) if part is not None else load(args.input)
        s0, s1 = 0, cap.n_samples
        if getattr(args, "pins", None):
            from .decode import only
            cap = only(cap, _pins(args.pins))
        if t0 is not None or t1 is not None:
            from .verify import _window
            s0 = int(round((t0 or 0) * cap.rate))
            s1 = min(cap.n_samples, int(round(t1 * cap.rate))) if t1 is not None else cap.n_samples
            if not 0 <= s0 < s1:
                raise ValueError(f"--from / --to: nothing between them (the recording is "
                                 f"{cap.n_samples / cap.rate:.6g} s long)")
            meta0 = dict(cap.meta)
            cap = _window(cap, s0, s1)
            cap.meta = {**meta0, "excerpt": {"from_tick": s0, "to_tick": s1}}
            if cap.meta.get("start_ns") is not None:    # the probe clock of the excerpt's own first sample
                cap.meta["start_ns"] = int(cap.meta["start_ns"] + round(Fraction(s0) / Fraction(cap.meta.get("tick_hz", cap.rate)) * 10**9))
    if cap.meta.get("extras") and (part is not None or t0 is not None or t1 is not None
                                   or getattr(args, "pins", None)):
        # the markers and annotation rows of what is written, at its ticks (wireskein-format §5.4)
        names = {c.name for c in cap.channels} | {a.name for a in cap.analog} | {t.name for t in cap.events}
        cap.meta["extras"] = fileformat.cut_extras(cap.meta["extras"], part or 0, s0, s1, names)
    meta = {k: v for k, v in cap.meta.items()
            if k not in ("file", "sr_file", "vcd_file", "isf_file", "trc_file", "saleae_file", "bin_file", "tick_hz",
                         "unitsize", "extras", "skipped_channels", "vcd_not_read")}
    if part is not None and cap.meta.get("n_parts", 1) > 1:   # one part, asked for: the others are left on purpose
        n = cap.meta["n_parts"]
        meta["from_part"] = {"part": part, "of": n, "layout": cap.meta.get("layout"),
                             "complete": cap.meta.get("complete", True)}   # the whole capture's: a failed one stays so
        lost = []
        if not cap.meta.get("complete", True):           # still a failed capture's (wireskein-format §3.4)
            lost = [{"after_part": -1, "stopped": False,
                     "reason": f"part {part} of a capture that lost data ({len(cap.meta.get('lost', []))} losses in "
                               f"all; meta.from_part)"}]
            print(f"note: {args.input} lost data (a failed capture); part {part} is written on its own and stays "
                  f"incomplete", file=sys.stderr)
        cap.meta.update(n_parts=1, part=0, lost=lost, complete=not lost)
        for k in ("n_parts", "part", "layout"):
            meta.pop(k, None)
        meta.update(lost=lost, complete=not lost)          # a .sr / VCD keeps them in wireskein's own data
    if every is not None:
        from ._engine import fileio
        from ._engine.csvio import write_csv
        fileio.refuse_if_skipped(cap, Path(args.output))
        out = write_csv(args.output, cap, every)
    else:
        out = save(args.output, cap, **meta)
    slow = [f"{c.name}/{c.step}" for c in cap.channels if c.step != 1]
    print(f"{said} -> {out}: {_count(cap)}, {cap.n_samples} ticks at {fmt_rate(cap.rate)}"
          + (f", decimated: {', '.join(slow)}" if slow else ""))
    for c in cap.meta.get("vcd_not_read", []):
        print(f"note: {c['name']} not read ({c['encoding']})")
    # (how the lines are shown, a CSV's values follow)
    left = len(set(cap.meta.get("extras") or ()) - ({"view/layout.json"} if Path(out).suffix == ".csv" else set()))
    if Path(out).suffix in (".vcd", ".csv") and left:
        print(f"note: a {Path(out).suffix[1:].upper()} has no place for attachments and notes: "
              f"{left} entries not carried")
    if Path(out).suffix == ".csv" and not cap.meta.get("complete", True):
        print("note: a CSV has no place to say that the capture lost data")


def segments(args) -> None:
    hints = hint_or_saved(args.hint, args.capture)
    from . import _rust
    if _rust.segments_runs(args.capture, hints):              # WIRESKEIN_RUST=segments (wireskein._rust)
        doc = _rust.segments_file(args.capture, hints, _thresholds(getattr(args, "threshold", None)),
                                  parse_markers(args.markers), args.results, args.events)
        if doc is None:
            sys.exit("no marker stream found (give --markers)")
        text = export.dumps(doc)
        if args.out:
            args.out.write_text(text, encoding="utf-8")
            print(f"{len(text)} bytes -> {args.out}", file=sys.stderr)
        else:
            print(text)
        return
    cap = _load_for_decoding(args.capture, args)
    from . import _engines
    _engines.python_only("segments")
    res = _engines.main(cap, hints)
    found = markers.find(res, cap, hint=parse_markers(args.markers))
    if found is None:
        sys.exit("no marker stream found (give --markers)")
    text = export.dumps(markers.describe(res, cap, found, results=args.results, with_events=args.events))
    if args.out:
        args.out.write_text(text, encoding="utf-8")
        print(f"{len(text)} bytes -> {args.out}", file=sys.stderr)
    else:
        print(text)


def _checks(text: str) -> list:
    """`verify --checks`: JSON, @FILE or FILE, an array of checks or {"checks": [...]} (run format §2.3)."""
    if not text.startswith("@") and text.strip()[:1] not in ("[", "{") and Path(text).is_file():
        text = "@" + text
    try:
        doc = json.loads(_text_of(text))
    except json.JSONDecodeError as e:
        if text.startswith("@"):
            raise ValueError(f"argument --checks: {text[1:]}: not JSON: {e}") from None
        if text.strip()[:1] not in ("[", "{"):
            raise ValueError(f"argument --checks: neither JSON nor a file: {text}") from None
        raise ValueError(f"argument --checks: not JSON: {e}") from None
    if isinstance(doc, dict) and isinstance(doc.get("checks"), list):
        doc = doc["checks"]
    if not isinstance(doc, list) or not all(isinstance(c, dict) and isinstance(c.get("kind"), str) for c in doc):
        raise ValueError('argument --checks: not a list of checks ([{"kind": ...}, ...] or {"checks": [...]})')
    return doc


def verify_cmd(args) -> None:
    from . import verify
    if args.checks is not None:                  # one capture against a list of checks: a run of its own
        if args.run.is_dir() or args.run.name == "run.json":
            args.parser.error("argument --checks: give a capture file, not a run")
        if not args.run.is_file():
            sys.exit(f"wireskein verify: {args.run}: no such file")
        from . import _fileformat as fileformat
        if args.mark and fileformat.sniff(args.run) not in ("wireskein", None):
            sys.exit(f"wireskein verify: {args.run}: --mark writes into a WireSkein file, which this is not: make one of "
                     "it first (wireskein convert)")
        try:
            checks = _checks(args.checks)
        except ValueError as e:
            sys.exit(f"wireskein verify: {_said(e)}")
        import tempfile
        with tempfile.TemporaryDirectory(prefix="wireskein-verify-") as d:
            rep = verify.as_capture(verify.verify(verify.checks_run(args.run, checks, d), mark=args.mark), args.run)
    else:
        if args.run.is_file() and args.run.name != "run.json":
            sys.exit(f"wireskein verify: {args.run} is a capture, not a run: say what to check with --checks, such as "
                     """--checks '[{"kind": "uart", "pin": "TX", "text": "ok"}]' (or a file of it)""")
        rep = verify.verify(args.run, mark=args.mark)
    if not args.log:
        rep.pop("log")
    for line in verify.lines(rep, ok=not args.quiet, notices=args.verbose):
        print(line)
    print(verify.summary_line(rep))
    if not rep["results"]:
        print("note: nothing was checked: the run has no expectations", file=sys.stderr)
    for f, text in ((args.json, lambda: verify.dumps(rep)),
                    (args.junit, lambda: verify.junit(rep, args.allow_unchecked, args.suite))):
        if f is None:
            continue
        if str(f) == "-":                                   # stdout, after the lines (as wireskein-rs)
            print(text())
        else:
            f.write_text(text(), encoding="utf-8")
    sys.exit(1 if verify.failed(rep, args.allow_unchecked) else 0)


def _stdout_closed() -> bool:
    """Whether a broken pipe is stdout's, not a device's or a child's (asked of the system: a flush after the one that
    failed says nothing)."""
    import select
    try:
        p = select.poll()
        p.register(sys.stdout.fileno(), select.POLLOUT)
        return any(ev & (select.POLLERR | select.POLLHUP) for _, ev in p.poll(0))
    except (AttributeError, OSError, ValueError):       # no poll here (Windows), no file behind it (a test's)
        return False


START = """Start here:
  wireskein FILE                    what a recording holds: its buses, how well they are read
  wireskein analyze FILE            the buses and everything on them, as JSON
  wireskein image FILE -o OUT.svg   the waveform as a picture
  wireskein gui FILE                the app, in the browser
  wireskein --help                  every command
No recording yet? The demo device makes one:
  wireskein capture --source demo:buses -o demo.wireskein"""


def _with_command(argv: list[str], commands) -> list[str]:
    """The arguments with `summary` before a file named without a command (`wireskein capture.sr`); none at all: where
    to start is said, exit 2."""
    k = 0
    while k < len(argv) and argv[k].startswith("--definitions"):
        k += 1 if "=" in argv[k] else 2
    if k >= len(argv):
        print(START, file=sys.stderr)
        sys.exit(2)
    a = argv[k]
    if a not in commands and not a.startswith("-") and (set(a) & set("./\\") or Path(a).is_file()):
        return [*argv[:k], "summary", *argv[k:]]
    if a not in commands and not a.startswith("-"):
        print(f"wireskein: error: no such command: {a!r}{given.meant(a, commands)} (choose from "
              f"{', '.join(commands)})", file=sys.stderr)
        sys.exit(2)
    return argv


def _mistyped_option(argv: list[str], commands: dict) -> None:
    """An option the command does not have, exit 2: told with the one a letter or two from it (argparse would say that
    the one meant is required), and before what it came with is taken for something else."""
    at = next((k for k, a in enumerate(argv) if a in commands), None)
    if at is None:
        return
    parser = commands[argv[at]]
    there = sorted(o for o in parser._option_string_actions if o.startswith("--"))
    for a in argv[at + 1:argv.index("--") if "--" in argv else None]:
        name = a.partition("=")[0]
        if name.startswith("--") and name not in there:
            near = given.meant(name, there)
            parser.error(f"unrecognized arguments: {name if near else a}{near}")


def main() -> None:
    """The command line. The reader of stdout gone (`wireskein analyze FILE | head`): ended quietly, with the code a
    shell gives a program SIGPIPE ends (141)."""
    try:
        try:
            _main()
        finally:
            sys.stdout.flush()
    except BrokenPipeError:
        if not _stdout_closed():
            raise
        os.dup2(os.open(os.devnull, os.O_WRONLY), sys.stdout.fileno())      # (what is left to write goes nowhere)
        sys.exit(141)


def _parser():
    """The parser, and its commands' (tools/cli_help.py writes wireskein-rs's help from them)."""
    ap = argparse.ArgumentParser(prog="wireskein")

    class Command(argparse.ArgumentParser):
        """A command's parser: an error names it in a line, without the page of its options (`-h` has them); an option
        is written whole."""

        def __init__(self, *args, **kw):
            super().__init__(*args, **{"allow_abbrev": False, **kw})

        def error(self, message: str):
            sys.exit(_usage_error(self.prog.partition(" ")[2], message))

    ap.add_argument("--version", action="version", version=f"%(prog)s {__version__}")
    ap.add_argument("--definitions", action="append", default=[], metavar="DIR", type=Path,
                    help="a definitions directory: protocols, devices/, markers/ (repeatable)")
    sub = ap.add_subparsers(dest="cmd", required=True, parser_class=Command)
    a = sub.add_parser("analyze", help="find the buses by itself and decode them, as JSON (wireskein-analysis/1)")
    a.add_argument("capture", type=Path)
    a.add_argument("--json", action="store_true", help="as JSON: as it is anyway")
    a.add_argument("--mode", choices=["final", "all", "select"], default="final",
                   help="final (default): each bus's last layer, what it says; all: every layer below it as well, with "
                        "the evidence; select: the layers --select names")
    a.add_argument("--select", nargs="*", default=[], metavar="PROTOCOL.LAYER",
                   help='the layers to give, such as i2c.transactions uart.lines "spi.*"')
    a.add_argument("--hint", default=None, help=HINT_HELP)
    a.add_argument("--alternatives", action="store_true",
                   help="give the other readings each bus's lines could have as well")
    a.add_argument("--depth", choices=["transport", "frames", "protocol", "device"], default="protocol",
                   help="how far up the interpretation goes in final mode")
    a.add_argument("--devices", nargs="*", default=None, metavar="PATTERN",
                   help='device packs to use, paths under decl/devices: "i2c/**" "i2c/sensirion/*" "!spi/**"')
    a.add_argument("--out", "-o", "--output", type=_out, default=None, help=OUT_HELP)
    a.add_argument("--threshold", action="append", metavar="NAME=V|NAME=LOW,HIGH|NAME=off|off",
                   help="read this analog channel as logic at V (repeatable; those that are digital signals are "
                        "read at a threshold found from their samples unless off)")
    a.add_argument("--window", nargs=2, type=_time, metavar=("FROM", "TO"), default=None,
                   help="only items inside this time range (e.g. 1ms 5ms; a plain number is seconds)")
    _from_to(a)
    a.add_argument("--segment", default=None, metavar="PATH",
                   help='only items inside a marker segment, e.g. "session/pwm/1kHz-25[1]" (glob; first match)')
    a.add_argument("--markers", default=None, metavar="JSON",
                   help='marker source: {"pin": "D6", "dialect": "heading"} or @FILE (default: found automatically)')
    a.add_argument("--split", default=None, help=SPLIT_HELP)
    a.add_argument("--items", type=_out, default=None,
                   help="a capture read in pieces: write the decoded items here as they are read (ndjson)")
    a.add_argument(*LINES, default=None, help=PINS_HELP)
    a.add_argument("--part", type=_part, default=None, help="only this part (from 0) of a capture in parts; needed for "
                   "--window / --segment when there are several")
    a.add_argument("--events", action="store_true",
                   help="with --segment: include text lines as events (always included in --mode all)")
    a.add_argument("--require", action="append", type=_require, default=None, metavar="PROTOCOL[(LINE,...)]",
                   help="a bus that must be found in every part read (a claim confirmed or likely, on those lines when "
                        "given); one not found is said on stderr and the exit is 1, the document written all the same "
                        "(repeatable)")
    dc = sub.add_parser("decode", help="decode the buses you name, on the lines you name, as JSON (wireskein-analysis/1)")
    dc.add_argument("capture", type=Path)
    dc.add_argument("--json", action="store_true", help="as JSON: as it is anyway")
    dc.add_argument("--spec", required=True, metavar="BUSES|JSON|FILE",
                    help="the buses, as 'i2c(SCL,SDA) uart(RX,115200) spi(clk=SCK,mosi=MOSI,cs=CS,mode=0)': lines in "
                         "the order of the protocol's roles or as ROLE=LINE, then SETTING=VALUE; or as JSON, "
                         '{"buses": [{"protocol", "pins": {role: pin}, "params"}], "lines": [...]}, @FILE or a file '
                         "path")
    dc.add_argument("--out", "-o", "--output", type=_out, default=None, help=OUT_HELP)
    dc.add_argument("--split", default=None, help=SPLIT_HELP)
    dc.add_argument("--items", type=_out, default=None,
                    help="write the decoded items to this file as they are read (one JSON object a line: bus, layer, "
                         "the item), the document giving their counts: a capture whose items are more than memory")
    dc.add_argument(*LINES, default=None, help=PINS_HELP)
    dc.add_argument("--threshold", action="append", metavar="NAME=V|NAME=LOW,HIGH",
                    help="read this analog channel as logic at V (repeatable; the spec's `thresholds`; one the spec "
                         "names is read at a threshold found from its samples otherwise)")
    sg = sub.add_parser("segments", help="the marker segment tree with per-segment activity and decoded items")
    sg.add_argument("capture", type=Path)
    sg.add_argument("--hint", default=None, help=HINT_HELP)
    sg.add_argument("--threshold", action="append", metavar="NAME=V|NAME=LOW,HIGH|NAME=off|off",
                    help="read this analog channel as logic at V (repeatable; those that are digital signals are "
                        "read at a threshold found from their samples unless off)")
    sg.add_argument("--markers", default=None, metavar="JSON",
                    help='marker source: {"pin": "D6", "dialect": "heading"} or @FILE (default: found automatically)')
    sg.add_argument("--results", action="store_true", help="include the decoded items of each segment")
    sg.add_argument("--events", action="store_true", help="include text lines (commands, responses, child markers) as events")
    sg.add_argument("--out", "-o", "--output", type=_out, default=None, help=OUT_HELP)
    vf = sub.add_parser("verify", help="check a recorded test run, or one capture (--checks), against what should be there: OK / NG")
    vf.add_argument("run", type=Path, help="run directory with run.json, or a capture file with --checks")
    vf.add_argument("--checks", default=None, metavar="JSON|FILE",
                    help='check this capture file against these checks (an array, or {"checks": [...]}; run '
                         'format 2.3): one section named after the file')
    vf.add_argument("-q", "--quiet", action="store_true", help="only the results that are not OK, and the summary line")
    vf.add_argument("--suite", default=None, metavar="NAME",
                    help="the JUnit test suite's name (default: wireskein verify and the run's own name)")
    vf.add_argument("--junit", type=_out, default=None, help="also write JUnit XML; - for stdout")
    vf.add_argument("--json", type=_out, default=None, help="write the full report (with measured values); - for stdout")
    vf.add_argument("--log", action="store_true", help="include the host log (markers, commands, replies) in --json")
    vf.add_argument("--allow-unchecked", action="store_true",
                    help="checks that could not be made (a pin not captured, ...) do not fail the run")
    vf.add_argument("-v", "--verbose", action="store_true", help="list each notice under its result")
    vf.add_argument("--mark", action="store_true",
                    help="write the notices and the changes found into the capture files' markers (for the viewer)")
    vf.set_defaults(parser=vf)
    sv = sub.add_parser("survey", help="an overview of a capture read once (any length): how each line moves, "
                                       "its stills, free-running lines, trembling ones (wireskein-survey/1)")
    sv.add_argument("capture", type=Path)
    sv.add_argument("--part", type=_part, default=None, help="the part surveyed (a capture of several parts needs it)")
    sv.add_argument(*LINES, default=None, help=PINS_HELP)
    sv.add_argument("--bins", type=_bins, default=1000, help="activity bins over the time")
    sv.add_argument("--top", type=_top, default=10, help="longest stills kept")
    sv.add_argument("--plan", action="store_true", help="also the pieces a long capture is cut into")
    sv.add_argument("--split", default=None, help="with --plan: " + SPLIT_HELP)
    sv.add_argument("--json", action="store_true", help="the document (default: lines to read)")
    sv.add_argument("--out", "-o", "--output", type=_out, default=None, help="write the document here")
    cv = sub.add_parser("convert", help="convert a capture between formats (read by content; written as .sr, VCD or CSV when OUT ends in .sr / .vcd / .csv, else WireSkein)")
    cv.add_argument("inputs", type=Path, nargs="+", metavar="input",
                    help="a recording; or CSVs saved at one time, a file a channel (an oscilloscope's), made one")
    cv.add_argument("output", type=Path, help="the file to write: its extension says the format (or -o OUT)")
    cv.add_argument(*OUTS, dest="out_last", metavar="OUT", help=argparse.SUPPRESS)      # (_out_last)
    cv.add_argument("--from", dest="from_s", type=_time, default=None,
                    help="seconds from the capture's start: write from there (an excerpt; meta.excerpt says where)")
    cv.add_argument("--to", dest="to_s", type=_time, default=None, help="seconds from the capture's start: write up to there")
    _window_too(cv, "from_s", "to_s", _time)
    cv.add_argument(*LINES, default=None, help=PINS_HELP + "; written without the others")
    cv.add_argument("--part", type=_part, default=None,
                    help="of a capture in parts (wireskein-format §3.4): write this one (from 0) on its own; .sr and "
                         "VCD hold one gapless run")
    cv.add_argument("--every", type=_time, default=None,
                    help="seconds: a CSV (OUT.csv) of a row at each such interval (rounded to whole ticks), each "
                         "line's level and value there, instead of a row where any changes")
    cp = sub.add_parser("capture", help="capture logic channels from a device into a .wireskein (sources: oep, sigrok, saleae, scope, picoscope, digilent, ikalogic, ppk2, meter, readings, demo)")
    cp.add_argument("--list", action="store_true", help="list the devices the Rust drivers see now "
                    "(SOURCE<TAB>LABEL; --source KIND narrows) and stop")
    cp.add_argument("--source", default=None, help="oep:<address> (oep://UNIT_ID[?via=usb|cdc|net|tcp:HOST:PORT|"
                         "tty:PATH], a serial port, tcp://HOST:PORT), sigrok:<driver>, saleae:[SERIAL] (Logic 2 "
                         "running, its automation on), scope:HOST[?read=held] or scope:usb (an oscilloscope, as "
                         "it is set), picoscope:[SERIAL][?A=2] (PicoSDK installed; A=2: input A takes +-2 V), "
                         "digilent:[SERIAL][?CH1=2.5] (WaveForms installed; input CH1 takes +-2.5 V), "
                         "ikalogic:[SERIAL][?at=HOST:PORT] (ScanaStudio 6 running), ppk2:[SERIAL][?source_v=3.3] "
                         "(a board's current: --analog I; 3.3: it feeds the board), meter:NAME@PORT (a multimeter, supply or load "
                         "on a serial port: xy-fz25, owon-xdm, metex-14, rd6006, ut61e, fs9721, dtm0660 or a definition of yours, ./mine.toml), "
                         "readings:tcp:HOST:PORT or readings:- (what another program sends as lines of JSON) "
                         "or demo:<options> (the demo device, no hardware)")
    cp.add_argument("--and", action="store_true", dest="and_", help="another device at the same time: after it that "
                         "one's --source and options (repeatable), into its own file (-o, else the first's name with its "
                         "kind), laid onto the first's time by this computer's clock (align shifts it after); a stream "
                         "without --duration runs until the others are done")
    cp.add_argument("--fast", default=None, help="oep: the rates a UART probe's link is raised to for reading back "
                         "(default: 1.5M / 921600 / 500000 as the client's record of this port and probe says; 0 keeps "
                         "the boot speed; RATE,RATE tries those)")
    cp.add_argument("--channels", default=None, help='logic: "NAME=ID,..." (ID: an OEP probe channel name or line label, GPIO47 / x035.scl; a sigrok channel) or "ID,..."; '
                         'NAME=ID/MODE:D reduces a line over intervals of D samples (OEP capture format 1): '
                         'sample (every Dth), any_high, any_low, change_latch - e.g. CS=5/any_low:8')
    cp.add_argument("--analog", default=None, help='analog: "NAME=ID[@FRONTEND],..." (FRONTEND: the input range number, OEP)')
    cp.add_argument("--analog-rate", default=None, help="analog samples per second (default: --rate)")
    cp.add_argument("--analog-samples", default=None, help="default: as long as the logic capture")
    cp.add_argument("--rate", default=None, help="logic samples per second, e.g. 20M, 500k (analog too unless --analog-rate)")
    cp.add_argument("--samples", default=None, help="logic samples, e.g. 1M, 200000 (analog only: --analog-samples does)")
    cp.add_argument("--trigger", default=None, help="NAME:rise|fall|both|high|low on a logic channel, or "
                    "NAME:rise|fall|high|low:VOLTS on an analog one (crossing or staying beyond it), or "
                    "EXT:rise|fall[:VOLTS] on the device's own trigger input, where it has one; with analog channels "
                    "every track is cut on the one event (OEP capture-group trigger source). Default: start at once")
    cp.add_argument("--mode", choices=("oneshot", "stream", "repeat"), default=None,
                    help="oneshot (--samples or --duration, in the probe's memory), stream (--duration, sent as it is taken: "
                         "longer than the probe's memory; logic channels started at once) or repeat (--segments "
                         "acquisitions of --samples or --duration: with --trigger one per trigger, into one file as its parts); "
                         "default oneshot, stream with --soft-trigger")
    cp.add_argument("--segments", type=int, default=None,
                    help="repeat: how many acquisitions; --soft-trigger: how many windows (default 1; 0: until "
                         "--duration)")
    cp.add_argument("--soft-trigger", default=None, metavar="SPEC",
                    help="a stream's trigger decided on the host, for a device that streams (the Rust drivers): "
                         "a pattern 'A=rise,B=1', a width 'A=fall,pulse(A)>10us', stages 'A=rise; B=fall,within=5us', "
                         "a decoded value 'uart(RX,115200)=0x55', 'i2c(SCL,SDA)=0x50/w', 'spi(CLK,MOSI,CS)=0xa5'; "
                         "only the windows around it are kept (docs/capturing.md)")
    cp.add_argument("--post", default=None, help="--soft-trigger: samples (or a time, 1ms) kept after each trigger")
    cp.add_argument("--duration", default=None,
                    help="how long, e.g. 500ms, 2s, 10m, 1h (instead of --samples, at the rate; with --mode stream as "
                         "long as the disk has room; with --soft-trigger at most this long)")
    cp.add_argument("--glitch-filter", type=int, default=None, metavar="NS",
                    help="oep: the probe drops pulses shorter than NS on every logic line (steadier reading; spikes "
                         "under it are not seen, so not judged: the width used goes to meta.probe.glitch_filter_ns); "
                         "a probe takes only the widths it has (a P4 / P4X: 25), another is refused when the "
                         "acquisition is configured")
    cp.add_argument("--on-loss", choices=("stop", "continue"), default=None,
                    help="stream: when the probe drops data, stop there (default) or go on to the end; either way "
                         "what was taken is kept and the capture fails (exit 1)")
    cp.add_argument("--keep", choices=("all", "losses"), default=None,
                    help="stream: keep every line's samples (default), or only the tally of what came and what was "
                         "lost - each loss's place, length and cause, the link's counts - as JSON in -o (.json), "
                         "nothing written to disk while it runs (the Rust drivers; docs/interface.md)")
    cp.add_argument("--pretrigger", default=None,
                    help="samples kept before the trigger (with --soft-trigger: or a time, 20us)")
    cp.add_argument("--arm", choices=("pretrigger", "now"), default=None,
                    help="look for the trigger once the pretrigger is there (default: always that many samples before "
                         "it) or at once (an early trigger leaves fewer; OEP trigger_opts arm 0)")
    cp.add_argument("--timeout", type=float, default=None, help="seconds to wait for the capture (default 10)")
    cp.add_argument("--preset", default=None, metavar="FILE",
                    help="capture as a preset of the app's presets file says (its device unless --source, its lines, "
                         "rate, length, mode and trigger; what to measure and the pass conditions kept in the "
                         "recording and judged, exit 1 when they fail: docs/app.md §3.3)")
    cp.add_argument("--preset-name", default=None, metavar="NAME",
                    help="--preset: the preset of that name (needed when the file has more than one)")
    cp.add_argument("--note", default=None, help="a note stored with the capture")
    cp.add_argument("--report", type=Path, default=None, metavar="FILE.zip",
                    help="write what was said to the device, and all it answered, whatever the capture ends in: for a "
                         "device that cannot be used, or gives what is not so (docs/device-report.md); with --list too")
    cp.add_argument("--threshold", type=_volts, default=None, metavar="VOLTS",
                    help="the logic threshold, for a device that sets one (the Rust drivers; e.g. 1.4 or 1.4V)")
    cp.add_argument("-o", "--output", "--out", type=Path, default=None, help="OUT.wireskein (or OUT.sr)")
    gp = sub.add_parser("gui", help="show recordings in the web app, in the browser (a local server, 127.0.0.1 only)")
    gp.add_argument("path", type=Path, nargs="?", default=Path("."), help="a recording (.wireskein, .sr, .vcd), a run's directory (its first capture) or a directory to list (default: .)")
    gp.add_argument("--port", type=int, default=0, help="default: any free port")
    gp.add_argument("--no-browser", action="store_true", help="only print the URL")
    mc = sub.add_parser("mcp", help="an MCP server on stdio for AI agents: the desktop app's automation API "
                        "(wireskein-gui --listen) and analyze / decode without it")
    from .mcp import add_arguments as _mcp_arguments
    _mcp_arguments(mc)
    st = sub.add_parser("states", help="each logic line as its stretches (levels, waves) and the odd pulses between them")
    st.add_argument("file", type=Path, help="a capture, or a run directory (with --section)")
    st.add_argument("--section", default=None,
                    help="a run's segments by path (a glob, e.g. 'pwm*/value=*'): each on the capture that holds it")
    st.add_argument("--pin", "--pins", "--lines", dest="pin", action="append", default=None,
                    help="only these channels, comma-separated (repeatable)")
    st.add_argument("--part", type=_part, default=None, help="only this part (from 0)")
    st.add_argument("--tol", type=float, default=0.02, help="pulses alike within this share of the period (default 0.02)")
    st.add_argument("--min-periods", type=int, default=3, help="periods that make a wave (default 3)")
    st.add_argument("--max-odd", type=int, default=3,
                    help="odd pulses in a row kept one by one up to this many, more as one stretch of activity "
                         "(0: always one by one; default 3)")
    st.add_argument("--threshold", action="append", metavar="NAME=V|NAME=LOW,HIGH|NAME=off|off",
                    help="read this analog channel of a capture as logic at V (repeatable; those that are digital "
                         "signals are read at a threshold found from their samples unless off)")
    st.add_argument("--json", action="store_true", help="the stretches as JSON")
    ms = sub.add_parser("measure", help="each line's pulses and voltages; or the measurements set up in the app and kept "
                                        "in a recording (or given by --setup), worked out and held to their limits; "
                                        "exit 1 on one outside")
    ms.add_argument("file", type=Path, help="a recording, or a run's directory (each of its sections)")
    ms.add_argument("--part", type=_part, default=0, help="the part (from 0)")
    ms.add_argument("--sections", action="store_true",
                    help="each section the recording keeps (verify/verdicts.json, written by verify --mark) as a window")
    ms.add_argument("--section", default=None, metavar="GLOB",
                    help="only the sections whose path matches (a glob, e.g. 'pwm*/value=*'; by section by itself)")
    ms.add_argument("--from", dest="start", type=_time, default=None,
                    help="the window's start, seconds (by section: from each section's start)")
    ms.add_argument("--to", dest="end", type=_time, default=None,
                    help="the window's end, seconds (by section: from each section's start, cut at its end)")
    _window_too(ms, "start", "end", _time)
    ms.add_argument("--measures", action="append", default=None, metavar="FILE.py",
                    help="a file of Python's functions for the items of provider python (repeatable; "
                         "else WIRESKEIN_MEASURES)")
    ms.add_argument("--json", action="store_true", help="as JSON (wireskein-measures/1)")
    ms.add_argument("--all", action="store_true", help="the whole table too (JSON)")
    ms.add_argument("--setup", type=Path, default=None, metavar="FILE",
                    help="the items, quantities and limits of this wireskein-view-measures/1 file in place of the "
                         "recording's view/measures.json (as unzip -p FILE view/measures.json gives it)")
    ms.add_argument("--save", action="store_true", help="write the --setup into the recording (view/measures.json)")
    ms.set_defaults(parser=ms)
    ms.add_argument("--out", "-o", "--output", type=_out, default=None, help="write it to this file")
    im = sub.add_parser("image", help="a recording's waveform alone as a picture (SVG): the ruler, the lanes, the "
                                      "buses read; in color on white or black, or black and greys for print")
    im.set_defaults(parser=im)
    im.add_argument("file", type=Path)
    im.add_argument("out", type=_out, metavar="OUT.svg", help="the file to write, - for stdout (or -o OUT.svg)")
    im.add_argument(*OUTS, dest="out_last", metavar="OUT.svg", help=argparse.SUPPRESS)  # (_out_last)
    im.add_argument("--part", type=_part, default=0, help="the part (from 0)")
    im.add_argument("--from", dest="start", default=None, metavar="T", help="from this time (1.5ms; default: the start)")
    im.add_argument("--to", dest="end", default=None, metavar="T", help="to this time (default: the end)")
    _window_too(im, "start", "end")
    im.add_argument("--lines", "--pins", "--pin", default=None, metavar="D0,D1", help="only these channels, in this order")
    im.add_argument("--plain", action="store_true", help="the lines alone, no bus read")
    im.add_argument("--theme", choices=("light", "dark", "mono", "auto"), default="light",
                    help="color on white, color on black, black and greys on white (print), or as the reader's "
                         "system (default: light)")
    im.add_argument("--width", type=_px, default=1000.0, help="px (default: 1000)")
    im.add_argument("--height", type=_px, default=None, help="px (default: as tall as its lanes)")
    im.add_argument("--lang", choices=("en", "ja"), default="en", help="the language of the words in it (default: en)")
    sm = sub.add_parser("summary", help="a recording's or a test run's summary (wireskein-summary/1): the recording, "
                                        "the buses found, how well they read, the verdict; exit 1 on lost data or a "
                                        "verdict that fails")
    sm.add_argument("target", type=Path, nargs="+", help="a recording, or a run's directory (its verdict); several "
                                                         "are read one after another")
    sm.add_argument("--json", action="store_true", help="the document, one a line for each target (default: lines "
                                                        "to read)")
    sm.add_argument("--part", type=_part, default=None, help="the part (from 0) of a recording in parts (default: 0)")
    sm.add_argument("--window", nargs=2, type=_time, metavar=("FROM", "TO"), default=None,
                    help="only the items inside this time range of the part")
    _from_to(sm)
    sm.add_argument(*LINES, default=None, help=PINS_HELP)
    sm.add_argument("--hint", default=None, help=HINT_HELP)
    sm.add_argument("--threshold", action="append", metavar="NAME=V|NAME=LOW,HIGH|NAME=off|off",
                    help="read this analog channel as logic at V (repeatable; those that are digital signals are "
                         "read at a threshold found from their samples unless off)")
    sm.add_argument("--allow-unchecked", action="store_true", help="a run's checks not made do not fail it")
    inf = sub.add_parser("info", help="what a WireSkein file holds: channels, rates, metadata, attachments, notes")
    inf.add_argument("file", type=Path)
    nt = sub.add_parser("note", help="append a note to a WireSkein file (its log is append-only)")
    nt.add_argument("file", type=Path)
    nt.add_argument("text")
    nt.add_argument("--json", action="store_true", help="TEXT is JSON, stored as such")
    nt.add_argument("--kind", default=None, help="a label stored with the note (e.g. analysis, setup)")
    at = sub.add_parser("attach", help="store a free-form file in a WireSkein file as attach/NAME")
    at.add_argument("file", type=Path)
    at.add_argument("name", help="the name it is kept under: attach/NAME; or a file alone, kept under its own")
    at.add_argument("src", type=Path, nargs="?", default=None, help="the file to store (or --text)")
    at.add_argument("--text", default=None, help="store this text, in place of a file")
    at.add_argument("--replace", action="store_true", help="in place of what is kept under the name now")
    an = sub.add_parser("annotate", help="decoding results as rows for the viewer (decode/annotations.json)")
    an.add_argument("file", type=Path)
    an.add_argument("--save", action="store_true", help="store them in the file")
    an.add_argument("--hint", default=None, help="as for analyze")
    an.add_argument("--threshold", action="append", metavar="NAME=V|NAME=LOW,HIGH|NAME=off|off",
                    help="read this analog channel as logic at V (repeatable; those that are digital signals are "
                        "read at a threshold found from their samples unless off)")
    al = sub.add_parser("align", help="align analog tracks to the logic ticks by a signal on both (attach/alignment.json)")
    al.add_argument("file", type=Path)
    al.add_argument("--to", default=None, help="another WireSkein file to align this one onto (its --reference)")
    al.add_argument("--reference", default=None, help="the logic channel (of --to, when given)")
    al.add_argument("--via", default=None, help="this file's channel with the same signal")
    al.add_argument("--clock", action="store_true", help="with --to: by this computer's clock, when both were taken")
    al.add_argument("--offset", type=_shift, default=None, metavar="TIME",
                    help="with --to: by hand, this file's start at this time of the other's (1.25ms, -300us)")
    al.add_argument("--move", type=_shift, default=None, metavar="TIME",
                    help="with --to: by hand, so much later than it is now (-300us: earlier)")
    al.add_argument("--threshold", default=None, help="volts for an analog --via: V, or LOW,HIGH for hysteresis")
    al.add_argument("--max-ppm", type=float, default=200, help="with --to: how far the two clocks may differ")
    al.add_argument("--max-offset", default=None,
                    help="how far off the start may be (e.g. 300us; a plain number is seconds; default from the probe)")
    al.add_argument("--apply-to", default=None, help="analog channels that get the result (default: all)")
    al.add_argument("--save", action="store_true", help="store it in the file as attach/alignment.json")
    return ap, sub


def _beside(argv: list[str]) -> list[list[str]]:
    """`capture A ... --and B ...` as the command lines of its devices, each `capture` with its own options."""
    k = argv.index("capture") + 1 if "capture" in argv else len(argv)
    if "--and" not in argv[k:]:
        return [argv]
    out: list[list[str]] = [[]]
    for a in argv[k:]:
        if a == "--and":
            out.append([])
        else:
            out[-1].append(a)
    return [[*argv[:k], *one] for one in out]


def _shifts_joined(argv: list[str]) -> list[str]:
    """`align --move -300us` as `--move=-300us`: argparse takes a value that starts with - for an option."""
    if "align" not in argv:
        return argv
    out: list[str] = []
    for a in argv:
        if out and out[-1] in ("--move", "--offset") and re.match(r"-[\d.]", a):
            out[-1] += "=" + a
        else:
            out.append(a)
    return out


def _out_last(argv: list[str]) -> list[str]:
    """convert and image take the file to write last (`convert IN OUT`) or as -o OUT, wherever it stands: the second as
    the first. An -o without its file is left for the parser to tell."""
    k = 0
    while k < len(argv) and argv[k].startswith("--definitions"):
        k += 1 if "=" in argv[k] else 2
    if argv[k:k + 1] not in (["convert"], ["image"]):
        return argv
    rest, out = [], []
    it = iter(range(k + 1, len(argv)))
    for i in it:
        name, eq, value = argv[i].partition("=")
        if name in OUTS and eq:
            out = [value]
        elif argv[i] in OUTS and i + 1 < len(argv) and (argv[i + 1] == "-" or not argv[i + 1].startswith("-")):
            out = [argv[next(it)]]
        else:
            rest.append(argv[i])
    return [*argv[:k + 1], *rest, *out]


def _main() -> None:
    ap, sub = _parser()
    argv = _with_command(sys.argv[1:], sub.choices)
    _mistyped_option(argv, sub.choices)
    argv = _shifts_joined(_out_last(argv))
    first, *others = _beside(argv)
    args, extra = ap.parse_known_args(first)
    if args.cmd == "capture":
        args.together, args.beside = None, []
        for a in others:
            other, more = ap.parse_known_args(a)
            other.together, other.beside = None, []
            args.beside.append(other)
            extra += more
    if extra:
        # said by the subcommand's parser, as every other usage error: "wireskein CMD: error: ..." (interface §3)
        sub.choices[args.cmd].error(f"unrecognized arguments: {' '.join(extra)}")
    if args.definitions:
        # through the environment, so the worker processes of a split read (--split workers=N) add them too
        key = "WIRESKEIN_DEFINITIONS"
        os.environ[key] = os.pathsep.join([*filter(None, os.environ.get(key, "").split(os.pathsep)),
                                           *(str(d) for d in args.definitions)])
        from . import plugins
        try:
            plugins.load_environment()
        except ValueError as e:
            sys.exit(f"wireskein: {e}")
    a, b = getattr(args, "window_from", None), getattr(args, "window_to", None)
    if a is not None and b is None:
        sub.choices[args.cmd].error("argument --from: needs --to too (or --window FROM TO)")
    if b is not None:
        args.window = [a or 0.0, b]
    if (w := getattr(args, "window", None)) and w[1] <= w[0]:
        sub.choices[args.cmd].error(f"argument --window: its end is not after its start: {w[0]:g} {w[1]:g}")
    if why := _over_input(args):
        sub.choices[args.cmd].error(why)
    if args.cmd in ("analyze", "decode", "segments", "survey", "measure") and str(args.out) == "-":
        args.out = None                                 # stdout, where the document goes without it
        if args.cmd == "survey":                        # (its lines to read do)
            args.json = True
    if args.cmd == "mcp":
        from . import mcp
        return mcp.main(args=args)
    files = {"survey": survey_cmd, "info": info, "note": note_cmd, "attach": attach_cmd, "convert": convert_cmd, "capture": capture_cmd,
             "gui": gui_cmd, "align": align_cmd, "annotate": annotate_cmd, "states": states_cmd,
             "measure": measure_cmd, "image": image_cmd, "summary": summary_cmd}
    if args.cmd in files:
        try:
            return files[args.cmd](args)
        except (ValueError, OSError, KeyError, RuntimeError, TimeoutError,
                zipfile.BadZipFile, *_probe_errors()) as e:
            if isinstance(e, BrokenPipeError) and _stdout_closed():
                raise
            what = "" if type(e) in (ValueError, FileNotFoundError, zipfile.BadZipFile) or isinstance(e, zipfile.BadZipFile) \
                else f"{type(e).__name__}: "
            sys.exit("\n".join([f"wireskein {args.cmd}: {what}{_said(e)}", *getattr(e, "report", [])]))
    if args.cmd == "segments":
        try:
            return segments(args)
        except (ValueError, FileNotFoundError, zipfile.BadZipFile) as e:
            sys.exit(f"wireskein segments: {_said(e)}")
    if args.cmd == "verify":
        try:
            return verify_cmd(args)
        except (ValueError, FileNotFoundError, NotADirectoryError, zipfile.BadZipFile) as e:
            sys.exit(f"wireskein verify: {_said(e)}")
    if args.cmd == "decode":
        return decode_cmd(args)

    from .decode import analyze_file
    try:
        hints = hint_or_saved(args.hint, args.capture) if args.hint else None
        given.lines(hints, args.capture)
        if args.devices is not None:
            hints = (hints or {}) | {"devices": args.devices}
        given.devices(hints)
        given.select(args.select or [])
        doc = analyze_file(args.capture, hints, args.mode, args.select, args.alternatives, args.depth, args.window,
                           args.segment, parse_markers(args.markers), args.events,
                           _thresholds(getattr(args, "threshold", None)), args.part, args.split, _pins(args.pins),
                           args.items)
    except (ValueError, FileNotFoundError, zipfile.BadZipFile) as e:
        sys.exit(f"wireskein analyze: {_said(e)}")
    lost = _incomplete(args.capture, doc)
    _warn(doc, "claims")
    if not (args.window or args.segment or args.select):
        for m in given.not_read(doc, hints):
            print(m, file=sys.stderr)
    missing = _missing(doc, args.require or [])
    for m in missing:
        print(m, file=sys.stderr)
    text = export.dumps(doc)
    if args.out:
        args.out.write_text(text, encoding="utf-8")
        print(f"{len(text)} bytes -> {args.out}", file=sys.stderr)
    else:
        print(text)
    if lost or missing:          # data lost, a bus required not found: the document written all the same, exit 1
        sys.exit(1)


if __name__ == "__main__":
    main()
