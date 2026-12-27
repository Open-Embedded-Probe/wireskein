"""A WireSkein file as one value: the capture, its parts, their channels (wireskein-format).

    cap = capture.read("c0001.wireskein")       # the header only; a part's channels when first asked for
    cap.tick_hz, cap.layout, cap.complete, cap.lost, cap.meta
    for p in cap.parts:                          # analysis never crosses parts (§3.4)
        p.tick0, p.ticks, p.meta                 # start_ns, start_uncertainty_ns, trigger_tick, ...
        initial, edges = p.channel("SCL").changes()        # ticks from the part's tick 0
        res = wireskein.decode.analyze(p.view())

    clk = capture.logic("CLK", 0, [10, 20, 30], n=1000)     # a line from its changes
    capture.write("out.wireskein", capture.Capture(Fraction(10**6), [capture.Part(1000, [clk])]))
    capture.attach("out.wireskein", "setup.json", {...}); capture.note("out.wireskein", "re-taken")   # without rewriting

Importing this module, reading, writing and the channels as stored need only the standard library (a test script
without numpy writes and reads captures); numpy is used when a channel is turned into its changes or a part into the
decoders' view.

Channels are kept as the file stores them (wireskein-format §4): a logic line as its samples (`Channel`, encoding
"bits"), as its changes (`Events`, "events") or reduced over intervals (`Reduced`, "any_high", "any_low",
"change_latch"), an analog one as its values (`Analog`). Every logic line reads the
same way, `changes()`: its level before the first tick and the ticks it changes at. A line kept as changes at a
coarser step whose quanta hide changes is read with `Events.decode()`, a change_latch line whose intervals do with
`Reduced.latches()` (where they fall in the quantum is not kept).
"""

from __future__ import annotations

from dataclasses import dataclass, field
from fractions import Fraction
from pathlib import Path

from . import _fileformat as fileformat
from ._fileformat import AnalogChannel as Analog
from ._fileformat import Channel
from ._fileformat import EventsChannel as Events
from ._fileformat import ReducedChannel as Reduced
from ._fileformat import (add_markers, analog_raw, analog_volts, attach, attachments, events, from_interleaved, markers,
                          note, notes, pack)

__all__ = ["Analog", "Capture", "Channel", "Events", "Part", "Reduced", "add_markers", "analog_raw", "analog_volts", "attach",
           "annotations", "attachments", "events", "from_interleaved", "logic", "markers", "note", "notes", "pack", "read", "write",
           "write_annotations"]


def logic(name: str, initial: int, edges, n: int, step: int = 1, phase: int = 0, **acquisition) -> Channel | Events:
    """A logic line from its changes (ticks, increasing; one at tick e makes e the first tick of the new level),
    n samples at phase + k * step: kept as its changes (Events) when that is smaller than its samples (Channel),
    both lossless. Needs numpy."""
    import numpy as np
    from ._engine import fileio
    from ._engine.model import Channel as Edges
    return fileio.to_logic(Edges(name, int(initial), np.asarray(edges, np.int64), step, phase, dict(acquisition)),
                           phase + n * step)


class Part:
    """A block of ticks with no gap inside: tick 0 of its own, `ticks` long, `tick0` ticks after the first part's
    tick 0 (a timeline), its own facts in `meta` (start_ns, start_uncertainty_ns, trigger_tick, boot_id, ...)."""

    def __init__(self, ticks: int | None, channels: list | None = None, meta: dict | None = None,
                 tick0: int | None = None):
        self.ticks = None if ticks is None else int(ticks)       # None: as long as its channels (a part to write)
        self.meta = dict(meta or {})
        self.tick0 = tick0
        self._channels = None if channels is None else list(channels)
        self._file = None                      # (path, index, header seen from this part)
        self._view = None                      # the changes view it was read as (a .sr, a VCD): view() is it
        self._tick_hz = None                   # the capture's, set when the part joins one

    @classmethod
    def _from_file(cls, path: Path, index: int, head: dict) -> Part:
        p = cls(head["ticks"], None, head.get("meta"), head.get("tick0"))
        p._file = (path, index, head)
        return p

    @classmethod
    def _from_view(cls, v) -> Part:
        p = cls(v.n_samples, None, {k: v.meta[k] for k in fileformat.PART_META if k in v.meta},
                v.meta.get("tick0", 0) if v.meta.get("n_parts", 1) > 1 else 0)
        p._view = v
        return p

    @property
    def channels(self) -> list[Channel | Events | Reduced | Analog]:
        """The channels as stored (read from the file on first use); those of an encoding this version does not
        read are left out (`skipped`)."""
        if self._channels is None and self._view is not None:
            from ._engine import fileio
            v = self._view
            kept = {t.name for t in v.events}
            self._channels = ([fileio.to_logic(c, v.n_samples) for c in v.channels if c.name not in kept]
                              + [fileio.to_events(t) for t in v.events] + [fileio.to_analog(a) for a in v.analog])
        if self._channels is None:
            path, index, _ = self._file
            self._channels = fileformat.read(path, part=index)[1]
        return self._channels

    @property
    def skipped(self) -> list[dict]:
        """Channels of an encoding this version does not read: [{"name", "encoding"}]."""
        return fileformat.skipped(self._file[2]) if self._file else []

    @property
    def names(self) -> list[str]:
        return [c.name for c in self.channels]

    def channel(self, name: str) -> Channel | Events | Reduced | Analog:
        for c in self.channels:
            if c.name == name:
                return c
        raise KeyError(name)

    def view(self):
        """The part as its changes, as the decoders and checks read it (wireskein.decode, wireskein.verify): `rate_hz`,
        `n_samples`, `meta`, `channels` and `channel(name)` - a logic line's `name`, `initial` (its level before tick 0),
        `edges` (the ticks it changes at, numpy), `step` and `level_at(ticks)` -, and `analog`. Needs numpy."""
        if self._view is not None:
            return self._view
        from ._engine import fileio
        if self._file is not None:
            path, _, head = self._file
            with fileformat.readable(path):
                return fileio.sound(fileio.view(head, [fileio.decode(c) for c in self.channels], path), path)
        decoded = [fileio.decode(c) for c in self.channels]
        if self._tick_hz is None:
            raise ValueError("a part not in a Capture has no tick rate: view it through its Capture")
        tick = Fraction(self._tick_hz)
        return fileio.view({"ticks": self.ticks, "tick_hz": [tick.numerator, tick.denominator], "meta": self.meta},
                           decoded)


@dataclass
class Capture:
    """The ticks of one clock (`tick_hz`, exact), cut into parts. `lost` says what was lost while capturing: a
    capture with a loss is a failure (§3.4), its parts kept for what they show."""
    tick_hz: Fraction
    parts: list[Part]
    layout: str = "timeline"
    lost: list[dict] = field(default_factory=list)
    meta: dict = field(default_factory=dict)
    id: str | None = None
    path: Path | None = None

    def __post_init__(self):
        self.tick_hz = fileformat._fraction(self.tick_hz)
        for p in self.parts:
            p._tick_hz = self.tick_hz

    @property
    def complete(self) -> bool:
        return not self.lost


def read(path: str | Path) -> Capture:
    """A capture file, told apart by content: a WireSkein file (the header read now, each part's channels when first
    asked for), a sigrok session (.sr) or a VCD."""
    path = Path(path)
    kind = fileformat.sniff(path)
    if kind != "wireskein":
        from .decode import _load_all
        views = _load_all(path)
        v = views[0]
        meta = {k: x for k, x in v.meta.items() if k not in fileformat.PART_META and k not in _VIEW_ONLY}
        return Capture(fileformat._fraction(v.meta.get("tick_hz") or Fraction(v.rate).limit_denominator(10**9)),
                       [Part._from_view(x) for x in views], v.meta.get("layout", "timeline"), meta=meta, path=path)
    raw = fileformat.read_header(path)
    with fileformat.readable(path):
        parts = [Part._from_file(path, k, fileformat.part_view(raw, k)) for k in range(len(raw["parts"]))]
    return Capture(fileformat.tick_hz(raw), parts, raw.get("layout", "timeline"), list(raw.get("lost", [])),
                   dict(raw.get("meta", {})), raw.get("id"), path)


_VIEW_ONLY = {"tick_hz", "file", "format", "complete", "lost", "part", "n_parts", "capture_id", "layout", "extras"}


def write(path: str | Path, cap: Capture) -> Path:
    """Write a capture, by the name: .sr (a sigrok session: one part, one rate - slower channels repeated), .vcd (the
    changes of one part), anything else a WireSkein file (.wireskein is the usual name)."""
    if Path(path).suffix in (".sr", ".vcd"):
        if len(cap.parts) != 1:
            raise ValueError(f"not writing {path}: a .sr or a VCD holds one part, the capture has {len(cap.parts)}")
        from .decode import _load, _save
        return _save(path, _load(cap), **cap.meta)
    parts = [fileformat.Part(list(p.channels), dict(p.meta), p.tick0, p.ticks) for p in cap.parts]
    return fileformat.write(path, cap.tick_hz, parts=parts, layout=cap.layout, lost=[dict(x) for x in cap.lost] or None,
                            capture_id=cap.id, **cap.meta)


def annotations(path: str | Path) -> dict | None:
    """The annotations a file holds (decode/annotations.json, wireskein-annotations/1), or None."""
    from . import annotate
    return annotate.load(path)


def write_annotations(path: str | Path, doc: dict) -> None:
    """Put annotations (wireskein.decode.annotations_file) in the file, in place of those it held."""
    from . import annotate
    annotate.save(path, doc)
