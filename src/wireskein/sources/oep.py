"""oep:<address> - an OEP probe, through oep-client-python's acquire.

The capture is oep_client.acquire's (it opens the probe, takes its lease, runs the capture and puts it together:
parts, losses, times and what the probe says about itself); this writes its result as the file's parts and channels,
one to one: `Bits` as samples (`bits`; a line taken by capture format 1's sample at D at step D), `Reduced` as its
intervals (`any_high`, `any_low`, `change_latch`), `Analog` as raw values (`analog`). A part's length is the probe's
(Part.samples) when the client gives it, else that of a line of every sample, else the latest channel end (a
reduced line's last interval may run past the part's end by less than an interval).
<address> is what the client opens (an OEP address such as oep://30eda0123456?via=usb, or a short form: a serial
port, tcp://HOST:PORT); the rates a UART link is raised to are this source's own option (Request.fast).
With WIRESKEIN_RUST=capture (wireskein._rust) a capture from a probe on USB (vendor bulk, HID, CDC), TCP, DNS-SD or a
serial port (its link raised as Request.fast asks) is wireskein-oep's (the Rust client) in place of oep-client-python's
acquire; the result is the same kind.
"""

from __future__ import annotations

from fractions import Fraction

from .. import _fileformat as fileformat
from . import Request, Result
from .. import capture as wc


def capture(target: str, req: Request) -> Result:
    from .. import _rust
    if _rust.captures(target, req):                     # WIRESKEIN_RUST=capture (wireskein._rust): wireskein-oep
        return _from_rust(*_rust.source_capture("oep:" + target, req))
    if getattr(req, "soft_trigger", None) is not None:
        # a software trigger rides on the Rust drivers' shared flow: wireskein-oep, whatever WIRESKEIN_RUST says
        if _rust.built() and _rust.oep_route(target) is not None:
            return _from_rust(*_rust.source_capture("oep:" + target, req))
        raise ValueError("a software trigger needs the Rust driver (wireskein-oep, built into the wheel) and a probe "
                         "on a route it opens")
    if getattr(req, "threshold_v", None) is not None:
        raise ValueError("--threshold is set by the Rust driver (wireskein-oep): this route goes through "
                         "oep-client-python, which does not set one")
    try:
        from oep_client import acquire
    except ImportError as e:
        raise RuntimeError('the oep source needs oep-client-python: pip install "wireskein[oep]"') from e
    if not target:
        raise ValueError("oep:<address>: an OEP address (oep://UNIT_ID[?via=ROUTE]), a serial port or tcp://HOST:PORT")
    areq = acquire.Request(list(req.channels), req.rate_hz, req.samples, trigger=req.trigger, pretrigger=req.pretrigger,
                           arm=req.arm, timeout_s=req.timeout_s, analog=list(req.analog),
                           analog_rate_hz=req.analog_rate_hz, analog_samples=req.analog_samples,
                           resolution=dict(req.resolution), mode=req.mode, duration_s=req.duration_s, segments=req.segments, on_loss=req.on_loss, spool_dir=req.spool_dir,
                           **_glitch(req, acquire))
    res = acquire.capture_at(target, areq, fast=req.fast, owner="wireskein capture")
    if res.parts is None and _ticks(res.all_parts[0], res.tick_hz, acquire) is None:
        return Result(res.tick_hz, [_channel(c, acquire) for c in res.channels], dict(res.meta), None, list(res.lost),
                      res.layout, res.temp_dir)
    meta = dict(res.meta) if res.parts is not None else {k: v for k, v in res.meta.items()
                                                         if k not in fileformat.PART_META}
    if res.parts is not None:
        parts = [wc.Part(_ticks(p, res.tick_hz, acquire), [_channel(c, acquire) for c in p.channels], dict(p.meta),
                         p.tick0) for p in res.parts]
    else:
        parts = [wc.Part(_ticks(res.all_parts[0], res.tick_hz, acquire), [_channel(c, acquire) for c in res.channels],
                         {k: v for k, v in res.meta.items() if k in fileformat.PART_META}, 0)]
    return Result(res.tick_hz, [], meta, parts, list(res.lost), res.layout, res.temp_dir)


def _from_rust(doc: dict, datas: list) -> Result:
    """A Rust driver's capture (wireskein._rust.source_capture: wireskein-oep's, the demo device's) as the source's
    Result, as capture() makes it of oep-client-python's: the same channels, parts, losses and meta."""
    tick = Fraction(*doc["tick_hz"])

    def chan(c):
        if c["kind"] == "analog":
            return fileformat.AnalogChannel(c["name"], datas[c["data"]], c["n"], Fraction(*c["rate"]),
                                            Fraction(*c["t0"]), "analog-f32" if c.get("float") else "analog", c["width"],
                                            c["value_bits"], c["zero"],
                                            c["scale_nv"], c.get("unit", "V"), dict(c["acquisition"]))
        acq = {"pin": c["pin"]}
        if c["kind"] == "bits":
            bits = fileformat.OnDisk(c["path"]) if c.get("path") else datas[c["data"]]
            return fileformat.Channel(c["name"], bits, c["n"], c["step"], 0, acq)
        return fileformat.ReducedChannel(c["name"], c["reduction"], datas[c["data"]], c["n"], c["step"], 0,
                                         c["start_level"], acq)

    def ticks(p):                  # as _ticks: the probe's length when a line runs at a coarser step
        if not any(c["kind"] != "analog" and c["step"] > 1 for c in p["channels"]):
            return None
        if p.get("samples") is not None:
            return int(p["samples"])
        whole = [c["n"] for c in p["channels"] if c["kind"] == "bits" and c["step"] == 1]
        return max(whole) if whole else None

    lost, meta = list(doc["lost"]), dict(doc["meta"])
    parts = doc["parts"]
    if doc["one_part"] and ticks(parts[0]) is None:
        return Result(tick, [chan(c) for c in parts[0]["channels"]], meta, None, lost, doc["layout"], doc["temp_dir"])
    if doc["one_part"]:
        p = parts[0]
        part = wc.Part(ticks(p), [chan(c) for c in p["channels"]], {k: v for k, v in meta.items()
                                                                     if k in fileformat.PART_META}, 0)
        return Result(tick, [], {k: v for k, v in meta.items() if k not in fileformat.PART_META}, [part], lost,
                      doc["layout"], doc["temp_dir"])
    out = [wc.Part(ticks(p), [chan(c) for c in p["channels"]], dict(p["meta"]), p["tick0"]) for p in parts]
    return Result(tick, [], meta, out, lost, doc["layout"], doc["temp_dir"])


def capture_of(res):
    """oep_client.acquire's Result as a wireskein.capture.Capture: for Recorder.add() when the capture was taken on a
    session the caller holds (acquire.capture(hst, req)). The probe's facts go to the capture's meta (probe), each
    part's own to the part."""
    from oep_client import acquire
    meta = {k: v for k, v in res.meta.items() if k not in fileformat.PART_META}
    parts = [wc.Part(_ticks(p, res.tick_hz, acquire) or _end(p, res.tick_hz, acquire),
                     [_channel(c, acquire) for c in p.channels], dict(p.meta), p.tick0) for p in res.all_parts]
    return wc.Capture(res.tick_hz, parts, res.layout, list(res.lost), meta)


def _end(p, tick_hz, acquire) -> int:
    return max((c.end(tick_hz) if isinstance(c, acquire.Analog) else c.end) for c in p.channels)


def _ticks(p, tick_hz, acquire) -> int | None:
    """The part's length when a reduced line's last interval may run past it: the probe's (Part.samples), else a
    line of every sample's. None when no line is reduced or sampled at a coarser step (the latest end is the length)."""
    coarse = [c for c in p.channels if not isinstance(c, acquire.Analog) and c.step > 1]
    if not coarse:
        return None
    if getattr(p, "samples", None) is not None:
        return int(p.samples)
    whole = [c.end for c in p.channels if isinstance(c, acquire.Bits) and c.step == 1]
    return max(whole) if whole else None


def _channel(c, acquire):
    """The client's channel as the file's (wireskein-format §4): the same data, one to one."""
    if isinstance(c, acquire.Bits):
        bits = fileformat.OnDisk(c.bits.path, owner=c.bits) if isinstance(c.bits, acquire.OnDisk) else c.bits
        return fileformat.Channel(c.name, bits, c.n, c.step, c.phase, dict(c.acquisition))
    reduced = getattr(acquire, "Reduced", None)
    if reduced is not None and isinstance(c, reduced):
        return fileformat.ReducedChannel(c.name, c.kind, c.data, c.n, c.step, c.phase, c.start_level,
                                         dict(c.acquisition))
    changes = getattr(acquire, "Changes", None)          # a client before capture format 1's reductions
    if changes is not None and isinstance(c, changes):
        return fileformat.EventsChannel(c.name, c.data, c.n, c.step, c.phase, c.start_level, c.count,
                                        dict(c.acquisition))
    if isinstance(c, acquire.Analog):
        return fileformat.AnalogChannel(c.name, c.data, c.n, c.rate_hz, c.t0_ticks, "analog", c.width, c.value_bits,
                                        c.zero, c.scale_nv, c.unit, dict(c.acquisition))
    raise TypeError(f"{c!r}: not a channel the client gives")


def _glitch(req, acquire) -> dict:
    """The request's glitch filter for acquire.Request, refused clearly by a client that has none."""
    if not req.glitch_filter_ns:
        return {}
    import dataclasses
    if "glitch_filter_ns" not in {f.name for f in dataclasses.fields(acquire.Request)}:
        raise RuntimeError("a glitch filter needs an oep-client-python that has one (acquire.Request.glitch_filter_ns)")
    return {"glitch_filter_ns": int(req.glitch_filter_ns)}
