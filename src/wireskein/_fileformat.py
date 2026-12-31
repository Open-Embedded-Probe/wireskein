"""WireSkein files (.wireskein, docs/wireskein-format.ja.md): a capture with
each channel at its own sample rate, and what goes with it.

Standard library only, like wireskein.runlog, so anything holding samples can
save them without numpy. A .wireskein is a zip:

    wireskein.json  {"format": "wireskein/1"}: what the file is (first entry, stored)
    capture.json    the capture id (carried through conversions), the tick clock, the parts and their channels,
                    what was lost, the capture's metadata
    part/0/ch/0.bits    part 0's channel 0 (its `file`): one bit per sample, least significant bit first
    part/0/ch/1.events  ... (.events, .any_high, .any_low, .change_latch, .raw, .f32 by its encoding)
    attach/<name>   free-form files: acquisition settings, analysis results,
                    anything (text, JSON, bytes); attach() adds or replaces one
    notes/<n>.json  an append-only log: note() adds one entry, with its time

Readers go by the content, not the name (sniff()). Entries this version does
not know are left alone, and carried over when the file is rewritten.

Time is counted in ticks of one clock (tick_hz, a fraction). Channel k has a
sample every `step` ticks, the first at tick `phase`: a probe that decimates
some channels (keeps every 32nd sample to fit its link) stores those with
step=32 and only the samples it really took. Nothing is repeated to fill the
gaps, so a viewer can show exactly the samples that exist.

    from wireskein import _fileformat as wf
    wf.write("c.wireskein", 100_000_000,
             [wf.Channel("PA5", wf.pack(samples_pa5), n),                   # samples: 0/1 per byte
              wf.Channel("PB0", wf.pack(samples_pb0), n // 32, step=32)],
             start_ns=seg.start_ns, start_uncertainty_ns=seg.start_uncertainty_ns)
    wf.write("c.wireskein", 20_000_000, wf.from_interleaved(data, ["PA5", "PA7"]))  # 1 byte per sample, bit k = channel k

    wf.attach("c.wireskein", "probe.json", {"fw": "1.2", "plan": {...}})   # later, to an existing file
    wf.note("c.wireskein", "PA5 looked noisy; re-captured with a shorter wire")
    wf.note("c.wireskein", {"kind": "analysis", "i2c": [...]})
"""

from __future__ import annotations

import array
import contextlib
import datetime
import errno
import json
import math
import os
import re
import secrets
import stat
import sys
import unicodedata
import zipfile
import zlib
from dataclasses import dataclass, field
from fractions import Fraction
from pathlib import Path

from .given import no_part

FORMAT = "wireskein/1"
SUFFIX = ".wireskein"
IDENT = "wireskein.json"          # what the file is; the first entry, stored (wireskein-format §2.1)
CAPTURE = "capture.json"
REDUCTIONS = ("any_high", "any_low", "change_latch")   # logic reduced over intervals (wireskein-format §4.5)
ENCODINGS = {"bits", "events", "analog", "analog-f32", *REDUCTIONS}    # what this version reads; others are skipped (docs/wireskein-format.ja.md §3.2)


@dataclass
class Channel:
    name: str
    bits: bytes          # n samples, one bit each, sample i at bit i % 8 of byte i // 8
    n: int               # number of samples
    step: int = 1        # ticks per sample
    phase: int = 0       # tick of the first sample
    acquisition: dict = field(default_factory=dict)   # how it was taken (pin, ...), wireskein-format §3.1.1

    encoding = "bits"

    def __post_init__(self):
        if self.step < 1 or not 0 <= self.phase:
            raise ValueError(f"{self.name}: step must be >= 1 and phase >= 0")
        if len(self.bits) != (self.n + 7) // 8:
            raise ValueError(f"{self.name}: {len(self.bits)} bytes for {self.n} samples, want {(self.n + 7) // 8}")

    @property
    def end(self) -> int:
        """The tick just after the last sample's step."""
        return self.phase + self.n * self.step

    def changes(self):
        """(level at the first sample, ticks of the changes as a numpy array): a change at tick e makes e the first
        tick of the new level, and happened somewhere in the step ticks before it. Needs numpy."""
        import numpy as np
        bits = np.unpackbits(np.frombuffer(self.bits, np.uint8), bitorder="little")[: self.n]
        if not len(bits):
            return 0, np.zeros(0, np.int64)
        return int(bits[0]), self.phase + (np.flatnonzero(bits[1:] != bits[:-1]) + 1).astype(np.int64) * self.step


@dataclass
class EventsChannel:
    """A logic channel kept as its changes (wireskein-format §4.4), at a resolution of `step` ticks: quantum k is ticks
    [phase + k * step, phase + (k + 1) * step), n quanta. start_level is the line's level before quantum 0 (at a
    capture's start its first sample's; in a part that follows on from the one before, that part's last level, so a
    change at tick `phase` counts in quantum 0); an event says that in quantum k the line changed `count` times
    (1-127, 127: at least 127) and was at `level` at its last tick.
    A quantum without a change has no event. step 1 is lossless (each event is one change, count 1)."""
    name: str
    data: bytes          # per event: a varint (k minus the previous event's k plus one; the first counts from 0), then
    n: int               # one byte, bit 7 the level after, bits 0-6 the count
    step: int = 1
    phase: int = 0
    start_level: int = 0
    count: int = 0       # number of events
    acquisition: dict = field(default_factory=dict)

    encoding = "events"

    def __post_init__(self):
        if self.step < 1 or not 0 <= self.phase or self.start_level not in (0, 1) or self.n < 0:
            raise ValueError(f"{self.name}: step must be >= 1, phase >= 0, start_level 0 or 1")

    @property
    def end(self) -> int:
        return self.phase + self.n * self.step

    def decode(self) -> tuple[list[int], list[int], list[int]]:
        """-> (quanta, levels after, counts), each one entry per event."""
        ks, levels, counts = [], [], []
        k, i, d = -1, 0, self.data
        while i < len(d):
            gap, shift = 0, 0
            while True:
                b = d[i]
                i += 1
                gap |= (b & 0x7F) << shift
                shift += 7
                if b < 0x80:
                    break
            k += gap + 1
            ks.append(k)
            levels.append(d[i] >> 7)
            counts.append(d[i] & 0x7F)
            i += 1
        if len(ks) != self.count:
            raise ValueError(f"{self.name}: {len(ks)} events in the data, {self.count} in the header")
        return ks, levels, counts

    def changes(self):
        """(level before the first tick, ticks of the changes as a numpy array), as Channel.changes(). At step 1 each
        change at its tick; at a coarser step each at its quantum's last tick (it happened somewhere in the step
        before). ValueError when a quantum holds more than one change (where they fall is not kept). Needs numpy."""
        import numpy as np
        ks, _, counts = self.decode()
        if any(c > 1 for c in counts):
            raise ValueError(f"{self.name}: {sum(c > 1 for c in counts)} quanta of {self.step} ticks hold more than "
                             f"one change; read them with decode()")
        ks = np.array(ks, np.int64)
        if self.step == 1:
            init = self.start_level
            if len(ks) and ks[0] == 0:           # a change at the first tick: the line starts at the level after it
                init, ks = init ^ 1, ks[1:]
            return init, self.phase + ks
        return self.start_level, self.phase + ks * self.step + (self.step - 1)


@dataclass
class ReducedChannel:
    """A logic channel reduced over intervals of `step` ticks (wireskein-format §4.5): interval k is ticks
    [phase + k * step, phase + (k + 1) * step), n intervals, the last one cut at the part's end. `encoding`:
    "any_high" (1 bit: 1 when the interval held a 1), "any_low" (1 bit: 0 when it held a 0), "change_latch" (2 bits:
    bit 0 the level at the interval's last tick, bit 1 whether the line changed in it, counted from the tick before;
    start_level the level before interval 0). data: the values packed `width` bits each, interval k at bit
    k * width (bit j at bit j % 8 of byte j // 8)."""
    name: str
    encoding: str
    data: bytes
    n: int
    step: int = 1
    phase: int = 0
    start_level: int = 0
    acquisition: dict = field(default_factory=dict)

    def __post_init__(self):
        if self.encoding not in REDUCTIONS or self.step < 1 or not 0 <= self.phase or self.n < 0 \
                or self.start_level not in (0, 1):
            raise ValueError(f"{self.name}: encoding one of {', '.join(REDUCTIONS)}, step >= 1, phase >= 0, "
                             f"start_level 0 or 1")
        if len(self.data) != (self.n * self.width + 7) // 8:
            raise ValueError(f"{self.name}: {len(self.data)} bytes for {self.n} intervals of {self.width} bits, want "
                             f"{(self.n * self.width + 7) // 8}")

    @property
    def width(self) -> int:
        """Bits an interval."""
        return 2 if self.encoding == "change_latch" else 1

    @property
    def end(self) -> int:
        return self.phase + self.n * self.step

    def values(self):
        """The n interval values as a numpy uint8 array. Needs numpy."""
        import numpy as np
        bits = np.unpackbits(np.frombuffer(self.data, np.uint8), bitorder="little")[: self.n * self.width]
        if self.width == 1:
            return bits
        return (bits[0::2] | (bits[1::2] << 1)).astype(np.uint8)

    def changes(self):
        """(level before the first tick, ticks of the changes as a numpy array), as Channel.changes(): any_high and
        any_low each interval as a sample at its first tick; change_latch each change at its interval's last tick (an
        odd number of changes read as one), ValueError when an interval holds an even number (read them with
        latches()). Needs numpy."""
        import numpy as np
        if self.encoding != "change_latch":
            v = self.values()
            if not len(v):
                return 0, np.zeros(0, np.int64)
            return int(v[0]), self.phase + (np.flatnonzero(v[1:] != v[:-1]) + 1).astype(np.int64) * self.step
        ks, _, counts = self.latches()
        if np.any(counts > 1):
            raise ValueError(f"{self.name}: {int(np.sum(counts > 1))} intervals of {self.step} ticks changed and came "
                             f"back; read them with latches()")
        return self.start_level, self.phase + ks * self.step + (self.step - 1)

    def latches(self):
        """change_latch: (intervals that changed, the level at each one's last tick, at least how many changes: 1
        when the level is not the one before (an odd number), 2 when it is (an even number, 2 or more)). ValueError
        when an interval's level is not the one before and its change bit is 0 (wireskein-format §4.5). Needs numpy."""
        import numpy as np
        if self.encoding != "change_latch":
            raise ValueError(f"{self.name}: {self.encoding}, not change_latch")
        v = self.values()
        lv, ch = v & 1, v >> 1
        before = np.concatenate(([self.start_level], lv[:-1])).astype(np.uint8)
        bad = np.flatnonzero((lv != before) & (ch == 0))
        if len(bad):
            raise ValueError(f"{self.name}: interval {int(bad[0])} ends at {int(lv[bad[0]])} after "
                             f"{int(before[bad[0]])} with its change bit 0 ({len(bad)} such intervals)")
        k = np.flatnonzero(ch).astype(np.int64)
        return k, lv[k].astype(np.uint8), np.where(lv[k] != before[k], 1, 2).astype(np.uint8)


def reduced(name: str, encoding: str, values, step: int, phase: int = 0, start_level: int = 0,
            **acquisition) -> ReducedChannel:
    """Interval values (0/1, or 0-3 for change_latch: bit 0 the level, bit 1 the change) -> a ReducedChannel."""
    import numpy as np
    v = np.asarray(values, np.uint8)
    width = 2 if encoding == "change_latch" else 1
    if len(v) and int(v.max()) >= 1 << width:
        raise ValueError(f"{name}: {encoding} values are {width} bits")
    bits = v if width == 1 else np.stack((v & 1, v >> 1), axis=1).reshape(-1)
    out = ReducedChannel(name, encoding, np.packbits(bits, bitorder="little").tobytes(), len(v), step, phase,
                         start_level, acquisition)
    if encoding == "change_latch":
        out.latches()                            # the bits must agree with one another
    return out


def events(name: str, quanta, levels, counts, n: int, step: int = 1, phase: int = 0, start_level: int = 0,
           **acquisition) -> EventsChannel:
    """(quantum, level after, changes in it) per event, quanta increasing and below n -> an EventsChannel. A count of
    127 or more is kept as 127 (at least 127); otherwise the level must follow from the one before and the count's
    parity, and at step 1 each event is one change."""
    out = bytearray()
    prev, level = -1, start_level
    quanta, levels, counts = list(quanta), list(levels), list(counts)
    for k, lv, c in zip(quanta, levels, counts):
        if not prev < k < n or lv not in (0, 1) or c < 1 or (step == 1 and c != 1):
            raise ValueError(f"{name}: event (quantum {k}, level {lv}, count {c}) out of order or impossible")
        c = min(c, 127)
        if c < 127 and lv != level ^ (c & 1):
            raise ValueError(f"{name}: quantum {k} ends at {lv} after {c} changes from {level}")
        gap = k - prev - 1
        while True:
            out.append((gap & 0x7F) | (0x80 if gap > 0x7F else 0))
            gap >>= 7
            if not gap:
                break
        out.append((lv << 7) | c)
        prev, level = k, lv
    return EventsChannel(name, bytes(out), n, step, phase, start_level, len(quanta), acquisition)


_TYPECODE = {8: "B", 16: "H", 32: "I"}


@dataclass
class AnalogChannel:
    """An analog channel (wireskein-format §4.2, §4.3). encoding "analog": raw
    unsigned values of `width` bits (little endian), volts = (raw - zero) *
    scale_nv * 1e-9 when zero / scale_nv are known; "analog-f32": float32
    volts. Sample k is at tick t0_ticks + k * tick_hz / rate_hz."""
    name: str
    data: bytes
    n: int
    rate_hz: Fraction
    t0_ticks: Fraction = Fraction(0)
    encoding: str = "analog"
    width: int = 16
    value_bits: int | None = None
    zero: float | None = None
    scale_nv: float | None = None
    unit: str = "V"
    acquisition: dict = field(default_factory=dict)

    def __post_init__(self):
        self.rate_hz, self.t0_ticks = _fraction(self.rate_hz), _fraction(self.t0_ticks)
        if self.encoding not in ("analog", "analog-f32"):
            raise ValueError(f"{self.name}: encoding {self.encoding!r} is not analog")
        if self.rate_hz <= 0:
            raise ValueError(f"{self.name}: rate_hz must be > 0")
        size = self.n * (4 if self.encoding == "analog-f32" else self.width // 8)
        if self.encoding == "analog" and self.width not in _TYPECODE:
            raise ValueError(f"{self.name}: width {self.width}: must be 8, 16 or 32")
        if len(self.data) != size:
            raise ValueError(f"{self.name}: {len(self.data)} bytes for {self.n} samples, want {size}")

    def end(self, tick: Fraction) -> int:
        """The tick just after the last sample (rounded up)."""
        return math.ceil(self.t0_ticks + self.n * tick / self.rate_hz)

    def values(self) -> list:
        """Raw integers ("analog") or volts ("analog-f32")."""
        a = array.array("f" if self.encoding == "analog-f32" else _TYPECODE[self.width])
        a.frombytes(self.data)
        if sys.byteorder == "big":
            a.byteswap()
        return a.tolist()

    def volts(self) -> list[float] | None:
        """Volts by the stored linear conversion; None when it is not known."""
        if self.encoding == "analog-f32":
            return self.values()
        if self.zero is None or self.scale_nv is None:
            return None
        return [(v - self.zero) * self.scale_nv * 1e-9 for v in self.values()]


MAX_TERM = 2**53 - 1          # a fraction's numerator and denominator stay exact as JavaScript numbers (§3)


def _fraction(x) -> Fraction:
    """A fraction from (num, den), an int, a Fraction, or a float (denominator at most 10^9)."""
    if isinstance(x, (list, tuple)):
        return Fraction(*x)
    return Fraction(x).limit_denominator(10**9) if isinstance(x, float) else Fraction(x)


def _terms(f: Fraction, what: str) -> list[int]:
    if abs(f.numerator) > MAX_TERM or f.denominator > MAX_TERM:
        raise ValueError(f"{what} {f}: numerator and denominator must be at most 2^53 - 1")
    return [f.numerator, f.denominator]


def new_id() -> str:
    """A capture id (wireskein-format §3): 128 random bits as 32 lowercase hex digits."""
    return secrets.token_hex(16)


def _packed(values, code: str) -> bytes:
    """values -> little-endian bytes of `code`; bytes given are taken as those already (a reader's at-once output)."""
    if isinstance(values, (bytes, bytearray, memoryview)):
        if len(values) % array.array(code).itemsize:
            raise ValueError(f"{len(values)} bytes are not whole {code!r} values")
        return bytes(values)
    a = array.array(code, values)
    if sys.byteorder == "big":
        a.byteswap()
    return a.tobytes()


def analog_raw(name: str, values, rate_hz, width: int = 16, t0_ticks=0, value_bits: int | None = None,
               zero: float | None = None, scale_nv: float | None = None, unit: str = "V",
               **acquisition) -> AnalogChannel:
    """Raw ADC values (unsigned integers) -> an "analog" channel; (raw - zero) * scale_nv * 1e-9 is in
    `unit` (V unless a sensor says otherwise). acquisition: pin, attenuation_db,
    reference={"source": "vdd", "mv": 3300}, vrefint_raw, ..."""
    data = _packed(values, _TYPECODE[width])
    return AnalogChannel(name, data, len(data) // (width // 8), rate_hz, t0_ticks, "analog", width, value_bits,
                         zero, scale_nv, unit, acquisition=acquisition)


def analog_volts(name: str, values, rate_hz, t0_ticks=0, unit: str = "V", **acquisition) -> AnalogChannel:
    """Volts (floats) -> an "analog-f32" channel."""
    data = _packed(values, "f")
    return AnalogChannel(name, data, len(data) // 4, rate_hz, t0_ticks, "analog-f32", unit=unit,
                         acquisition=acquisition)


class OnDisk:
    """A channel's data kept in a file instead of memory (a long stream's bits): `Channel(name, OnDisk(path), n)`.
    write() copies it into the capture a chunk at a time, so a capture longer than memory can be written. len() is
    its size; slicing reads that range. `owner` is kept alive with it: a client's object whose release removes the
    file (oep-client-python 0.0.68 removes a stream's spool once nothing holds its channels)."""

    CHUNK = 1 << 22

    def __init__(self, path: str | Path, owner=None):
        self.path = Path(path)
        self._owner = owner

    def __len__(self) -> int:
        return self.path.stat().st_size

    def __getitem__(self, key):
        if not isinstance(key, slice) or key.step not in (None, 1):
            raise TypeError("OnDisk takes a plain slice")
        start, stop, _ = key.indices(len(self))
        with open(self.path, "rb") as f:
            f.seek(start)
            return f.read(max(0, stop - start))

    def copy_to(self, out, chunk_bytes: int | None = None) -> None:
        with open(self.path, "rb") as f:
            while chunk := f.read(chunk_bytes or self.CHUNK):
                out.write(chunk)


# ---------------- packing (C-speed paths of the standard library) ----------------

_TO_ASCII01 = bytes(0x31 if b & 1 else 0x30 for b in range(256))


def pack(samples: bytes | bytearray | memoryview) -> bytes:
    """One sample per byte (its bit 0 is the level) -> one bit per sample."""
    n = len(samples)
    if n == 0:
        return b""
    text = bytes(samples).translate(_TO_ASCII01)[::-1]         # sample 0 becomes the least significant digit
    return int(text, 2).to_bytes((n + 7) // 8, "little")


def unpack(ch: Channel) -> bytes:
    """One bit per sample -> one sample per byte (0 or 1)."""
    if ch.n == 0:
        return b""
    text = format(int.from_bytes(ch.bits, "little"), f"0{len(ch.bits) * 8}b")[::-1][: ch.n]
    return text.encode().translate(bytes(b - 0x30 if 0x30 <= b <= 0x31 else 0 for b in range(256)))


def _bit(data: bytes, b: int) -> bytes:
    return data.translate(bytes((x >> b) & 1 for x in range(256)))


def from_interleaved(data: bytes | bytearray | memoryview, names: list[str], width: int = 8,
                     positions: list[int] | None = None, n: int | None = None, step: int = 1, phase: int = 0) -> list[Channel]:
    """Channels from a probe's sample stream (oep-if-capture §1.1): each sample
    is `width` bits (1-128, any integer), sample i starts at stream bit i*width,
    channel k is bit positions[k] of it (default k); stream bit j is bit j % 8
    of byte j // 8. n: number of samples (default: all that fit). All channels
    get the same step and phase."""
    data = bytes(data)
    if not 1 <= width <= 128:
        raise ValueError(f"width {width}: must be 1-128")
    positions = list(range(len(names))) if positions is None else list(positions)
    if len(positions) != len(names) or any(not 0 <= q < width for q in positions):
        raise ValueError(f"positions {positions} do not fit {len(names)} channels of a {width}-bit sample")
    total = len(data) * 8 // width
    n = total if n is None else n
    if n > total:
        raise ValueError(f"{n} samples of {width} bits need {(n * width + 7) // 8} bytes, got {len(data)}")
    out = []
    for name, q in zip(names, positions):
        # 8 samples take `width` bytes: sample 8m + j's bit is bit (j*width + q) % 8 of byte m*width + (j*width + q) // 8
        col = bytearray(n)
        for j in range(min(8, n)):
            b = j * width + q
            col[j::8] = _bit(data[b // 8::width], b % 8)[:(n - j + 7) // 8]
        out.append(Channel(name, pack(col), n, step, phase))
    return out


# ---------------- files ----------------

PART_META = ("start_ns", "start_uncertainty_ns", "start_unix_ns", "start_unix_uncertainty_ns", "trigger_tick",
             "time_base_slipped")                       # a part's own facts (§3.3)
LAYOUTS = ("timeline", "segments")


@dataclass
class Part:
    """One part of a capture (wireskein-format §3.4): channels with contiguous ticks from the part's tick 0, its own
    facts (start_ns, trigger_tick, ...), and where it starts after the first part's tick 0 (required in a timeline).
    ticks: its length, when not the latest channel end (a reduced channel's last interval cut at the part's end)."""
    channels: list
    meta: dict = field(default_factory=dict)
    tick0: int | None = None
    ticks: int | None = None


def _entry(c, prefix: str) -> tuple[dict, bytes]:
    if isinstance(c, AnalogChannel):
        e = {"name": c.name, "file": f"{prefix}.{'f32' if c.encoding == 'analog-f32' else 'raw'}",
             "encoding": c.encoding, "n": c.n, "rate_hz": _terms(c.rate_hz, f"{c.name} rate_hz"),
             "t0_ticks": _terms(c.t0_ticks, f"{c.name} t0_ticks")}
        if c.encoding == "analog":
            e["width"] = c.width
            e.update({k2: v for k2, v in (("value_bits", c.value_bits), ("zero", c.zero), ("scale_nv", c.scale_nv))
                      if v is not None})
        if c.unit != "V":
            e["unit"] = c.unit
        data = c.data
    elif isinstance(c, ReducedChannel):
        e = {"name": c.name, "file": f"{prefix}.{c.encoding}", "encoding": c.encoding, "n": c.n, "step": c.step,
             "phase": c.phase, **({"start_level": c.start_level} if c.encoding == "change_latch" else {})}
        data = c.data
    elif isinstance(c, EventsChannel):
        e = {"name": c.name, "file": f"{prefix}.events", "encoding": "events", "n": c.n, "step": c.step,
             "phase": c.phase, "start_level": c.start_level, "events": c.count}
        data = c.data
    else:
        e = {"name": c.name, "file": f"{prefix}.bits", "encoding": "bits", "n": c.n, "step": c.step, "phase": c.phase}
        data = c.bits
    if c.acquisition:
        e["acquisition"] = c.acquisition
    return e, data


def write(path: str | Path, tick_hz: int | float | Fraction | tuple[int, int],
          channels: list[Channel | EventsChannel | ReducedChannel | AnalogChannel] | None = None,
          attachments: dict[str, str | bytes | dict | list] | None = None, *, capture_id: str | None = None,
          parts: list[Part] | None = None, layout: str = "timeline", lost: list[dict] | None = None,
          ticks: int | None = None, **meta) -> Path:
    """Write a .wireskein file (any name; SUFFIX is the usual one). tick_hz is the tick clock (a Fraction keeps an exact rate
    such as 160 MHz / 3). Either `channels` (one part) or `parts` (wireskein-format §3.4, with `layout`
    "timeline" or "segments"). meta: small JSON-able facts about the capture, e.g. probe; with `channels`,
    start_ns / start_uncertainty_ns / trigger_tick / time_base_slipped go to the part (PART_META; with `parts`, to
    the first part when it has none of its own).
    `ticks`: with `channels`, the part's length when not the latest channel end (Part.ticks).
    `lost`: what was lost while capturing ({"after_part", "reason", "stopped", "ticks"?}); any makes the capture
    incomplete (a failure, §3.4).
    attachments: free-form files stored as attach/<name> (see attach()). capture_id: the capture's id
    (a new one when not given; a conversion passes the original's on)."""
    path = Path(path)
    tick = _fraction(tick_hz)
    if capture_id is not None and not re.fullmatch(r"[0-9a-f]{32}", capture_id):
        raise ValueError(f"capture id {capture_id!r}: 32 lowercase hex digits")
    if (channels is None) == (parts is None):
        raise ValueError("give channels (one part) or parts")
    if parts is None:
        parts = [Part(channels, {k: meta.pop(k) for k in PART_META if k in meta}, 0, ticks)]
    elif any(k in meta for k in PART_META):           # a part's own facts in the capture's meta: the first part's
        parts = [Part(parts[0].channels, {**{k: meta.pop(k) for k in PART_META if k in meta}, **parts[0].meta},
                      parts[0].tick0, parts[0].ticks), *parts[1:]]
    if layout not in LAYOUTS or not parts:
        raise ValueError(f"layout {layout!r}: one of {', '.join(LAYOUTS)}, with one part or more")
    names0 = None
    out_parts, files = [], []
    for i, part in enumerate(parts):
        names = [c.name for c in part.channels]
        if len(set(names)) != len(names):
            raise ValueError(f"part {i}: channel names repeat: {names}")
        if names0 is not None and set(names) != names0:
            raise ValueError(f"part {i}: channels {sorted(names)}, part 0 has {sorted(names0)} (every part has the same)")
        names0 = set(names)
        if layout == "timeline" and part.tick0 is None:
            if i:
                raise ValueError(f"part {i}: a timeline part needs its tick0")
            part.tick0 = 0
        entries = []
        for k, c in enumerate(part.channels):
            e, data = _entry(c, f"part/{i}/ch/{k}")
            entries.append(e)
            files.append((e["file"], data))
        ends = [c.end(tick) if isinstance(c, AnalogChannel) else c.end for c in part.channels]
        ticks = max(ends, default=0)
        if part.ticks is not None:
            # no channel runs short of it, and no logic sample or interval begins at or after it (the last one is cut
            # there when it runs past)
            off = [c.name for c, e in zip(part.channels, ends) if not isinstance(c, AnalogChannel) and c.n
                   and e - c.step >= part.ticks]
            if off or part.ticks > ticks:
                raise ValueError(f"part {i}: {part.ticks} ticks, but its channels end at {max(ends, default=0)}"
                                 + (f" and samples of {off} begin after it" if off else ""))
            ticks = part.ticks
        out_parts.append({"ticks": ticks, **({"tick0": part.tick0} if part.tick0 is not None else {}),
                          "channels": entries, "meta": part.meta})
    lost = list(lost or [])
    for x in lost:
        if not isinstance(x.get("after_part"), int) or not -1 <= x["after_part"] < len(parts) or "reason" not in x:
            raise ValueError(f"a loss needs after_part (-1 .. {len(parts) - 1}) and a reason: {x!r}")
        x.setdefault("stopped", False)
        if x["after_part"] == len(parts) - 1:          # no part follows: the capture stopped there (§3.4)
            x["stopped"] = True
    head = {"id": capture_id or new_id(), "tick_hz": _terms(tick, "tick_hz"), "layout": layout,
            "complete": not lost, **({"lost": lost} if lost else {}), "parts": out_parts, "meta": meta}
    with whole_or_not(path) as at, zipfile.ZipFile(at, "w", zipfile.ZIP_DEFLATED, compresslevel=6) as z:
        z.writestr(zipfile.ZipInfo(IDENT, (1980, 1, 1, 0, 0, 0)), json.dumps({"format": FORMAT}), zipfile.ZIP_STORED)
        z.writestr(CAPTURE, json.dumps(head, indent=1, default=str))
        for name, data in files:
            if isinstance(data, OnDisk):          # a chunk at a time, zip64 when it is large
                info = zipfile.ZipInfo(name, (1980, 1, 1, 0, 0, 0))
                info.compress_type = _compression(data)
                info._compresslevel = DATA_LEVEL     # compress_level from 3.13, this name an alias of it there
                with z.open(info, "w", force_zip64=len(data) >= 1 << 31) as out:
                    pool = _parallel(out, len(data)) if info.compress_type == zipfile.ZIP_DEFLATED else None
                    try:
                        data.copy_to(out, PARALLEL_CHUNK if pool else OnDisk.CHUNK)
                    finally:
                        if pool:
                            pool.shutdown()
            else:
                z.writestr(name, data, _compression(data), DATA_LEVEL)
        for name, data in (attachments or {}).items():
            z.writestr(_attach_name(name), _encode(data))
    return path


PARALLEL_BYTES = 64 << 20  # a channel's data larger than this is deflated by every core (a 40 MB/s stream's 1.2 GB) ...
PARALLEL_CHUNK = 16 << 20  # ... read this much at a time ...
PARALLEL_PIECE = 1 << 20   # ... and cut into pieces of this, each deflated on its own and joined (below)


class _PiecesDeflate:
    """deflate in pieces at once (pigz's way): each piece a raw deflate stream ended by a sync flush (byte-aligned,
    not final), so the pieces joined are one stream; flush() adds the empty final block. Each piece starts without
    the one before as its dictionary: a little larger than one stream, the same bytes when inflated. zlib lets go of
    the GIL while it works, so threads do."""

    def __init__(self, pool, level: int):
        self.pool, self.level = pool, level

    def _piece(self, data) -> bytes:
        import zlib
        c = zlib.compressobj(self.level, zlib.DEFLATED, -15)
        return c.compress(data) + c.flush(zlib.Z_SYNC_FLUSH)

    def compress(self, data) -> bytes:
        view = memoryview(data)
        return b"".join(self.pool.map(self._piece, [view[i:i + PARALLEL_PIECE]
                                                    for i in range(0, len(view), PARALLEL_PIECE)]))

    def flush(self) -> bytes:
        return b"\x03\x00"                      # an empty final block (fixed Huffman): the stream's end


def _parallel(out, size: int):
    """For a large entry being written (zipfile's writer `out`, deflate): its compressor swapped for _PiecesDeflate
    over a thread a core -> the pool to shut down after, or None (small, one core, or a zipfile without the hook)."""
    import os
    workers = os.cpu_count() or 1
    if size < PARALLEL_BYTES or workers < 2 or not hasattr(out, "_compressor"):
        return None
    from concurrent.futures import ThreadPoolExecutor
    pool = ThreadPoolExecutor(workers, thread_name_prefix="wireskein-deflate")
    out._compressor = _PiecesDeflate(pool, DATA_LEVEL)
    return pool


DATA_LEVEL = 1            # a channel's data deflated fast: 2-3 x level 6's speed, a few hundred KB for 50 MB of a quiet,
                          # clocked or UART line either way (level 6 kept 1/2-1/4 of that); a 40 MB/s stream's GB waits on it
TRY_BYTES = 1 << 20       # a channel's data is deflated unless its first MiB does not shrink by a tenth


def _compression(data) -> int:
    """deflate, or stored for data that does not shrink (a noisy or floating line: deflating 37 MB of it takes 2.5 s
    and saves nothing, where a quiet or clocked line's 37 MB goes to a few hundred KB in 0.3 s)."""
    if len(data) < TRY_BYTES:
        return zipfile.ZIP_DEFLATED
    import zlib
    head = bytes(data[:TRY_BYTES])
    return zipfile.ZIP_STORED if len(zlib.compress(head, 1)) > 0.9 * len(head) else zipfile.ZIP_DEFLATED


# ---------------- attachments and notes ----------------

ATTACH, NOTES = "attach/", "notes/"


def _attach_name(name: str) -> str:
    if not name or name.startswith("/") or ".." in name.split("/"):
        raise ValueError(f"bad attachment name {name!r}")
    return ATTACH + name


def _encode(data) -> bytes:
    if isinstance(data, (bytes, bytearray, memoryview)):
        return bytes(data)
    if isinstance(data, str):
        return data.encode()
    return json.dumps(data, indent=1, ensure_ascii=False, default=str).encode()


def attach(path: str | Path, name: str, data: str | bytes | dict | list, replace: bool = False) -> None:
    """Store a free-form file in an existing .wireskein as attach/<name>: str as
    UTF-8 text, dict / list as JSON, bytes as they are. The channel data is
    not rewritten unless an existing attachment is replaced (replace=True)."""
    from . import _rust
    if _rust.on("attach"):
        return _rust.attach(path, name, _encode(data), replace)
    entry = _attach_name(name)
    with zipfile.ZipFile(path) as z:
        _check(z, path)
        exists = entry in z.namelist()
    if exists and not replace:
        raise FileExistsError(f"{path}: {entry} exists (replace=True to overwrite)")
    if exists:
        return _rewrite(path, entry, _encode(data))
    with appending(path) as z:
        z.writestr(entry, _encode(data))


def note(path: str | Path, content: str | dict | list, **fields) -> int:
    """Append one entry to the capture's log (never rewrites the others):
    {"time": ISO 8601, "content": ..., **fields}. Returns its number."""
    from . import _rust
    if _rust.on("note"):
        return _rust.note(path, content, fields)
    with zipfile.ZipFile(path) as z:
        _check(z, path)
        n = sum(1 for x in z.namelist() if x.startswith(NOTES)) + 1
    entry = {"time": datetime.datetime.now().astimezone().isoformat(timespec="seconds"), "content": content, **fields}
    with appending(path) as z:
        z.writestr(f"{NOTES}{n:04d}.json", json.dumps(entry, ensure_ascii=False, default=str))
    return n


def put(path: str | Path, entry: str, data: str | bytes | dict | list) -> None:
    """Store one entry (a defined part such as decode/annotations.json), replacing
    an older one. The capture itself (wireskein.json, capture.json, the channel
    data) cannot be written this way."""
    if not entry or entry.startswith("/") or ".." in entry.split("/") or entry.endswith("/"):
        raise ValueError(f"bad entry name {entry!r}")
    with zipfile.ZipFile(path) as z:
        _check(z, path)
        head = json.loads(z.read(CAPTURE)) if CAPTURE in z.namelist() else {}
        if entry in {IDENT, CAPTURE} | _channel_files(head):
            raise ValueError(f"{entry} is part of the capture itself")
        exists = entry in z.namelist()
    if exists:
        return _rewrite(path, entry, _encode(data))
    with appending(path) as z:
        z.writestr(entry, _encode(data))


def get(path: str | Path, entry: str) -> bytes | None:
    """One entry's bytes, or None."""
    with zipfile.ZipFile(path) as z:
        return z.read(entry) if entry in z.namelist() else None


MARKERS, MARKERS_FORMAT = "markers/markers.json", "wireskein-markers/1"
VERDICTS, VERDICTS_FORMAT = "verify/verdicts.json", "wireskein-verdicts/1"   # a run's verdicts (§5.8)
# the range of each part a viewer analyzes alone (§5.9)
VIEW_ANALYSIS, VIEW_ANALYSIS_FORMAT = "view/analysis.json", "wireskein-view-analysis/1"
# the callouts a viewer put over the waves (§5.10)
VIEW_CALLOUTS, VIEW_CALLOUTS_FORMAT = "view/callouts.json", "wireskein-view-callouts/1"
# the mask a viewer tests the persistence's sweeps against (§5.11)
VIEW_MASK, VIEW_MASK_FORMAT = "view/mask.json", "wireskein-view-mask/1"
MASK_POLYGONS_MAX, MASK_CORNERS_MAX = 32, 256


def markers(path: str | Path) -> list[dict]:
    """The markers (wireskein-format §5.2): [{"t", "end"?, "label", "note"?, ...}]."""
    data = get(path, MARKERS)
    if data is None:
        return []
    doc = json.loads(data)
    if doc.get("format") != MARKERS_FORMAT:
        raise ValueError(f"{path}: markers format {doc.get('format')!r}, this version reads {MARKERS_FORMAT!r}")
    out = doc.get("markers", [])
    n = len(read_header(path)["parts"])
    bad = [m for m in out if not 0 <= m.get("part", 0) < n]
    if bad:
        raise ValueError(f"{path}: markers of a part the file does not have (of {n}): {bad[:3]}")
    return out


def view_mask(path: str | Path) -> dict | None:
    """The mask a viewer keeps with the recording (wireskein-format §5.11), as `view_mask_of` reads it; None when
    the file has none."""
    data = get(path, VIEW_MASK)
    return None if data is None else view_mask_of(data)


def view_mask_of(data: bytes) -> dict | None:
    """A `view/mask.json` entry read as WireSkein's GUI reads it (wireskein-view's `mask::MaskFile::from_value`):
    {"line": str | None, "band": bool, "y_tol": float | None, "x_tol": float | None, "kept": {"line", "span", "lo",
    "hi"} | None, "polygons": [[[x, y], ...], ...]}, what does not read left out as if it were not there (a reach not
    a number at or above 0, a band kept whose edges are not of one length of finite numbers, a polygon not of 3 to
    256 finite corners each across the sweep 0 to 1; 32 polygons at most). None: not JSON, another format, or its
    `mask` not an object."""
    try:
        doc = json.loads(data)
    except ValueError:
        return None
    if not isinstance(doc, dict) or doc.get("format") != VIEW_MASK_FORMAT or not isinstance(doc.get("mask"), dict):
        return None
    m = doc["mask"]

    def num(v):
        return float(v) if isinstance(v, (int, float)) and not isinstance(v, bool) and math.isfinite(v) else None

    def reach(k):
        v = num(m.get(k))
        return v if v is not None and v >= 0 else None

    def corners(p):
        if not isinstance(p, list) or not 3 <= len(p) <= MASK_CORNERS_MAX:
            return None
        out = []
        for c in p:
            xy = [num(x) for x in c] if isinstance(c, list) and len(c) == 2 else [None]
            if None in xy or not 0 <= xy[0] <= 1:
                return None
            out.append(xy)
        return out

    kept = m.get("kept")
    if isinstance(kept, dict):
        lo, hi, span = kept.get("lo"), kept.get("hi"), num(kept.get("span"))
        edges = [num(x) for x in lo + hi] if isinstance(lo, list) and isinstance(hi, list) else [None]
        ok = (isinstance(kept.get("line"), str) and span is not None and span > 0 and lo and len(lo) == len(hi)
              and None not in edges)
        kept = {"line": kept["line"], "span": span, "lo": edges[:len(lo)], "hi": edges[len(lo):]} if ok else None
    else:
        kept = None
    polys = [c for c in map(corners, m.get("polygons") if isinstance(m.get("polygons"), list) else [])
             if c is not None][:MASK_POLYGONS_MAX]
    return {
        "line": m["line"] if isinstance(m.get("line"), str) else None,
        "band": m["band"] if isinstance(m.get("band"), bool) else True,
        "y_tol": reach("y_tol"),
        "x_tol": reach("x_tol"),
        "kept": kept,
        "polygons": polys,
    }


def add_markers(path: str | Path, items: list[dict], by: str) -> None:
    """Put markers of one's own ("by": a tool's name) in place of that one's earlier ones; others' markers stay."""
    if not by or by in ("viewer",):
        raise ValueError(f"by names the tool that places them (not {by!r})")
    keep = [m for m in markers(path) if m.get("by") != by]
    set_markers(path, keep + [{**m, "by": by} for m in items])


def set_markers(path: str | Path, items: list[dict]) -> None:
    """Replace the markers. Each needs "t" (ticks) and "label"; "end" makes it a span; "part" the part its ticks are
    of (wireskein-format §5.2: in a file of several parts always written, 0 when not given)."""
    n = len(read_header(path)["parts"])
    clean = []
    for m in items:
        if not isinstance(m.get("t"), (int, float)) or not isinstance(m.get("label"), str):
            raise ValueError(f"a marker needs a number t and a text label: {m!r}")
        if m.get("end") is not None and not isinstance(m["end"], (int, float)):
            raise ValueError(f"marker end must be a number: {m!r}")
        part = m.get("part")
        if part is not None and (not isinstance(part, int) or isinstance(part, bool) or not 0 <= part < n):
            raise ValueError(f"marker part must be a part of the file (0 .. {n - 1}): {m!r}")
        m = {k: v for k, v in m.items() if v is not None}
        if n > 1:
            m["part"] = part or 0
        clean.append(m)
    put(path, MARKERS, json.dumps({"format": MARKERS_FORMAT, "markers": clean}, ensure_ascii=False, indent=1))


def attachments(path: str | Path) -> dict[str, bytes]:
    with zipfile.ZipFile(path) as z:
        return {x[len(ATTACH):]: z.read(x) for x in z.namelist() if x.startswith(ATTACH)}


def notes(path: str | Path) -> list[dict]:
    with zipfile.ZipFile(path) as z:
        return [json.loads(z.read(x)) for x in sorted(x for x in z.namelist() if x.startswith(NOTES))]


def extras(path: str | Path) -> dict[str, bytes]:
    """Every entry but the capture itself (attach/, notes/ and parts this
    version does not know), as stored: to carry them into another file."""
    with zipfile.ZipFile(path) as z:
        head = json.loads(z.read(CAPTURE)) if CAPTURE in z.namelist() else {}
        own = {IDENT, CAPTURE} | _channel_files(head)
        return {x: z.read(x) for x in z.namelist() if x not in own and not x.endswith("/")}


ANNOTATIONS, ANNOTATIONS_FORMAT = "decode/annotations.json", "wireskein-annotations/1"
ALIGNMENT, ALIGNMENT_FORMAT = "attach/alignment.json", "wireskein-alignment/1"


def _in(t, s0, s1) -> bool:
    return isinstance(t, (int, float)) and not isinstance(t, bool) and s0 <= t <= s1


def cut_extras(extras: dict[str, bytes], part: int, s0: int, s1: int,
               channels: set[str] | None = None) -> dict[str, bytes]:
    """The entries carried into a file of one part made of ticks [s0, s1] of the source's part `part`
    (wireskein-format §5.4: convert --part K, --from / --to): the markers, verdicts, annotation rows, the range
    analyzed (view/analysis.json) and the callouts (view/callouts.json, a `line` not written made null) of that part only, their ticks from s0 and their part 0; a point (a marker's t, an item without e) kept from s0 to s1, both ends
    in; a marker's or verdict's span cut to the window when it shares some of it, an annotation item kept only when it
    lies wholly inside (an item has no way to say it was cut); a row's `near` naming a channel not written (`channels`) made null;
    attach/alignment.json's offsets moved to the new tick 0. Notes, other attachments, entries of a format this
    version does not know and unknown entries go as they are."""
    out = dict(extras)
    num = lambda v: isinstance(v, (int, float)) and not isinstance(v, bool)   # noqa: E731
    for entry, fmt, key in ((MARKERS, MARKERS_FORMAT, "markers"), (VERDICTS, VERDICTS_FORMAT, "verdicts"),
                            (VIEW_ANALYSIS, VIEW_ANALYSIS_FORMAT, "ranges"),
                            (VIEW_CALLOUTS, VIEW_CALLOUTS_FORMAT, "callouts")):
        if entry not in out:
            continue
        doc = json.loads(out[entry])
        if isinstance(doc, dict) and doc.get("format") == fmt:
            kept = []
            for m in doc.get(key, []):
                if m.get("part", 0) != part or not num(m.get("t")):
                    continue
                t, end = m["t"], m.get("end")
                if not num(end) or end == t:
                    if not _in(t, s0, s1):
                        continue
                    m = {**m, "t": t - s0, **({"end": end - s0} if num(end) else {})}
                else:
                    lo, hi = min(t, end), max(t, end)
                    if not (lo < s1 and hi > s0):
                        continue
                    m = {**m, "t": max(lo, s0) - s0, "end": min(hi, s1) - s0}
                if "part" in m:
                    m["part"] = 0
                # a callout's tip on a line not written goes to the time axis; its other arrows cut as its first
                if key == "callouts" and channels is not None and m.get("line") is not None \
                        and m["line"] not in channels:
                    m["line"] = None
                if key == "callouts" and isinstance(m.get("more"), list):
                    more = []
                    for x in m["more"]:
                        if not isinstance(x, dict) or not num(x.get("t")):
                            continue
                        xt, xe = x["t"], x.get("end")
                        if not num(xe) or xe == xt:
                            if not _in(xt, s0, s1):
                                continue
                            x = {**x, "t": xt - s0, **({"end": xe - s0} if num(xe) else {})}
                        else:
                            lo, hi = min(xt, xe), max(xt, xe)
                            if not (lo < s1 and hi > s0):
                                continue
                            x = {**x, "t": max(lo, s0) - s0, "end": min(hi, s1) - s0}
                        if channels is not None and x.get("line") is not None and x["line"] not in channels:
                            x["line"] = None
                        more.append(x)
                    m["more"] = more
                kept.append(m)
            out[entry] = json.dumps({**doc, key: kept}, ensure_ascii=False, indent=1).encode()
    if ANNOTATIONS in out:
        doc = json.loads(out[ANNOTATIONS])
        if isinstance(doc, dict) and doc.get("format") == ANNOTATIONS_FORMAT:
            rows = []
            for r in doc.get("rows", []):
                if r.get("part", 0) != part:
                    continue
                items = []
                for it in r.get("items", []):
                    s, e = it.get("s"), it.get("e")
                    if _in(s, s0, s1) and (e is None or _in(e, s0, s1)):
                        items.append({**it, "s": s - s0, **({"e": e - s0} if e is not None else {})})
                r = {**r, "items": items}
                if "part" in r:
                    r["part"] = 0
                if channels is not None and r.get("near") is not None and r["near"] not in channels:
                    r["near"] = None
                rows.append(r)
            out[ANNOTATIONS] = json.dumps({**doc, "rows": rows}, ensure_ascii=False, separators=(",", ":")).encode()
    if ALIGNMENT in out and s0:
        doc = json.loads(out[ALIGNMENT])
        if isinstance(doc, dict) and doc.get("format") == ALIGNMENT_FORMAT:
            # a + b t in the source's ticks; t = t' + s0: a' = a + (b - 1) s0 for the file's own ticks, a + b s0 for
            # another file's
            for key, back in (("channels", 1), ("files", 0)):
                for c in (doc.get(key) or {}).values():
                    if isinstance(c, dict) and num(c.get("offset_ticks")) and num(c.get("scale")):
                        c["offset_ticks"] = c["offset_ticks"] + (c["scale"] - back) * s0
            out[ALIGNMENT] = json.dumps(doc, indent=1).encode()
    return out


def _rewrite(path: str | Path, entry: str, data: bytes) -> None:
    """The file with one entry in place of the older one of its name."""
    with whole_or_not(path) as tmp, zipfile.ZipFile(path) as src, \
            zipfile.ZipFile(tmp, "w", zipfile.ZIP_DEFLATED, compresslevel=6) as dst:
        for info in src.infolist():
            if info.filename != entry:
                dst.writestr(info, src.read(info))
        dst.writestr(entry, data)


@contextlib.contextmanager
def whole_or_not(path: str | Path):
    """Where to write a file that is put at `path` once it is whole: a disk that fills up, or a capture that cannot be
    written that way, leaves the file that was there."""
    path = Path(path)
    at = path.resolve() if path.is_symlink() else path          # (through a link: the file it leads to)
    part = at.with_name(f".{at.name}.{os.getpid()}.part")
    try:
        old = at.stat().st_mode if at.exists() else None
        if old is not None and (not at.is_file() or not os.access(at, os.W_OK)):
            raise OSError                                       # a device, a pipe, one that may not be written
        part.touch()
        if old is not None:
            os.chmod(part, stat.S_IMODE(old))
    except OSError:                  # (a folder that takes no new file: over the old one, if that may be written)
        yield path
        return
    try:
        yield part
        os.replace(part, at)
    except BaseException:
        part.unlink(missing_ok=True)
        raise


@contextlib.contextmanager
def appending(path: str | Path):
    """The zip open to add entries at its end. They go over the zip's list of its entries, written again after them:
    where that fails (a disk full), the list is put back where it was, or the file could not be opened any more."""
    with zipfile.ZipFile(path) as z:
        start = z.start_dir
    with open(path, "rb") as f:
        f.seek(start)
        list_ = f.read()
    try:
        with zipfile.ZipFile(path, "a", zipfile.ZIP_DEFLATED) as z:
            yield z
    except BaseException:
        with open(path, "r+b") as f:                            # (its room is the file's already)
            f.seek(start)
            f.write(list_)
            f.truncate(start + len(list_))
        raise


def sniff(path: str | Path) -> str | None:
    """What a file is, by its content (wireskein-format §2.3): "wireskein",
    "sr" (a sigrok session), "vcd" (a Value Change Dump), "csv" (the lines as CSV, as convert OUT.csv writes them),
    "isf", "trc", "saleae" or "bin" (what Tektronix's, LeCroy's, Logic 2, Keysight's, RIGOL's or Siglent's save),
    or None. A WireSkein file of a version this one does not know is "wireskein" too; read_header() says why it cannot
    read it."""
    try:
        with open(path, "rb") as f:
            head = f.read(4096)
        if head[:4] != b"PK\x03\x04":                 # not a zip: a VCD or a CSV (text) or nothing we read
            if (k := wave(head)) is not None:
                return k
            from ._engine.csvio import looks_like
            if looks_like(head):
                return "csv"
            text = head.decode("utf-8", "replace").lstrip()
            import re
            return "vcd" if re.match(r"\$(date|version|timescale|comment|scope|var)\b", text) else None
        with zipfile.ZipFile(path) as z:
            names = set(z.namelist())
            if IDENT in names:
                fmt = json.loads(z.read(IDENT)).get("format", "")
                if isinstance(fmt, str) and fmt.startswith("wireskein/"):
                    return "wireskein"
            return "sr" if {"version", "metadata"} <= names else None
    except (OSError, zipfile.BadZipFile, ValueError, AttributeError):
        return None


def wave(head: bytes) -> str | None:
    """Which of the files a channel each the first bytes are of (wireskein-io's `waves::kind_of`)."""
    if head.startswith(b"<SALEAE>"):
        return "saleae"
    if b"WAVEDESC" in head[:64]:
        return "trc"
    if head[:2] in (b"AG", b"RG") and all(c in b"0123456789 \0" for c in head[2:4]) and any(
            128 <= int.from_bytes(head[at:at + 4], "little") <= 1024 for at in (12, 16)):
        return "bin"
    word = [int.from_bytes(head[at:at + 4], "little") for at in (0, 4, 8, 12, 16, 20, 0x20, 0x48, 0x70, 0x98)]
    if word[0] == 4 and 0x400 <= word[1] <= 0x100000 and max(word[2:6]) <= 1 and max(word[6:]) <= 16:
        return "bin"                             # (a Siglent's, format 4)
    text = head[:512].lstrip().removeprefix(b":").upper()
    return "isf" if text.startswith((b"WFMP", b"WFMO", b"BYT_N")) else None


def not_known(path: str | Path) -> str:
    """Why a file is none sniff() knows, in words (as wireskein-io's `not_read_at`): not there, empty, cut short, or
    another kind of file."""
    path = Path(path)
    if path.is_dir():
        return "a directory, not a file"
    try:
        with open(path, "rb") as f:
            head = f.read(4096)
        if not head:
            return "an empty file"
        if head[:4] == b"PK\x03\x04":
            zipfile.ZipFile(path).close()
    except FileNotFoundError:
        return "no such file"
    except PermissionError:
        return "not allowed to read it"
    except (OSError, zipfile.BadZipFile, ValueError, NotImplementedError):
        return "a WireSkein file or a .sr cut short or damaged (a zip whose list of entries cannot be read)"
    from ._engine.csvtable import of_other_values
    if of_other_values(head):
        return ("a table, but not one of times and values: its first column is the times (in seconds, or with their "
                "unit in its name, as time_us), going forward, and each column after it a line's values, in numbers")
    return ("not a WireSkein file, a sigrok session (.sr), a VCD, a CSV of times and values, nor a wave as an "
            "oscilloscope or Logic 2 saves it (.isf, .trc, .bin) (another format: convert it to a WireSkein file with "
            "wireskein.capture)")


TICKS_MAX = 1 << 56           # the longest a part can be, and the largest tick a file may name (§3.4)

_MISHAPS = (LookupError, TypeError, AttributeError, ArithmeticError, EOFError, NotImplementedError, RecursionError,
            MemoryError, RuntimeError, zlib.error, zipfile.BadZipFile)


@contextlib.contextmanager
def readable(path):
    """A file with something wrong in it (a tool's mistake, a download cut short) refused in words: whatever its
    reading trips over is a ValueError that names the file."""
    from . import _rust
    try:
        yield
    except _rust.NoCore:                        # nothing to do with the file
        raise
    except _MISHAPS as e:
        said = f"no {e}" if isinstance(e, KeyError) and " " not in str(e) else (e.args[0] if e.args else type(e).__name__)
        raise ValueError(f"{path}: cannot be read: {said}") from e
    except OSError as e:
        if e.errno != errno.EINVAL:             # not there, not allowed, a disk's: as they are
            raise
        raise ValueError(f"{path}: cannot be read: it points to a place before its start") from e
    except ValueError as e:
        if str(path) in str(e):
            raise
        raise ValueError(f"{path}: {e}") from e


def plain(names: list[str], safe) -> list[str]:
    """Names as a form writes them that cannot hold any text: safe(name) of each, each its own (a later one of a name
    NAME_2). The form's own part keeps the names as they are ("names", in the same order: own_names)."""
    taken, out = set(), []
    for n in map(safe, names):
        own, k = n, 2
        while own in taken:
            own, k = f"{n}_{k}", k + 1
        taken.add(own)
        out.append(own)
    return out


def own_names(names: list[str], extra: dict) -> list[str]:
    """The names WireSkein's own part of a form keeps in place of those the form has, in order; those it has when that
    keeps none, or not as many. Each its own (distinct)."""
    own = extra.get("names")
    own = [n for n in own if isinstance(n, str)] if isinstance(own, list) else []
    return distinct(own if len(own) == len(names) else names)


def spaced(c: str) -> bool:
    """Whether a character is a space of any kind or a control one (as wireskein-io's writers take it)."""
    return c.isspace() or unicodedata.category(c) == "Cc"


def distinct(names: list[str]) -> list[str]:
    """Names made each its own: a later one of a name is "NAME (2)", then "NAME (3)". (A line is told by its name
    everywhere; another tool's file may name two the same.)"""
    taken, out = set(), []
    for n in names:
        if n in taken:
            k = 2
            while f"{n} ({k})" in taken or f"{n} ({k})" in names:
                k += 1
            n = f"{n} ({k})"
        taken.add(n)
        out.append(n)
    return out


def check_rate(r, what: str) -> None:
    """ValueError unless r is a rate, up to a sample a femtosecond."""
    if not 0 < r <= 10**15:
        raise ValueError(f"{what} is {r} Hz")


def check_span(ticks, tick0=None) -> None:
    """ValueError unless a part can be as long as this and start there."""
    if type(ticks) is not int or not 0 <= ticks <= TICKS_MAX:
        raise ValueError(f"{ticks!r} ticks long")
    if tick0 is not None and (type(tick0) is not int or abs(tick0) > 1 << 61):
        raise ValueError(f"starts at tick {tick0!r}")


def _check(z: zipfile.ZipFile, path) -> None:
    """ValueError unless z is a WireSkein file of this version."""
    if IDENT not in z.namelist():
        raise ValueError(f"{path}: not a WireSkein file (no {IDENT})")
    with readable(path):
        fmt = json.loads(z.read(IDENT)).get("format")
    if fmt != FORMAT:
        raise ValueError(f"{path}: format {fmt!r}; this version of wireskein reads {FORMAT!r} only")


def read_header(path: str | Path) -> dict:
    """capture.json of a WireSkein file (ValueError: not one, a newer version, or no capture in it)."""
    with readable(path), zipfile.ZipFile(path) as z:
        _check(z, path)
        if CAPTURE not in z.namelist():
            raise ValueError(f"{path}: holds no capture")
        head = json.loads(z.read(CAPTURE))
        _check_head(head, path)
    return head


def _check_head(head: dict, path) -> None:
    """ValueError for a capture.json against the reader's rules (wireskein-format §3, §3.4): `complete` is a boolean and
    `lost` agrees with it, `layout` is one of LAYOUTS, there is a part, and every part of a timeline has its tick0;
    its rate and its parts' lengths are ones that can be."""
    if not isinstance(head.get("complete"), bool):
        raise ValueError(f"{path}: capture.json has no complete (true / false): not a file to read as complete")
    if head["complete"] == bool(head.get("lost")):
        raise ValueError(f"{path}: complete is {head['complete']} but lost has {len(head.get('lost') or [])} entries")
    if head.get("layout") not in LAYOUTS:
        raise ValueError(f"{path}: layout {head.get('layout')!r}: one of {', '.join(LAYOUTS)}")
    parts = head.get("parts")
    if not isinstance(parts, list) or not parts:
        raise ValueError(f"{path}: capture.json has no parts")
    if head["layout"] == "timeline" and any("tick0" not in p for p in parts):
        raise ValueError(f"{path}: a timeline part without its tick0")
    for p in parts:
        if not isinstance(p.get("channels"), list):
            raise ValueError(f"{path}: a part without channels")
        for c in p["channels"]:
            if not isinstance(c.get("name"), str):
                raise ValueError(f"{path}: a channel's name is {json.dumps(c.get('name'))}, not text")
            for k in ("n", "step", "phase", "start_level"):
                if k in c and (type(c[k]) is not int or c[k] < 0):
                    raise ValueError(f"{path}: {c['name']}: its {k} is {json.dumps(c[k])}")
    t = head.get("tick_hz")
    if not (isinstance(t, list) and len(t) == 2 and all(type(x) is int and x > 0 for x in t)):
        raise ValueError(f"{path}: tick_hz is {json.dumps(t)}")
    try:
        check_rate(tick_hz(head), "the tick rate")
        for p in parts:
            check_span(p["ticks"], p.get("tick0"))
    except ValueError as e:
        raise ValueError(f"{path}: {e}") from None


def _channel_files(head: dict) -> set:
    return {c.get("file") for p in head.get("parts", []) for c in p.get("channels", [])}


def skipped(head: dict) -> list[dict]:
    """Channels whose encoding this version does not read: [{"name", "encoding"}] (of the part read(), or of every
    part of a raw header)."""
    chans = head["channels"] if "channels" in head else [c for p in head.get("parts", []) for c in p["channels"]]
    seen, out = set(), []
    for c in chans:
        if c.get("encoding") not in ENCODINGS and c.get("name") not in seen:
            seen.add(c.get("name"))
            out.append({"name": c.get("name"), "encoding": c.get("encoding")})
    return out


def part_view(head: dict, part: int) -> dict:
    """capture.json seen from one part: the capture's keys, that part's channels / ticks / tick0, the capture's and
    the part's meta together, and which part of how many."""
    p = head["parts"][part]
    view = {k: v for k, v in head.items() if k != "parts"}
    view.update(channels=p["channels"], ticks=p["ticks"], meta={**head.get("meta", {}), **p.get("meta", {})},
                part=part, n_parts=len(head["parts"]))
    if "tick0" in p:
        view["tick0"] = p["tick0"]
    return view


def read(path: str | Path, analog: bool = True, part: int | None = None,
         raw: dict | None = None) -> tuple[dict, list[Channel | EventsChannel | AnalogChannel]]:
    """(header, channels) of one part (wireskein-format §3.4): Channel for logic, AnalogChannel for analog (left
    out with analog=False), EventsChannel for a logic line kept as its changes. The header is part_view(): the
    capture's keys (complete, lost, layout), that part's channels and ticks, the capture's and part's meta merged.
    header["tick_hz"] is [numerator, denominator]. A capture of several parts needs `part` (never the first one
    silently). Channels of an encoding this version does not read are left out (never read as something else);
    skipped(header) names them. raw: the file's header already read (read_parts reads it once for every part)."""
    raw = raw if raw is not None else read_header(path)
    n = len(raw["parts"])
    if part is None:
        if n > 1:
            raise ValueError(f"{path}: {n} parts ({raw.get('layout')}): read one with part=, or all with read_parts()")
        part = 0
    if not 0 <= part < n:
        raise ValueError(f"{path}: {no_part(part, n)}")
    with readable(path):
        head = part_view(raw, part)
    chans = []
    with readable(path), zipfile.ZipFile(path) as z:
        for c in head["channels"]:
            enc = c.get("encoding")
            if enc == "bits":
                chans.append(Channel(c["name"], z.read(c["file"]), c["n"], c["step"], c["phase"],
                                     c.get("acquisition", {})))
            elif enc in REDUCTIONS:
                chans.append(ReducedChannel(c["name"], enc, z.read(c["file"]), c["n"], c["step"], c["phase"],
                                            c.get("start_level", 0), c.get("acquisition", {})))
            elif enc == "events":
                chans.append(EventsChannel(c["name"], z.read(c["file"]), c["n"], c["step"], c["phase"],
                                           c["start_level"], c["events"], c.get("acquisition", {})))
            elif enc in ("analog", "analog-f32") and analog:
                chans.append(AnalogChannel(c["name"], z.read(c["file"]), c["n"], Fraction(*c["rate_hz"]),
                                           Fraction(*c["t0_ticks"]), enc, c.get("width", 16), c.get("value_bits"),
                                           c.get("zero"), c.get("scale_nv"), c.get("unit", "V"),
                                           c.get("acquisition", {})))
    return head, chans


def read_parts(path: str | Path, analog: bool = True) -> list[tuple[dict, list]]:
    """Every part: [(header seen from it, its channels)] in order (the header and the zip read once)."""
    raw = read_header(path)
    return [read(path, analog, k, raw) for k in range(len(raw["parts"]))]


def tick_hz(head: dict) -> Fraction:
    return Fraction(*head["tick_hz"])
