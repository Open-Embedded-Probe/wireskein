"""Capturing from a device into a .wireskein (logic channels).

A source turns a Request (channel names and the device's channel ids, rate,
samples, trigger) into a Result (tick clock, fileformat.Channels, metadata). The
built-in sources:

    oep:<address>     an OEP probe through oep-client-python (pip install "wireskein[oep]"); <address> as oep-client
                      opens it: oep://UNIT_ID[?via=ROUTE], a serial port, tcp://HOST:PORT
    sigrok:<driver>   a device sigrok supports, through sigrok-cli (e.g. sigrok:fx2lafw, sigrok:demo,
                      sigrok:dreamsourcelab-dslogic:conn=1.6)
    saleae:[SERIAL]   a Saleae logic analyzer through Logic 2 with its automation server on (docs/devices.md §7;
                      the Rust core's)
    scope:HOST        an oscilloscope on the network (on USB: scope:usb), as it is set (docs/devices.md §8; the Rust
                      core's)
    picoscope:[SERIAL] a PicoScope 2000 / 3000 / 4000 / 5000 / 6000 through PicoSDK, the maker's library, installed here
                      (docs/devices.md §9; the Rust core's)
    digilent:[SERIAL] a Digilent Analog Discovery, Digital Discovery or ADP through WaveForms, installed here
    ikalogic:[SERIAL] an Ikalogic SP209 / SP259 / SP1000G / SQ through ScanaStudio 6, running here
    ppk2:[SERIAL]     a Nordic Power Profiler Kit II: a board's current, and eight lines beside it
                      (docs/devices.md §12; the Rust core's)
    meter:NAME@PORT   a multimeter, bench supply or electronic load on a serial port, by its definition
                      (docs/devices.md §13; the Rust core's)
    readings:tcp:HOST:PORT  what another program sends as lines of JSON (readings:-: by standard input;
                      docs/extending.md §7; the Rust core's)
    demo:<options>    the demo device: a counter (or demo:buses: UART, I2C and SPI) sent as packed samples, with no hardware (wireskein-capture's demo,
                      so it needs the Rust core, wireskein._core, built into the wheel), e.g. demo:counter?lines=16,
                      demo:?type=memory (docs/devices.md)

The source's kind (before the first ":") chooses its module; with WIRESKEIN_RUST=capture a kind with a Rust driver
(oep) is captured by it (wireskein._rust.source_capture).

    from wireskein import sources
    req = sources.Request([("SDA", "GPIO47"), ("SCL", "x035.scl")], rate_hz=20_000_000, samples=200_000)
    sources.capture("oep:/dev/ttyACM0", req, "i2c.wireskein")

Several devices at the same time: `capture_together`.
"""

from __future__ import annotations

import importlib
import re
from dataclasses import dataclass, field
from fractions import Fraction
from pathlib import Path

from .. import _fileformat as fileformat

__all__ = ["Request", "Result", "capture", "run"]

BUILTIN = {"oep": "wireskein.sources.oep", "sigrok": "wireskein.sources.sigrok", "demo": "wireskein.sources.demo",
           "saleae": "wireskein.sources.saleae", "scope": "wireskein.sources.scope",
           "picoscope": "wireskein.sources.picoscope", "digilent": "wireskein.sources.digilent",
           "ikalogic": "wireskein.sources.ikalogic", "ppk2": "wireskein.sources.ppk2",
           "meter": "wireskein.sources.meter", "readings": "wireskein.sources.readings"}
TRIGGERS = ("rise", "fall", "both", "high", "low")
ANALOG_TRIGGERS = ("rise", "fall", "high", "low")   # crossing up / down, staying above / below a voltage
EXTERNAL = "EXT"                             # a trigger on the input a device keeps for it alone: not a channel
EXTERNAL_TRIGGERS = ("rise", "fall")


REDUCTIONS = ("sample", "any_high", "any_low", "change_latch")   # a logic line over intervals of D samples

UNTIL_THE_OTHERS = 1e9       # capture_together: a stream's duration_s that ends when the other devices are done


@dataclass
class Request:
    channels: list[tuple[str, str]]          # logic: (name to record, the device's channel id), in this order
    rate_hz: int                             # logic samples per second asked for (the device may answer another)
    samples: int
    trigger: tuple | None = None             # (logic channel, one of TRIGGERS) or (analog channel, rise / fall / high /
                                             # low, volts); None: start at once
    pretrigger: int | None = None            # samples kept before the trigger
    arm: str = "pretrigger"                  # when the trigger is looked for: "pretrigger" (once it is there: the
                                             # samples before the trigger are always that many) or "now" (at once:
                                             # an early trigger leaves fewer)
    timeout_s: float = 10.0                  # seconds to wait for the capture to finish
    analog: list[tuple[str, str, int | None]] = field(default_factory=list)   # (name, channel id, input range / frontend)
    analog_rate_hz: int | None = None        # analog samples per second (default: the source's choice or `rate_hz`)
    analog_samples: int | None = None        # default: as long as the logic capture
    # logic channels reduced over intervals of D samples (OEP capture's format 1): name -> (mode, D), D 2 or more;
    # mode "sample" (each interval's first sample), "any_high" (1 when it had a 1), "any_low" (0 when it had a 0),
    # "change_latch" (its last level and whether it changed). Lines not named are kept as every sample
    resolution: dict[str, tuple[str, int]] = field(default_factory=dict)
    mode: str = "oneshot"                    # "oneshot" (samples, in the probe's memory), "stream" (for duration_s
    duration_s: float | None = None          # seconds, sent as it is taken: longer than the probe's memory) or "repeat"
    segments: int | None = None              # (`segments` acquisitions of `samples` each, read and released as they
                                             # come: with a trigger, one per trigger - layout "segments"; without, run
                                             # on - a timeline)
    on_loss: str = "stop"                    # stream: "stop" at the first loss (the default), or "continue" to the end;
                                             # either way a loss makes the capture a failure (wireskein-format §3.4)
    spool_dir: str | None = None             # stream: where its channels are put together on disk while it runs
                                             # (capture() puts them by the output; not /tmp, which may be memory)
    fast: list[int] | None = None            # oep: the rates a UART probe's link is raised to for reading back (None: the
                                             # client's record of this port and probe; []: keep the boot speed)
    glitch_filter_ns: int | None = None      # oep: the probe's glitch filter on every logic line: pulses shorter than
                                             # this dropped (the width it used: meta.probe.glitch_filter_ns)
    threshold_v: float | None = None         # the logic threshold in volts, for a device that sets one (the Rust
                                             # drivers; meta.probe.threshold_v)
    soft_trigger: dict | None = None         # stream: a trigger the host decides (the Rust drivers of a device that
                                             # streams): {"spec": "A=rise,B=1", "pretrigger": N or "20us", "post": N
                                             # or "1ms", "count": N or None (until duration_s or a stop)}; only the
                                             # windows around its triggers are kept, each a part (layout "segments");
                                             # duration_s then the longest it runs (docs/capturing.md)
    keep: str = "all"                        # stream: what is kept - "all" (every line's samples, a recording) or
                                             # "losses" (only the tally of what came and what was lost, nothing on
                                             # disk: capture() writes its JSON; the Rust drivers, docs/interface.md)

    def __post_init__(self):
        names = [n for n, _ in self.channels] + [n for n, *_ in self.analog]
        if not names:
            raise ValueError("no channels to take: name at least one")
        twice = next((n for i, n in enumerate(names) if n in names[:i]), None)
        if twice is not None:
            raise ValueError(f"two channels have the name {twice}: each needs its own")
        if self.trigger is not None:
            name, kind, *volts = self.trigger
            if name in [n for n, *_ in self.analog]:
                if kind not in ANALOG_TRIGGERS or len(volts) != 1:
                    raise ValueError(f"trigger {name}:{kind}: an analog channel takes {'/'.join(ANALOG_TRIGGERS)} and "
                                     f"the volts it crosses or stays beyond ({name}:fall:2.9)")
            elif name == EXTERNAL and name not in names:
                if kind not in EXTERNAL_TRIGGERS:
                    raise ValueError(f"trigger {name}:{kind}: the external trigger input takes "
                                     f"{'/'.join(EXTERNAL_TRIGGERS)}")
            elif name not in [n for n, _ in self.channels]:
                raise ValueError(f"trigger {name}:{kind}: no channel {name} is captured (those that are: {', '.join(names)})")
            elif kind not in TRIGGERS:
                raise ValueError(f"trigger {name}:{kind}: no such kind (one of {', '.join(TRIGGERS)})")
            elif volts:
                raise ValueError(f"trigger {name}:{kind}: volts are for an analog channel only")
        if self.mode not in ("oneshot", "stream", "repeat") or self.on_loss not in ("stop", "continue"):
            raise ValueError(f"mode {self.mode!r} / on_loss {self.on_loss!r}: oneshot, stream or repeat / stop or continue")
        if self.mode == "repeat":
            if not (self.segments and self.segments >= 1) or not self.samples:
                raise ValueError("repeat needs samples and segments (how many acquisitions, 1 or more)")
        elif self.segments is not None:
            raise ValueError("segments is for repeat only")
        if self.soft_trigger is not None:
            if self.mode != "stream":
                raise ValueError("a software trigger is for a stream (mode stream): the host reads every sample")
            if self.trigger is not None or self.analog:
                raise ValueError("a software trigger: logic lines, and not with the device's own trigger")
            if not isinstance(self.soft_trigger, dict) or not self.soft_trigger.get("spec"):
                raise ValueError("soft_trigger: {'spec': ..., 'pretrigger': ..., 'post': ..., 'count': ...}")
            if self.soft_trigger.get("count") is None and not self.duration_s:
                raise ValueError("a software trigger until stopped (count None): give duration_s")
        elif self.mode == "stream" and not (self.duration_s and self.duration_s > 0):
            raise ValueError("a stream needs a duration (seconds)")
        if self.keep not in ("all", "losses"):
            raise ValueError(f"keep {self.keep!r}: all or losses")
        if self.keep == "losses" and (self.mode != "stream" or self.soft_trigger is not None or self.analog):
            raise ValueError("keep losses: for a stream of logic lines, without a software trigger (it tallies what "
                             "came and what was lost)")
        if self.arm not in ("pretrigger", "now"):
            raise ValueError(f"arm {self.arm!r}: pretrigger or now")
        logic = {n for n, _ in self.channels}
        for name, how in self.resolution.items():
            mode, d = how if isinstance(how, (tuple, list)) and len(how) == 2 else (None, 0)
            if name not in logic or mode not in REDUCTIONS or not isinstance(d, int) or d < 2:
                raise ValueError(f"{name}={how!r}: a resolution is for a logic channel captured, (one of "
                                 f"{', '.join(REDUCTIONS)}, 2 or more samples)")
            self.resolution[name] = (mode, d)


@dataclass
class Result:
    tick_hz: Fraction
    channels: list[fileformat.Channel]
    meta: dict = field(default_factory=dict)
    parts: list | None = None                    # instead of channels: wireskein.capture.Part's, a capture in parts
                                                 # (wireskein-format §3.4)
    lost: list[dict] = field(default_factory=list)   # what was lost while capturing (a failure)
    layout: str = "timeline"
    temp_dir: str | None = None                  # files the channels are read from, removed once written

    @property
    def complete(self) -> bool:
        return not self.lost


def _module(scheme: str):
    if scheme in BUILTIN:
        return importlib.import_module(BUILTIN[scheme])
    raise ValueError(f"unknown source {scheme!r} (known: {', '.join(sorted(BUILTIN))})")


def run(source: str, request: Request) -> Result:
    """source: "<scheme>:<target>", e.g. "oep:/dev/ttyACM0", "sigrok:fx2lafw"."""
    scheme, _, target = source.partition(":")
    res = _module(scheme).capture(target, request)
    res.meta = {"source": source, "requested_rate": request.rate_hz, **res.meta}
    return res


def capture(source: str, request: Request, out: str | Path, attachments: dict | None = None, **meta) -> Path:
    """Capture and save to `out`: a WireSkein file, or a .sr by that name (slow channels repeated)."""
    import dataclasses
    import shutil
    out = Path(out)
    if request.keep == "losses":
        # a tally of the stream's losses (JSON), nothing on disk while it runs: the Rust drivers'
        from .. import _rust
        if not _rust.captures_file(source):
            raise ValueError(f"keep='losses': a tally is the Rust drivers' (the demo device, an OEP probe on a route "
                             f"the Rust client opens, sigrok-cli's devices): {source} is taken by Python's sources")
        if _rust.capture_file(source, _rust._request_doc(request), out)[2]:
            raise KeyboardInterrupt                  # (the tally till then is written)
        return out
    if request.mode == "stream" and request.spool_dir is None:
        request = dataclasses.replace(request, spool_dir=str(out.resolve().parent))
    res = run(source, request)
    try:
        return _save(res, out, attachments, meta)
    finally:
        if res.temp_dir:
            shutil.rmtree(res.temp_dir, ignore_errors=True)


def capture_together(jobs: list[tuple[str, Request, str | Path]]) -> list[Path]:
    """Several devices at the same time, each (source, request, out) into a recording of its own, the later ones laid
    onto the first by this computer's clock (docs/capturing.md §6): all are opened first, then started together. A
    stream whose duration_s is UNTIL_THE_OTHERS runs until the rest are done. What a device lost is in its recording,
    as capture's; one that gave no recording is a RuntimeError, raised once the others are written."""
    from .. import _rust
    if not _rust.built():
        raise RuntimeError("devices taken together are the Rust core's, and this install has none")
    alone = next((source for source, _, _ in jobs if not _rust.captures_file(source)), None)
    if alone is not None:
        raise ValueError(f"{alone}: taken by Python's sources, one device at a time")
    outs = [Path(out) for _, _, out in jobs]
    told, stopped = _rust.capture_files([
        {"source": source, "request": _rust._request_doc(request), "out": str(out), "note": None}
        for (source, request, _), out in zip(jobs, outs)])
    if stopped:
        raise KeyboardInterrupt                      # (what was taken till then is written)
    bad = [f"{source}: {'; '.join(text for err, text in lines if err)}"
           for (source, _, _), (lines, failed), out in zip(jobs, told, outs) if failed and not out.exists()]
    if bad:
        raise RuntimeError("; ".join(bad))
    return outs


def _save(res: "Result", out: Path, attachments, meta) -> Path:
    tmp = out if out.suffix != ".sr" else out.with_name(out.name + fileformat.SUFFIX)
    if res.parts is not None:
        parts = [fileformat.Part(list(p.channels), dict(p.meta), p.tick0, p.ticks) for p in res.parts]
        fileformat.write(tmp, res.tick_hz, None, attachments, parts=parts, layout=res.layout, lost=res.lost or None,
                         **{**res.meta, **meta})
    else:
        fileformat.write(tmp, res.tick_hz, res.channels, attachments, lost=res.lost or None, **{**res.meta, **meta})
    if tmp != out:
        from ..decode import _load as load, _save as save
        try:
            save(out, load(tmp), **{**res.meta, **meta})
        finally:
            tmp.unlink()
    return out


# ---------------- command-line helpers ----------------

_SUFFIX = {"": 1, "k": 10**3, "K": 10**3, "M": 10**6, "G": 10**9}


def parse_fast(text: str | None) -> list[int] | None:
    """--fast: absent or "1": None (the client's record decides); "0": [] (the boot speed); "1500000,921600": those
    rates, in that order."""
    if text is None or text.lower() in ("1", "yes", "on", "true"):
        return None
    if text.lower() in ("", "0", "no", "off", "false"):
        return []
    try:
        return [int(r) for r in text.split(",")]
    except ValueError:
        raise ValueError(f"--fast {text}: 0, 1, or link rates (1500000,921600)") from None


def parse_count(text: str) -> int:
    """"20M", "250k", "1000", "1e3" -> int, a rate's unit after it or not ("20MHz", "20 MS/s"). Only k / K, M and G: a
    lowercase m would read as milli."""
    m = re.fullmatch(r"\s*(\d+(?:\.\d+)?(?:[eE]\d+)?)\s*([a-zA-Z]?)(?:Hz|S/s|Sps)?\s*", text)
    if not m or m.group(2) not in _SUFFIX:
        hint = " (M for mega)" if m and m.group(2) == "m" else ""
        raise ValueError(f"not a count: {text!r}{hint}; use a number with k, M or G")
    return round(float(m.group(1)) * _SUFFIX[m.group(2)])


def _parts(text: str):
    for part in filter(None, (p.strip() for p in text.split(","))):
        name, _, cid = part.partition("=")
        cid, _, d = (cid or name).strip().partition("/")
        yield name.strip(), cid.strip(), d.strip()


def parse_channels(text: str) -> list[tuple[str, str]]:
    """"SDA=47,SCL=48" (name=id) or "D0,D1" (the id is also the name). A resolution after the id (parse_resolution)
    is left out here."""
    return [(name, cid) for name, cid, _ in _parts(text)]


def parse_resolution(text: str) -> dict[str, tuple[str, int]]:
    """The logic channels reduced over intervals (Request.resolution), written after the id as MODE:D: "CS=5/any_low:8"
    (0 for each 8 samples that held a 0), "CLK=6/sample:4" (every 4th sample), "EN=7/change_latch:64"."""
    out = {}
    for name, _, how in _parts(text):
        if how:
            mode, _, d = how.partition(":")
            try:
                if mode not in REDUCTIONS:
                    raise ValueError
                out[name] = (mode, parse_count(d))
            except ValueError:
                raise ValueError(f"{name}=.../{how}: the resolution is MODE:D, MODE one of {', '.join(REDUCTIONS)}, "
                                 f"D samples (CS=5/any_low:8)") from None
    return out


def parse_analog(text: str) -> list[tuple[str, str, int | None]]:
    """"VBUS=16,SINE=17@3" -> [("VBUS", "16", None), ("SINE", "17", 3)] (@N: the input range / frontend)."""
    out = []
    for name, cid in parse_channels(text):
        cid, _, fe = cid.partition("@")
        out.append((name, cid, int(fe) if fe else None))
    return out


def parse_trigger(text: str) -> tuple:
    """"SDA:fall" -> ("SDA", "fall"); "VDD:fall:2.9" (or 2.9V) -> ("VDD", "fall", 2.9), an analog channel's voltage."""
    parts = text.split(":")
    if len(parts) == 3:
        try:
            return parts[0], parts[1], float(parts[2].rstrip("Vv"))
        except ValueError:
            raise ValueError(f"trigger {text}: NAME:KIND:VOLTS (VDD:fall:2.9)") from None
    name, colon, kind = text.rpartition(":")
    if not colon:
        line, _, kind = text.partition("=")
        such = f"{line}:{kind if kind in TRIGGERS else 'fall'}"
        raise ValueError(f"trigger {text}: write NAME:KIND, such as {such} (the kinds: {', '.join(TRIGGERS)})")
    return name, kind
