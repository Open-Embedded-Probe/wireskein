"""Staged engine: survey -> pin classes -> typed streams -> protocol plugins by
input type -> scores -> explanation packing -> verdicts.

Plugins declare the stream type they consume and never touch edges:

    frames.startstop  -> i2c, sync_unknown
    frames.select     -> spi, sync_unknown
    frames.gap        -> spi, sync_unknown
    chars             -> uart, lin, dmx512
    line              -> rgb_led, onewire, ir_nec (one line by pulse widths)
    bytes             -> lines, nmea, modbus_rtu, markers (upper layers, reused)

Undecidable choices inside a stage (sampling edge when data changes midway,
the delimiter family) are kept as sibling streams; plugins score each and the
packing picks. Outputs use the same shapes as the flat engine so the same
evaluation applies.
"""

from __future__ import annotations

import math
import time
from dataclasses import dataclass, replace
from functools import lru_cache

import numpy as np

from . import beside, halved
from . import kernels as K
from . import views as V
from .views import BOUNCE_TICKS
from . import methods
from . import plugins_uartlike as UL
from . import timing, typed
from .analyzers.pulse import DhtPlugin, NecPlugin, OneWirePlugin, RgbLedPlugin
from .analyzers.pwmcode import DshotPlugin, OokPlugin, coded
from .swim import SwimPlugin
from .cec import CecPlugin
from .usbpd import UsbPdPlugin
from .spdif import SpdifPlugin
from .dali import DaliPlugin
from .dcc import DccPlugin
from .sent import SentPlugin
from .j1850 import J1850Plugin
from .sdmmc import SdmmcPlugin
from .i2s import I2sPlugin
from .jtag import JtagPlugin
from .cjtag import CjtagPlugin
from .model import Capture
from .pulsecode import pulses as code_pulses
from . import survey as survey_mod
from .scoring import (DefaultScorer, degenerate, divided, one_pulse, pulse_coded, pulse_train, steady, tones,
                      lines_of_text, two_values, value_bits)
from .stack import Node, Stream, explanations
from .taxonomy import Group, classify
from .declarative import SELECT_USED, load_all
from .export import _hex, ten_bit
from .rvswd import SwioPlugin


CLAIM_COST = 0.3  # a hypothesis must beat this per channel to be worth claiming
I2C_SURE = 0.9    # an I2C read this well is no SPI with a select


@dataclass
class Claim:
    protocol: str
    roles: dict
    params: dict
    total: float
    margin: float
    verdict: str            # confirmed / likely / ambiguous
    node: Node
    runner_up: Node | None
    bus: str | None = None  # the bus a target's claim is on, when several targets share its lines (shared_buses)
    held: bool = False      # kept from confirmed whatever its score (an SPI bus whose selects are open)
    upper: object = None    # what the upper stage gave it (wireskein._upper.Upper)


def i2c_addresses(txs: list[dict]) -> float | None:
    """How much an I2C reading's transactions look like a real bus's: few addresses, repeatedly, acknowledged at
    least sometimes (the share of the two busiest addresses, by the number of transactions); None under 3."""
    txs = [t for t in txs if t.get("addr") is not None]
    if len(txs) < 3:
        return None
    _, cnt = np.unique([t["addr"] for t in txs], return_counts=True)
    top2 = float(np.sort(cnt)[::-1][:2].sum() / len(txs))
    acked = float(np.mean([t.get("addr_ack", False) for t in txs]))
    return top2 * (1 - 0.5 ** (len(txs) / 3)) * (1.0 if acked > 0 else 0.3)


def ten_bit_items(items: list[dict]) -> list[dict]:
    """An I2C reading's transactions with 10-bit addresses (export.ten_bit, as the hints' `addr_bits` 10 has them
    written): its address and its acknowledgement, the fields i2c_addresses reads."""
    return ten_bit([{"addr": t.get("addr"), "rw": t.get("rw"), "addr_ack": t.get("addr_ack"),
                     "bytes": _hex(t.get("bytes", [])), "acks": [bool(x) for x in t.get("acks", [])],
                     **({"start_cond": t["start_cond"]} if "start_cond" in t else {})}
                    for t in items if "addr" in t])


def regrade(c: Claim, total: float, margin: float) -> str:
    """A claim's verdict again at a raised score and margin (after the upper stage), by the rule that gave it."""
    if c.verdict in ("unknown-sync", "named"):
        return c.verdict
    v = _verdict(total, margin, c.runner_up is not None)
    return "likely" if c.held and v == "confirmed" else v


def channel_labels(nodes: list[Node]) -> dict[str, tuple]:
    """channel -> (analyzer, role, key params) under an explanation."""
    out = {}
    for n in nodes:
        key = ()
        if n.analyzer == "uart":
            key = (round(n.params["baud"] / 1000, 0), n.params["idle"])
        elif n.analyzer == "spi" and getattr(n, "members", None):
            for m, _ in n.members:                  # a bus of several targets: as its targets' claims label them
                out.update(channel_labels([m]))
            continue
        elif n.analyzer == "spi":
            key = (n.params["sample_edge"],)
        for role, ch in n.roles.items():
            out[ch] = (n.analyzer, role, key)
    return out


def changed_channels(a: list[Node], b: list[Node]) -> int:
    la, lb = channel_labels(a), channel_labels(b)
    return sum(1 for ch in set(la) | set(lb) if la.get(ch) != lb.get(ch))


# confirmed: a score and a margin over the next reading. 0.85/0.15 always; under 0.85, 0.80/0.25 and 0.60/0.50 where
# there is a next reading on those lines and this one is that far ahead of it (a reading far ahead of a real rival
# is sure though its own evidence is short): on the tuning side all right. With no rival the margin is only the
# score less the explanation's own floor and says nothing more: 0.85 holds (a UART of a wrong frame format at 0.83)
CONFIRMED = ((0.85, 0.15),)
CONFIRMED_OVER_RIVAL = ((0.80, 0.25), (0.60, 0.50))


def verdict(total: float, margin: float, rival: bool = False) -> str:
    if any(total >= s and margin >= m for s, m in CONFIRMED + (CONFIRMED_OVER_RIVAL if rival else ())):
        return "confirmed"
    if total >= 0.6 and margin >= 0.05:
        return "likely"
    return "ambiguous"


def _verdict(total: float, margin: float, rival: bool) -> str:
    """The verdict step (methods "verdict": fn(total, margin)) when swapped; else the engine's own, which knows whether
    the claim has a rival reading."""
    f = methods.get("verdict", None)
    return f(total, margin) if f is not None else verdict(total, margin, rival)


def q(n: float, scale: float = 8.0) -> float:
    return 1.0 - math.exp(-n / scale)


@dataclass
class Ctx:
    cap: Capture
    tx: object          # Taxonomy
    sv: object          # Survey
    # the capture as given, where `cap` is a view of it (a line with its pulses out: _async_at): scoring.divided
    # looks at the line as captured as well
    raw: Capture | None = None


# ---------------- sync plugins ----------------

SYNC_UNKNOWN_CHANGES = 0.1  # data changes a bit, the quietest line's, for a whole score
SYNC_UNKNOWN_BITS = 8      # the commonest frame this many bits or more for a whole score
SYNC_UNKNOWN_PAIR = 0.6     # data lines keeping to the clock this closely (survey's data_score) for a whole score


class SyncUnknownPlugin:
    """Clock + data with a consistent frame length that no known plugin claims.
    Reported as a separate kind of result, never as a known protocol."""
    name = "sync_unknown"
    consumes = ("frames.startstop", "frames.select", "frames.gap")

    def run(self, c: Ctx, fr: typed.Frames, g):
        sb = fr.source
        lens = np.diff(fr.bounds, axis=1).ravel()
        lens = lens[lens > 2]
        if len(lens) < 4:
            return []
        vals, cnt = np.unique(lens, return_counts=True)
        order = np.argsort(cnt)[::-1]
        top = [(int(vals[i]), int(cnt[i])) for i in order[:4]]
        share = float(cnt[order[:2]].sum() / len(lens))
        clk = c.sv.clocks[sb.clock].clock_score
        pair = float(np.mean([c.sv.pairs[(sb.clock, d)].data_score for d in sb.data]))
        m = {"frame_bits": top, "share_top2": share, "frames": int(len(lens)), "clk": clk, "pair": pair,
             "delimiter": fr.delimiter}
        # "Unknown" means "not explained by the known framings": discount by how
        # well the same frames fit I2C (9n, +1) or SPI (8n) word lengths.
        # every known framing of the same bits counts, not only this delimiter's
        known = getattr(sb, "_known_fit", None)       # the same for every delimiter of these bits: once
        views = []
        if known is None:
            known = 0.0
            # all views of the same clock/data, with or without the select candidate
            views = [typed.frames_gap(sb), typed.frames_startstop(c.cap, sb).closed()]
            if sb.select:
                views.append(methods.get("select_frames", typed.frames_select)(c.cap, c.sv, sb))
        for v in views:
            ln = np.diff(v.bounds, axis=1).ravel()
            ln = ln[ln > 0]
            if len(ln) == 0:
                continue
            if v.delimiter == "startstop":
                fit, chance = float(np.mean(np.isin(ln % 9, (0, 1)))), 2 / 9
            else:
                fit, chance = float(np.mean(ln % 8 == 0)), 1 / 8
            known = max(known, max(0.0, (fit - chance) / (1 - chance)))  # above chance only
        try:
            sb._known_fit = known
        except AttributeError:
            pass
        m["known_fit"] = known
        # and only as far as its lines keep to the clock: a UART line at a third of a free clock's rate keeps to it at
        # 0.3 by chance (2026-11-21, synth-uartlike-30 with spikes: 0.70 unknown beside the UART's 0.67)
        # and frames of a few bits are a noise's pieces (a clock's bursts cut by spikes: hundreds of 3-bit "frames",
        # 2026-11-21, protomix-12 with crosstalk), no bus's words: whole from 8 bits on
        # and every data line carries something: one changing about once a transfer (a GPIO expander's output, set
        # once an I2C write: a change in 37 bits, sigrok-dumps' mcp23017) is no bus's data - the changes a bit of the
        # quietest line, whole from SYNC_UNKNOWN_CHANGES
        nbits = max(1, sb.bits.shape[1] - 1)
        ch_bit = min(float(np.count_nonzero(np.diff(row.astype(np.int8)))) for row in sb.bits) / nbits
        m["changes_a_bit"] = ch_bit
        score = (0.9 * share * q(len(lens), 4) * (0.5 + 0.5 * clk) * (1 - known)
                 * min(1.0, pair / SYNC_UNKNOWN_PAIR) * min(1.0, top[0][0] / SYNC_UNKNOWN_BITS)
                 * min(1.0, ch_bit / SYNC_UNKNOWN_CHANGES))
        roles = {"clk": sb.clock, **({"cs": sb.select} if sb.select else {})}
        for i, d in enumerate(sb.data):
            roles[f"data{i}"] = d
        return [Node("sync_unknown", {"sample_edge": sb.sample_edge, "delimiter": fr.delimiter}, roles,
                     Stream("frames", fr), m, layer_score=score, total=score)]


# ---------------- async plugins (on Chars) ----------------

GRID_TOLD = 0.95         # ... from this up to all of them, the characters evidence of their own (UartPlugin: told)
GRID_LOW, GRID_SPAN = 0.88, 0.04   # the share of in-character changes on the bit grid: 0.92 or more counts whole


def _on_grid(pin, blocks) -> float | None:
    """Of the changes inside the well-formed characters (changes closer than a quarter bit merged: a bounce is one),
    the share within a quarter bit of the character's start plus a whole number of bits."""
    from .views import gated as collapse
    e_all = np.asarray(pin.edges, np.int64)
    num = den = 0
    for (s0, s1, u), _, ch in blocks:
        if ch is None:
            continue
        e = e_all[(e_all >= s0) & (e_all < s1)]
        # (pulses under a third of a bit taken out first: a spike is no bit, and its two changes off the grid held a
        # UART at 4 samples a bit under spikes at 0.82, 2026-11-21, synth-mixed-149 spike:0.3)
        kp = max(2, int(u / 3)) if u >= 3.5 else 0
        if kp and len(e) > 2:
            e = V.pulses_out(e, kp)
        e = collapse(e, u / 4)
        st = np.sort(ch.start[ch.ok]).astype(np.int64)
        if not len(st) or not len(e):
            continue
        i = np.searchsorted(st, e, side="right") - 1
        ok = i >= 0
        d = (e[ok] - st[i[ok]]) / u
        d = d[d < ch.bits - 0.5]
        num += int((np.abs(d - np.round(d)) < 0.25).sum())
        den += len(d)
    return num / den if den else None


SYNC_MIN_PERIOD = 4     # samples: a clock this slow at least, for a line keeping to it to mean anything
DATA_OF_BUS_READ = 0.95        # ... and taken by a clocked reading this sure (a false JTAG at 0.85 took an S/PDIF line as TMS)
DATA_OF_BUS_ONE_SAMPLE = 0.1   # a line this share of whose runs are a sample is no bus's data line (crosstalk)
CLOCKS_A_BUS_ASYNC = 0.6  # ... the partner's keeping enough to skip the async readings (an RVSWD DIO keeps to SWCLK at 0.66)
CLOCKS_A_BUS = 0.8      # a clock this clock-like, with a partner keeping to it as data this well, is no UART line


def _clocks_a_bus(sv, pin: str, data: float = CLOCKS_A_BUS) -> bool:
    """The pin is a clock some other line keeps to as data (a bus's clock: RVSWD's SWCLK, SPI's SCK)."""
    ci = sv.clocks.get(pin)
    if ci is None or ci.clock_score < CLOCKS_A_BUS:
        return False
    return any(r.data_score >= data for (k, o), r in sv.pairs.items() if k == pin and o != pin)


def _data_of_a_bus(sv, ch, data: float = CLOCKS_A_BUS_ASYNC) -> bool:
    """The line keeps to some clock as its data (an RVSWD's DIO, an SPI's MOSI): no lone line of pulse widths. Not a
    line a tenth of whose runs are a sample (crosstalk's pulses at a fast clock's edges keep it so: a 1-Wire line at
    0.69 to a 12 MHz clock beside it, protomix-71; a LinkE's DIO has 0.1 %)."""
    r = np.diff(np.asarray(ch.edges, np.int64))
    if len(r) and float(np.mean(r <= ch.step)) >= DATA_OF_BUS_ONE_SAMPLE:
        return False
    return any(o == ch.name and k != ch.name and rel.data_score >= data and k in sv.clocks
               and sv.clocks[k].clock_score >= CLOCKS_A_BUS for (k, o), rel in sv.pairs.items())


def _tight_windows(pin, idle: int, sv, n: int) -> float:
    """Of the pin's whole windows away from its idle level (read through each clock's gate: a bounce is one change),
    the largest share holding one of a clock's bursts snugly (the margins before and after it together no longer than
    the burst), over the clocks."""
    from .views import GATE, gated as collapse
    best = 0.0
    for k, ci in sv.clocks.items():
        if k == pin.name or not len(ci.bursts):
            continue
        view, vc = sv.gated.get(k, (None, ci))
        e = (np.asarray(view.channel(pin.name).edges, np.int64) if view is not None
             else collapse(np.asarray(pin.edges, np.int64), max(3.0, (ci.period or 0) / GATE)))
        if len(e) < 3:
            continue
        ci = vc                                                           # the clock's bursts as gated too
        after = pin.initial ^ ((np.arange(len(e)) + 1) & 1)          # the level after each change
        i = np.flatnonzero(after[:-1] != idle)                           # whole windows away from idle
        if len(i) < 2:
            continue
        ws, we = e[i], e[i + 1]
        # a burst's span starts a little before its first clock edge, and a select may change within a clock period
        # of it: a burst overlapping a window's ends by up to a period is inside; a window shorter than a period is a
        # bounce's leftover, no selection
        tol = float(ci.period or 0)
        real = (we - ws) >= tol
        ws, we = ws[real], we[real]
        if len(ws) < 2:
            continue
        bs, be = ci.bursts[:, 0].astype(np.int64), ci.bursts[:, 1].astype(np.int64)
        j = np.searchsorted(ws, bs + tol, side="right") - 1
        jj = np.maximum(j, 0)
        inside = (j >= 0) & (be - tol <= we[jj])
        snug = inside & (np.maximum(bs - ws[jj], 0) + np.maximum(we[jj] - be, 0) <= (be - bs))
        best = max(best, len(np.unique(j[snug])) / len(ws))
    return best


UART_CLOCK_LIKE = 0.2     # a UART's score falls from here (clock-like: a line of pulses), by up to a half at 0.7
UART_SYNC = 0.2           # ... and from here (keeping to a clock: synchronous data), to nothing at 0.5
UART_OVERSAMPLED = 1.5   # a bit this many periods of a clock or more: no data of it (once a period at most; between 1 and 2)
UART_GATE_KEEPS = 0.5     # a clock's gate keeping under this share of a line's changes: the line as it is
UART_SYNC_EDGES = 2.5     # changes a clock period past which a line is no synchronous data of that clock ...
UART_SYNC_PERIODS = 32    # ... measured over this many of its periods or more
UART_VIEW_CLOCK = 0.4     # a line this clock-like or more read on a view: its clock-likeness as the view has it
UART_FIXED_BITS = 0.25    # bit positions holding one value in 0.95 of the characters, this share or more ...
UART_PACED = 0.5          # ... at a character length three divides: a line of pulse-width bits, the score so much
# the rates only UARTs are set to (the round ones, 500 k and 1 M, are other buses' too)
UART_OWN_RATES = (1200, 2400, 4800, 9600, 19200, 38400, 57600, 115200, 230400, 460800, 921600)
UART_OWN_RATE = 0.01      # ... a line's rate this near one of them, by chance once in 30: ...
UART_OWN_MOST = 0.8       # ... its characters say twice as much, up to this: a few words are likely, not confirmed
UART_SHORT = 9            # characters this many bits or shorter (7N1), resting low, at none of those rates: ...
UART_STRANGE = 0.7        # ... another bus's data line, its clock not captured, more often: this share of the score
UART_FRAMED = 0.35        # LIN / DMX512 framing past this share of the break-framed blocks counts against a plain UART


UART_SAME_CLOCK_PAIR = 0.5   # a line keeping to a clock this well ...
UART_SAME_CLOCK_RATE = 0.05  # ... read as a UART whose bit is that clock's period within this: the clock's data
UART_RAW_CLOCK = 0.9      # the line as it is this clock-like or more: a clock, whatever a view of it shows
UART_BOUNCED_PAIR = 0.3   # a clock's keeping of the line, as it is, this at least to look again with bounces out
UART_CEC = 0.5            # a line's low pulses inside CEC's messages past this share: no UART's (full at all)
USB_SE0_MIN = 3           # both lines of a pair low this many times, each 1-4 bits ...
USB_OPPOSITE = 0.9        # ... the two lines opposite this share of the time otherwise ...
USB_TOGETHER = 0.8        # ... and this share of the line's changes within a sample of the other's: a USB pair


def usb_se0(cap, pin: str, unit: float) -> int:
    """How many times `pin` and the line opposite it are both low for 1-4 of `unit` (a USB pair's end of packet,
    SE0), the pair otherwise opposite: 0 when no captured line is opposite to `pin`."""
    a = cap.channel(pin)
    ea = np.asarray(a.edges)
    if not len(ea):
        return 0
    best = 0
    for b in cap.channels:
        eb = np.asarray(b.edges)
        if b.name == pin or b.step != a.step or not (0.5 * len(ea) <= len(eb) <= 2 * len(ea)):
            continue
        # a pair switches together: most of the line's changes within a sample of the other's (two lines idle at
        # opposite levels, a UART's and a clock's, are opposite most of the time too, and both low now and then)
        near = np.abs(eb[np.clip(np.searchsorted(eb, ea), 0, len(eb) - 1)] - ea) <= a.step
        near |= np.abs(eb[np.clip(np.searchsorted(eb, ea) - 1, 0, len(eb) - 1)] - ea) <= a.step
        if near.mean() < USB_TOGETHER:
            continue
        cuts = np.unique(np.concatenate([[0], ea, eb, [cap.n_samples]]))
        la, lb = a.level_at(cuts[:-1]), b.level_at(cuts[:-1])
        dur = np.diff(cuts)
        if dur[la != lb].sum() < USB_OPPOSITE * dur.sum():
            continue
        low = (la == 0) & (lb == 0) & (dur >= 0.8 * unit) & (dur <= 4.5 * unit)
        best = max(best, int(low.sum()))
    return best


UART_PARITY_HOLDS = 0.98  # a character's last bit is its parity in this share of the characters or more ...
UART_PARITY_MIN = 8       # ... of this many at least, the bit taking both values (a share of each)
UART_PARITY_BOTH = 0.05


def uart_parity(v: np.ndarray, nbits: int, given: str | None = None) -> tuple[str, int] | None:
    """("even" | "odd", data bits) where a character's last bit is the parity of the ones before it: 7 data bits and
    a parity are as long as 8 without one, and read as 8 the parity is taken for the eighth data bit (a 7E1 line's
    "Hello" as c8 e5 ec ec ef). A last bit that never changes (0 in ASCII sent as 8N1) is no parity: it holds for
    one of the two by the characters' luck. given: a hint's parity ("none": no parity read; "even" / "odd": only that
    one, where it holds)."""
    if given == "none" or nbits < 6 or len(v) < (1 if given else UART_PARITY_MIN):
        return None
    d = nbits - 1
    last = (v >> d) & 1
    # (a parity given is that bit whatever its values: only whether it holds is asked)
    if not given and not UART_PARITY_BOTH <= float(last.mean()) <= 1 - UART_PARITY_BOTH:
        return None
    ones = np.zeros(len(v), np.int64)
    for b in range(d):
        ones ^= (v >> b) & 1
    even = float(np.mean(last == ones))
    if even >= UART_PARITY_HOLDS and given in (None, "even"):
        return "even", d
    if 1 - even >= UART_PARITY_HOLDS and given in (None, "odd"):
        return "odd", d
    return None


def uart_oversampled(line, u: float, clock, period: float | None) -> bool:
    """A line of bits each two periods of a clock or more (UART_OVERSAMPLED), both clean (no two changes within a
    quarter of a bit, of a period): no data of that clock, whose data changes as often as once a period."""
    def clean(e, w):
        e = np.asarray(e, np.int64)
        return len(e) < 2 or float(np.diff(e).min()) >= w
    return bool(period) and u >= UART_OVERSAMPLED * period and clean(line, u / 4) and clean(clock, period / 4)


def uart_quantity(n: int, baud: float, whole: bool) -> float:
    """How much n characters say, 0 to 1. A word or two at a rate only UARTs are set to, 8N1 and every change of the
    line in it (`whole`), say more than their number (the Rust core's uart::quantity)."""
    own = whole and any(abs(baud / b - 1) < UART_OWN_RATE for b in UART_OWN_RATES)
    return max(q(n), min(q(2 * n), UART_OWN_MOST)) if own else q(n)


UART_RATE_CHARS = 4         # a speed is one of the line's own (`bauds`) from so many characters on ...
UART_OTHER_RATE = 0.03      # ... and this far from the others


class UartPlugin:
    name = "uart"
    consumes = ("chars",)

    def run(self, c: Ctx, rb: typed.RateBlocks, blocks):
        vals, starts, ok_n, n, cover = [], [], 0, 0, []
        units, rates = [], []           # (rates: a line's own speeds in the order they come, where it changes them)
        pin = c.cap.channel(rb.pin)
        for (s0, s1, u), cands, ch in blocks:
            if ch is None:
                continue
            units.append((u, len(ch.ok)))
            b = c.cap.rate / u
            if int(ch.ok.sum()) >= UART_RATE_CHARS and all(abs(b / x - 1) >= UART_OTHER_RATE for x in rates):
                rates.append(float(b))
            ok_n += int(ch.ok.sum())
            n += len(ch.ok)
            vals.append(ch.values[ch.ok])
            starts.append(ch.start[ch.ok])
            # edges explained: inside a well-formed character
            win = np.stack([ch.start[ch.ok], ch.start[ch.ok] + ch.bits * u], 1).astype(np.int64)
            e = pin.edges[(pin.edges >= s0) & (pin.edges < s1)]
            if len(e):
                inside, _ = K.in_windows(win, e) if len(win) else (np.zeros(len(e), bool), None)
                cover.append((int(inside.sum()), len(e)))
        if n < 2:
            return []
        v = np.concatenate(vals)
        parity = uart_parity(v, (blocks[0][2].bits if blocks[0][2] else 10) - 2,
                             (getattr(rb, "given", None) or {}).get("parity"))
        if parity:
            v = v & ((1 << parity[1]) - 1)
        framing = ok_n / n
        coverage = sum(a for a, _ in cover) / max(1, sum(b for _, b in cover))
        f = c.sv.features[rb.pin]
        clock_like = max(f.scores.get("clock", 0), f.scores.get("clock_local", 0))
        # (unless the line as it is is a clock outright: its own half periods, 3 samples, are no bounces, and a burst
        # clock read through such a view as a UART kept 0.23 of its 0.97: 2026-11-21, protocols-106 with spikes)
        if len(pin.edges) != f.n_edges and UART_VIEW_CLOCK < clock_like < UART_RAW_CLOCK:
            # read on a view with the line's bounces or spikes taken out, the line lifted past a UART's clock-likeness
            # (a bounce at every edge makes a UART line regular: 0.43-0.6, held right UARTs at 0.7): as that view has
            # it. Under it the line's own stands (a defective I2C capture's SDA, 0.30, read as a UART)
            from .features import channel_features
            fv = channel_features(c.cap, pin)
            clock_like = min(clock_like, max(fv.scores.get("clock", 0), fv.scores.get("clock_local", 0)))
        u_main = max(units, key=lambda x: x[1])[0]
        m = {"framing_rate": framing, "coverage": coverage, "chars": ok_n, "blocks": len(units),
             "clock_like": clock_like, "L": blocks[0][2].bits if blocks[0][2] else None,
             # the characters cut at their start bits, and those whose stop bit held (decode.read_fit)
             "frames": n, "frames_fit": ok_n}
        # a pin that moves in step with some clock is synchronous data, not a UART line. A clock of under 4 samples a
        # period (one changing at every sample: a fast clock aliased) has every change of every line on its edges,
        # and says nothing of where a line's changes fall
        # The keeping is taken where it holds on the clock's gated view as well: spikes on the clock spread its
        # bursts over the capture and put a line's changes inside them as they are, not through the gate
        def kept(k, r):
            # synchronous data changes once a clock period at most (twice on both edges): a line changing more often
            # inside the clock's bursts is no data of it, however its changes fall in phase (a UART beside a line
            # pulsed once a character: 9 changes a period, its bits on a grid the pulses share, held at 0.07)
            # Measured over enough periods only: a clock slow rises leave a few pulses of (6-10 of an I2C's SCL) says
            # nothing of how often its data changes, and its SDA, glitching across the threshold, would be a UART
            ck = c.sv.clocks[k]
            periods = int(np.sum(ck.bits))
            if periods >= UART_SYNC_PERIODS and r.other_edges_per_burst * max(1, r.n_bursts) > UART_SYNC_EDGES * periods:
                return 0.0
            if r.data_score * c.sv.clocks[k].clock_score <= 0.1 or k not in c.sv.gated:
                return r.data_score
            view, vc = c.sv.gated[k]
            if view is c.cap:
                return r.data_score
            # (a gate that takes most of the line's changes out reads no line: as survey.better_relation, the line
            # as it is then - an SPI's SDO went from 216 changes to 34 there, kept 0.89 raw, 0 through it, and was
            # read as a UART: sigrok-dumps' ltc2422)
            # (counted against the line's changes but pulses of a couple of ticks, as there: crosstalk's pulses are
            # what the gate is for, synth-pulse-13 with crosstalk from an LED line)
            if len(view.channel(rb.pin).edges) < UART_GATE_KEEPS * len(V.gated(np.asarray(c.cap.channel(rb.pin).edges, np.int64), 3)):
                return r.data_score
            return min(r.data_score, survey_mod.pair_relation(view, vc, rb.pin).data_score)
        # (not a clock the line's bit is two periods of or more, both clean: the data of a clock changes as often as
        # once a period; a line of bits of several periods each - a UART beside an unrelated clock that divides its
        # bit time, every change of the line on the clock's edges - is read by its characters, the clocked readings
        # of it its rivals. A bounced line's or clock's runs are cut, no measure of that: uart_oversampled)
        sync = max((kept(k, r) * c.sv.clocks[k].clock_score for (k, o), r in c.sv.pairs.items()
                    if o == rb.pin and k != rb.pin and k in c.sv.clocks
                    and (c.sv.clocks[k].period or 0) >= SYNC_MIN_PERIOD
                    and not uart_oversampled(pin.edges, u_main, c.cap.channel(k).edges, c.sv.clocks[k].period)),
                   default=0.0)
        # and as it is with bounces taken out of both lines (pulses under a quarter of the UART's bit): a bounce at
        # each change of an SPI's MISO and clock takes its keeping from 0.99 to 0.14, and the line, read through the
        # same bounces as characters at the SPI's rate, would be a UART (2026-11-21, synth-mixed-156 with bounces)
        k_b = int(u_main / 4)
        if sync < UART_SYNC + 0.3 and k_b >= 2:
            for (k, o), r in c.sv.pairs.items():
                if (o != rb.pin or k == rb.pin or k not in c.sv.clocks or r.data_score < UART_BOUNCED_PAIR
                        or uart_oversampled(pin.edges, u_main, c.cap.channel(k).edges, c.sv.clocks[k].period)):
                    continue
                rd = survey_mod.despiked_relation(c.cap, k, rb.pin, k_b)
                if rd is not None:
                    sync = max(sync, rd[0].data_score * rd[1].clock_score)
        # and a bit that is one period of a clock the line keeps to (an SPI's MISO at 3 samples a bit, its clock too
        # fast for the keeping above to count: sigrok-dumps' nrf24l01, read as a UART at the SPI's rate) is that
        # clock's data
        for (k, o), r in c.sv.pairs.items():
            ck = c.sv.clocks.get(k)
            # (a clock: a data line under spikes common to all lines keeps to another data line as well; 2026-11-22,
            # synth-mixed-53 with pspike, a UART taken as an SPI's MOSI's data at clock-likeness 0.25)
            if (o == rb.pin and k != rb.pin and ck is not None and ck.period and ck.clock_score >= CLOCKS_A_BUS
                    and r.data_score >= UART_SAME_CLOCK_PAIR
                    and abs(u_main / ck.period - 1) < UART_SAME_CLOCK_RATE):
                sync = max(sync, 1.0)
                m["bit_of_clock"] = k
        m["sync_with_clock"] = sync
        # a pin whose active windows each hold a clock's burst tightly is that bus's select, not a UART (a CS's low
        # windows read as characters); a UART's lows meet another bus's bursts only by chance, never snugly
        tight = _tight_windows(pin, rb.idle, c.sv, c.cap.n_samples)
        m["tight_windows"] = tight
        # characters framed by breaks the way LIN (sync 0x55, PID parity, checksum) or DMX512 (250 kbaud, start code
        # 0) frames them are that protocol's, not a plain UART's: weigh that evidence against this claim
        framed = 0.0
        for (s0, s1, u), cands, ch in blocks:
            if ch is None or len(ch.breaks) < 1:
                continue
            lk = UL.lin(ch)["checks"]
            if UL.lin_enough(lk) and len(ch.breaks) >= 2:
                framed = max(framed, UL.lin_passed(lk))
            dk = UL.dmx512(ch)["checks"]
            if (abs(c.cap.rate / u / DMX_BAUD - 1) < DMX_RATE_TOL
                    and (dk["packets"] >= 2 or (dk["packets"] == 1 and dk["chars"] >= DMX_ONE_PACKET))):
                framed = max(framed, dk["start_code_0"] / dk["packets"])
        m["framed_by_breaks"] = framed
        # only what is above chance counts: a UART whose rate changes mid-stream breaks into framing errors, and a
        # few of its "frames" fit by luck (up to a third on the evaluation corpus; LIN and DMX512 lines fit wholly)
        framed = max(0.0, (framed - UART_FRAMED) / (1 - UART_FRAMED))
        # a bit needs about 3 samples to have a middle to read: under it a line's bounces or a clock's halves read
        # as bits as well as a UART's (on the bench every UART claimed under 2.2 samples a bit was none)
        m["samples_per_bit"] = u_main
        resolvable = float(np.clip(u_main - 2, 0, 1))
        # a UART's changes inside its characters sit on the bit grid (its start plus whole bits); a line that only
        # toggles now and then (a slow random line) gives framed characters too, its changes off the grid
        grid = _on_grid(pin, blocks)
        m["on_grid"] = grid
        gridded = float(np.clip((grid - GRID_LOW) / GRID_SPAN, 0, 1)) if grid is not None else 1.0
        text = framing == 1.0 and lines_of_text(v & 0xFF)
        m["two_values"] = 1.0 if text else two_values(v & 0xFF)
        # a line of pulse-width bits (an LED chain: each bit high a third or two thirds of it) reads as characters
        # three UART bits a bit, back to back, of a length three divides: the same bit positions hold the same value
        # in every character (0.3 to 0.57 of them through bounces; a real UART's 0 to 0.11 on the bench)
        nb = max(1, int(v.max()).bit_length()) if len(v) else 1
        fixed = float(np.mean([max(x, 1 - x) >= 0.95 for x in (((v >> b) & 1).mean() for b in range(nb))])) if len(v) else 0.0
        m["fixed_bits"] = fixed
        # (or its changes come at one pace, highs or lows of two widths: a radio remote's code)
        paced = ((m["L"] or 0) % 3 == 0 and fixed >= UART_FIXED_BITS
                 or any(coded(*code_pulses(pin, c.cap.n_samples, a), 0.8 * (m["L"] or 10) * u_main) for a in (0, 1)))
        # how clock-like the line is, and how it keeps to some clock, count only past what UART lines show: on the
        # bench a real UART's clock_like is under 0.37 and its keeping under 0.21 (99%), lines of pulses (1-Wire, LED)
        # 0.7 or more and synchronous data 0.45 or more. Below that both are the competing readings' to decide (by
        # the margin), not a share off every UART (they held right UARTs at 0.8, under confirmed)
        # (a short text sent again and again has its rises at a few distances only, clock-like by that - "READY" 0.45,
        # "AT" 0.47: where every character frames, every change is on the grid and the characters tell more than a
        # clock's can - one or two values, a bit each at most - they are the evidence, and the likeness counts for
        # nothing)
        told = (float(np.clip((framing - 0.9) / 0.1, 0, 1))
                * (float(np.clip((grid - GRID_TOLD) / (1 - GRID_TOLD), 0, 1)) if grid is not None else 0.0)
                * float(np.clip(value_bits(v & 0xFF) - 1, 0, 1)))
        m["told"] = told
        clock_off = 0.5 * (1 - told) * float(np.clip((clock_like - UART_CLOCK_LIKE) / (0.7 - UART_CLOCK_LIKE), 0, 1))
        sync_off = float(np.clip((sync - UART_SYNC) / 0.3, 0, 1))
        # a line whose runs are of one length for each level, in bits, is a clock divided (a counter's bit, a pulse
        # train), framed as the same characters again and again whatever noise does to them: no UART (scoring.divided,
        # rust plan notes §80); with the line as captured (merged only, as scoring.divided takes it) where the reading's
        # view took pulses out: a view of pulses out to the bit moves a crosstalked divided line's edges as well (rust
        # plan notes §81, divclk-103 + xtalk:0.3:01)
        raw = c.raw.channel(rb.pin).edges if c.raw is not None and c.raw is not c.cap else None
        dv = divided(pin.edges, u_main, raw)
        if dv < 1.0:
            m["divided"] = dv
        whole = framing == coverage == 1.0 and grid == 1.0 and m["L"] == 10
        away, rest = (code_pulses(pin, c.cap.n_samples, x)[1] for x in (1 - rb.idle, rb.idle))
        # (a line of 55 and AA alone is such a code too: at a rate UARTs run at, theirs)
        odd = all(abs(c.cap.rate / u_main / b - 1) >= UART_OWN_RATE for b in UART_OWN_RATES)
        # (an SPI's MOSI by itself: its first bit always 1 taken for the start bit, seven more, its rest the stop; one a
        # transfer, where a UART's characters mostly follow one another)
        apart = len(at := np.concatenate(starts)) > 1 and np.median(np.diff(at)) > 2 * (m["L"] or 10) * u_main
        strange = odd and rb.idle == 0 and (m["L"] or 10) <= UART_SHORT and apart
        score = (framing * coverage * uart_quantity(ok_n, c.cap.rate / u_main, whole)
                 * (1.0 if text else degenerate(v & 0xFF))
                 * m["two_values"] * (1 - clock_off) * (1 - sync_off)
                 * (1 - float(np.clip((tight - 0.5) / 0.3, 0, 1))) * (1 - framed) * resolvable * gridded
                 * (UART_PACED if paced else 1.0) * dv * tones(pin.edges)
                 * pulse_train(away, u_main, ok_n) * (pulse_coded(away, rest, u_main) if odd else 1.0)
                 * (UART_STRANGE if strange else 1.0) * one_pulse(v, parity[1] if parity else (m["L"] or 10) - 2))
        # one line of a USB pair (D+ / D-, low or full speed: NRZI bits, stuffed, read as characters of 12-13 bits) is
        # no UART: the pair ends each packet with both lines low (SE0) for two bits, which a UART on a differential
        # pair (RS-485's A and B, always opposite) never does
        se0 = usb_se0(c.cap, rb.pin, u_main)
        m["usb_se0"] = se0
        if se0 >= USB_SE0_MIN:
            score = 0.0
        # an HDMI CEC line reads as characters too (each of its bits, a low of 0.6 or 1.5 ms every 2.4 ms, a 6-bit
        # character of about 2000 baud: 2026-11-21, synth-protomix-53 at 0.997): where CEC's messages, start bits
        # and all, hold the line's pulses, those are no UART's
        if rb.idle == 1 and 1500 < c.cap.rate / u_main < 3000:
            from . import cec
            m["cec"] = cec.covered(c.cap.channel(rb.pin), c.cap.n_samples, float(c.cap.rate))
            score *= 1 - float(np.clip((m["cec"] - UART_CEC) / (1 - UART_CEC), 0, 1))
        params = {"baud": c.cap.rate / u_main, "idle": rb.idle, "L": m["L"], "blocks": len(units),
                  **({"bauds": rates} if len(rates) > 1 else {})}
        if parity:
            params.update(parity=parity[0], data_bits=parity[1])
        items = {"value": v, "start": np.concatenate(starts), "char_samples": u_main * (m["L"] or 10)}
        return [Node("uart", params, {"data": rb.pin}, Stream("bytes", items, meta={"char_samples": u_main * (m["L"] or 10)}),
                     m, layer_score=score, total=score)]


DMX_BAUD = 250000
DMX_RATE_TOL = 0.03       # DMX512's rate met within this
DMX_BREAK_S = 88e-6       # a break at least this long (the standard's minimum for a transmitter)
DMX_MIN_BITS = 3          # samples a bit at least for the rate given (a bit's middle to read)
DMX_SLOT_ACTIVE = 9        # bits a slot is away from idle at most (its start bit and eight 0s)
DMX_CHAR_BITS = 10        # a slot read as a receiver does: start, 8 data bits, the first stop (a spike in the
                          # second, part of the mark between slots, is no framing error)
DMX_SHORT_RUNS = 0.1      # runs shorter than half a bit at 250 kbaud, this share of a DMX512 line's at most
DMX_SQUARE = 0.9          # share of each level's runs at one length (the same at both) for a square wave
DMX_GRID_CHANCE, DMX_GRID_SPAN = 0.5, 0.4   # the slots' changes within a quarter bit of the grid: half by chance; 0.9 whole
DMX_MIN_SLOTS = 8         # slots a packet, by the median, at least
DMX_ONE_PACKET = 24       # slots a packet, at least, for one packet alone to count (a short capture holds one)


def _square(hi: np.ndarray, lo: np.ndarray) -> bool:
    """Runs (in bits) of a square wave: DMX_SQUARE of each level's within half a bit of its median, the two medians
    within half a bit of each other. Runs shorter than half a bit (spikes, bounces) left out."""
    hi, lo = hi[hi >= 0.5], lo[lo >= 0.5]
    if len(hi) < 8 or len(lo) < 8:
        return False
    mh, ml = float(np.median(hi)), float(np.median(lo))
    return (abs(mh - ml) < 0.5 and float(np.mean(np.abs(hi - mh) < 0.5)) >= DMX_SQUARE
            and float(np.mean(np.abs(lo - ml) < 0.5)) >= DMX_SQUARE)



ASYNC_MIN_UNIT = 2.0      # samples a bit at least for the async plugins to run on a line's blocks


LINE_DEGLITCH_OF_MEDIAN = 0.25   # a lone line's pulses shorter than this share of its median run taken out ...
LINE_DEGLITCH_MAX = 64            # ... up to this many samples, at least 2


def _line_views(ch, n: int) -> list:
    """A lone line as it is and, where it has pulses far shorter than its usual runs (spikes, bounces at its edges),
    with those taken out: the pulse-width readers (CEC, S/PDIF, DALI, DCC, SENT, ...) read the line's own widths,
    which a pulse of a few samples splits (2026-11-21: with bounces at a tenth of the edges, most of them read
    nothing)."""
    e = np.asarray(ch.edges, np.int64)
    if len(e) < 8:
        return [(ch, 0)]
    runs = np.diff(e)
    k = int(np.clip(LINE_DEGLITCH_OF_MEDIAN * float(np.median(runs)), 2, LINE_DEGLITCH_MAX))
    if not (runs < k).any():
        return [(ch, 0)]
    d = V.pulses_out(e, k)
    if len(d) == len(e) or len(d) < 8:
        return [(ch, 0)]
    return [(ch, 0), (replace(ch, edges=d), k)]


def _pair_views(cap, a: str, b: str) -> list:
    """Two lines as they are and, where either has pulses far shorter than its shorter level's usual runs (bounces,
    spikes), both with those taken out (Wiegand's pulses, a USB pair's bits: what _line_views does for one line)."""
    out = [(cap, 0)]
    chans, ks = [], []
    for name in (a, b):
        ch = cap.channel(name)
        st, ln, lv = ch.runs(cap.n_samples)
        ln, lv = ln[1:-1], lv[1:-1]
        if len(ln) < 8:
            return out
        med = min(float(np.median(ln[lv == L])) for L in (0, 1) if (lv == L).any())
        k = int(np.clip(LINE_DEGLITCH_OF_MEDIAN * med, 2, LINE_DEGLITCH_MAX))
        ks.append(k)
        chans.append(replace(ch, edges=V.pulses_out(np.asarray(ch.edges, np.int64), k)))
    if all(len(x.edges) == len(cap.channel(n).edges) for x, n in zip(chans, (a, b))):
        return out
    view = replace(cap, channels=[chans[0] if x.name == a else chans[1] if x.name == b else x for x in cap.channels])
    return out + [(view, max(ks))]


UNEVEN_LEAST = 0.1        # a line's pulses this share of a bit too long or short, or more: read with that taken out too
UNEVEN_MOST = 0.45        # ... and at most (past it a pulse is as near the next length)
UNEVEN_CLEAR = 0.9        # ... the pulses gathering at one offset this closely (1: all at it)
UNEVEN_RUNS = 12          # ... of this many of them, each under ...
UNEVEN_BITS = 12          # ... this many bits


def uneven(ch, n: int, idle: int, unit: float | None = None) -> tuple[float, float] | None:
    """(the bit time, how much longer than whole bits the pulses away from the idle level are, in samples; negative:
    shorter) of a line whose changes one way come late: a slow rise through a pull-up, an opto-coupler, a level
    shifter, a threshold off the middle. From one change to the next of the same way is a whole number of bits still:
    the bit time is theirs. None: the line is even (under UNEVEN_LEAST of a bit), or its pulses gather at no one
    offset. unit: the bit time, where it is given. The Rust core's uart::uneven."""
    from .features import estimate_units
    e = np.asarray(ch.edges, np.int64)
    if len(e) < UNEVEN_RUNS:
        return None
    runs = np.diff(e)
    level = ch.initial ^ (np.arange(1, len(e)) & 1)              # (the level of each run between two changes)
    if unit is None:
        two = e[2:] - e[:-2]
        usual = float(np.median(two))
        units = estimate_units(two[two <= 6 * usual])
        if not units:
            return None
        unit = units[0].samples
    short = runs <= UNEVEN_BITS * unit
    if np.count_nonzero(short) < UNEVEN_RUNS or unit < 3.0:
        return None
    r, away = runs[short], level[short] != idle
    turn = 2j * np.pi / unit
    z = np.exp(turn * r)
    mean = np.where(away, z, np.conj(z)).mean()
    off = float(np.angle(mean)) / (2 * np.pi) * unit
    if abs(mean) < UNEVEN_CLEAR or not UNEVEN_LEAST * unit <= abs(off) <= UNEVEN_MOST * unit:
        return None
    # (whole bits, one at least, with it taken out: a pulse of a fixed width is no bits)
    k = np.round((r - np.where(away, off, -off)) / unit)
    return (unit, off) if np.count_nonzero(k < 1) <= 0.02 * len(k) else None


def straight(ch, idle: int, off: float):
    """The line with the changes back to its idle level `off` samples earlier: its pulses whole bits long. A start bit's
    change stays where it is."""
    e = np.asarray(ch.edges, np.int64).copy()
    back = (ch.initial ^ ((np.arange(len(e)) + 1) & 1)) == idle
    e[back] -= int(round(off))
    return replace(ch, edges=e)


def _straightened(c, view_cap, pin: str, idle: int, unit: float | None):
    """(context, view) of the line with its uneven bits taken out (`uneven`), its features measured again; None where
    it has none."""
    from .features import channel_features
    ch = view_cap.channel(pin)
    got = uneven(ch, view_cap.n_samples, idle, unit)
    if got is None:
        return None
    new = straight(ch, idle, got[1])
    if np.any(np.diff(new.edges) <= 0) or new.edges[0] < 0:
        return None
    view = replace(view_cap, channels=[new if x.name == pin else x for x in view_cap.channels])
    f = channel_features(view, new)
    sv = replace(c.sv, features={**c.sv.features, pin: f})
    return Ctx(view, c.tx, sv, raw=c.cap), view, got[1] / got[0]


def _async_at(c, view_cap, g, k: int, rb, by_type, roots) -> int:
    """The async plugins (nrzbits, chars) on one line's view under one rate segmentation and idle level: the nodes go
    to roots, the plugin runs are returned."""
    runs = 0
    # bits under two samples have no middle to read: no async protocol reads them (a UART's score is 0 there), and a
    # fast synchronous line taken so costs seconds (an RVSWD DIO at 1.5 samples a "bit": 3.6 s of a LinkE write)
    if rb.blocks and max(u for _, _, u in rb.blocks) < ASYNC_MIN_UNIT:
        return 0
    if by_type.get("nrzbits"):
        nb = typed.nrz_bits(view_cap, c.sv, rb)
        for p in by_type["nrzbits"] if nb is not None else []:
            runs += 1
            for n in p.run(Ctx(view_cap, c.tx, c.sv), nb, g):
                n.params["deglitch"] = k
                n.layers = {"blocks": rb, "bits": nb}
                roots.append(n)
    blocks = typed.block_chars(view_cap, c.sv, rb)
    for p in by_type.get("chars", []):
        runs += 1
        got = p.run(Ctx(view_cap, c.tx, c.sv, raw=c.cap), rb, blocks)
        for n in got:
            n.params["deglitch"] = k
            n.layers = {"blocks": rb, "chars": blocks}
            roots.append(n)
    return runs


UART_OTHER_IDLE = 0.9     # characters framed under the survey's idle level below this share: the other tried too
UART_REST_BITS = 11       # a rest between characters: a run at the idle level this many bits long or more ...
UART_RESTS = 2            # ... this many of them inside the capture, for a level to be tried as the idle one


def _rests_at(cap, pin: str, level: int, rb) -> bool:
    """The line rests at `level` between characters now and then: runs at it a character long or more inside the
    capture. A UART's idle level has them; a CAN line read inverted has none at the dominant level (stuffing keeps
    its runs to 5 bits), so it is not tried as a UART idling there."""
    u = float(np.median([b[2] for b in rb.blocks]))
    _, length, lv = cap.channel(pin).runs(cap.n_samples)
    inner = (lv[1:-1] == level) & (length[1:-1] >= UART_REST_BITS * u)
    return int(inner.sum()) >= UART_RESTS


def _rests_nowhere(cap, pin: str, rb) -> bool:
    """The line rests at neither level (the capture's ends counted): begun and ended inside a stream, its idle level
    is not told by its time at each."""
    u = float(np.median([b[2] for b in rb.blocks]))
    return not np.any(cap.channel(pin).runs(cap.n_samples)[1] >= UART_REST_BITS * u)


UART_IN_STREAM = 0.95     # ... its characters framed at least this share under the other idle level, for it to be taken
UART_START_READ = 8       # characters, this many or more, nearly all with the same first bit set: a start bit read as data


def _values(chars) -> np.ndarray:
    return np.concatenate([np.asarray(x.values, np.int64) for x in chars]) if chars else np.zeros(0, np.int64)


def _start_in_data(v: np.ndarray) -> bool:
    """The characters' first bit set is the same one in nearly all: a start bit read as data (_upside_down)."""
    if len(v) < UART_START_READ or len(np.unique(v)) < 3:
        return False
    return bool(np.unique(v & -v, return_counts=True)[1].max() >= 0.95 * len(v))


def _uarts(nodes: list) -> tuple[float, np.ndarray]:
    """The best framing of these nodes' UART readings, and their characters' values."""
    us = [n for n in nodes if n.analyzer == "uart"]
    return (max((float(n.metrics.get("framing_rate", 0.0)) for n in us), default=0.0),
            _values([x for n in us for _, _, x in n.layers["chars"] if x is not None]))


def _drop_upside_down(roots: list, n0: int, n1: int) -> None:
    """Of a line's readings under one idle level (roots[n0:n1]) and the other (from n1): the first's UART ones out
    where only they hold the start bit as data and the other's frame as well - the line told by what it carries, where
    it rests at neither level long enough to tell."""
    (f0, v0), (f1, v1) = _uarts(roots[n0:n1]), _uarts(roots[n1:])
    if len(v1) >= UART_START_READ and f1 >= f0 - 0.02 and _start_in_data(v0) and not _start_in_data(v1):
        roots[n0:n1] = [n for n in roots[n0:n1] if n.analyzer != "uart"]


def _upside_down(cap, pin: str, rb, chars) -> bool:
    """The characters look like a line's read upside down: text sent without a pause frames at the wrong idle level too
    (each one's stop bit taken for a start, its top bit, always 0, for a stop), and then the start bit is among the
    data, the first bit set of every character (the first of all, or after as many zeros as the line rests bits between
    two characters). So read where the line is at that level longer than the one it rests at - its sender gone at the end
    of the capture, before it came up: the line rests at the other level too, once at least, the capture's ends counted -
    and where it rests at neither, a capture begun and ended inside a stream (the Rust core's uart::upside_down)."""
    if not _start_in_data(_values(chars)):
        return False
    u = float(np.median([b[2] for b in rb.blocks]))
    _, length, lv = cap.channel(pin).runs(cap.n_samples)
    long_ = length >= UART_REST_BITS * u
    return bool(np.any(long_[lv == 1 - rb.idle]) or not np.any(long_))


def dmx_idles(cap, pin: str) -> list[int]:
    """The idle levels under which the line has a DMX512 break: a run at the other level DMX_BREAK_S long or more
    (up to a second, the standard's limit), where a bit is DMX_MIN_BITS samples or more at 250 kbaud. Both levels
    may: the line's idle level is not told by its time at each (slots of 0 keep a DMX line low most of the time, and
    the mark between packets may be as long as a break), the characters read under each tell it."""
    if cap.rate / DMX_BAUD < DMX_MIN_BITS:
        return []
    _, length, level = cap.channel(pin).runs(cap.n_samples)
    inner, lev = length[1:-1], level[1:-1]
    long_ = (inner >= DMX_BREAK_S * cap.rate) & (inner <= cap.rate)
    return [idle for idle in (1, 0) if np.any(long_ & (lev != idle))]


def dmx_at_rate(c, view_cap, pin: str, k: int, rb, by_type, roots) -> int:
    """DMX512 runs at 250 kbaud by the standard: a line with its break read at that rate too, where the rate the
    line's runs give (rb) is another or none (slots of one value, all 0 or all 255, give no bit time of their own).
    The nodes go to roots; the plugin runs are returned."""
    dmx = [p for p in by_type.get("chars", []) if p.name == "dmx512"]
    u_dmx = view_cap.rate / DMX_BAUD
    n_runs = 0
    # a DMX512 line's runs are a bit (4 us) or longer: many shorter than half of one are another line's, not read
    # at 250 kbaud (found before reading its characters)
    _, length, _ = view_cap.channel(pin).runs(view_cap.n_samples)
    if len(length) > 2 and float(np.mean(length[1:-1] < 0.5 * u_dmx)) > DMX_SHORT_RUNS:
        return 0
    for idle in (dmx_idles(view_cap, pin) if dmx else []):
        if rb is not None and idle == rb.idle and any(abs(u / u_dmx - 1) < DMX_RATE_TOL for _, _, u in rb.blocks):
            continue            # read so already
        rb_d = typed.RateBlocks(pin, idle, [(0, view_cap.n_samples, u_dmx)])
        blocks_d = typed.block_chars(view_cap, c.sv, rb_d)
        for p in dmx:
            n_runs += 1
            for n in p.run(Ctx(view_cap, c.tx, c.sv), rb_d, blocks_d):
                n.params["deglitch"] = k
                n.params["rate_given"] = "dmx512"
                n.layers = {"blocks": rb_d, "chars": blocks_d}
                roots.append(n)
    return n_runs


DMX_RATE_BITS = 5         # DMX512's fixed 250 kbaud met within 3%: evidence of its own (log2 of the rates a UART runs at)
EVIDENCE_BITS = 8         # a check's bits of evidence to a score: 1 - 0.5 ** (bits / 8), as the declared protocols


LIN_MIN_BAUD = 900        # LIN's rate at least (1 kbit/s and a margin)
LIN_MAX_BAUD = 21000      # LIN's rate at most (20 kbit/s and a margin)


class LinPlugin:
    name = "lin"
    consumes = ("chars",)

    def run(self, c: Ctx, rb, blocks):
        out = []
        for (s0, s1, u), cands, ch in blocks:
            if ch is None or len(ch.breaks) < 2:
                continue
            if ch.bits != DMX_CHAR_BITS:
                # (its characters are 8 bits: a few headers alone read as shorter ones as well)
                ch = typed.chars(c.cap, typed.async_symbols_segment(c.cap, c.sv, rb.pin, s0, s1, u, rb.idle),
                                 DMX_CHAR_BITS)
                if len(ch.breaks) < 2:
                    continue
            r = UL.lin(ch, u, c.cap.n_samples)
            ck = r["checks"]
            if not UL.lin_enough(ck):
                continue
            # LIN runs at 1 to 20 kbit/s (ISO 17987): a clock's bursts read as frames at 330 kbaud are none
            # (2026-11-21, synth-protocols-151)
            if not LIN_MIN_BAUD <= c.cap.rate / u <= LIN_MAX_BAUD:
                continue          # (and 1 kbit/s at least: a mouse's quadrature line read at 189 baud, sigrok-dumps' adns_2051)
            passed = UL.lin_passed(ck)
            # the evidence in bits, as the declared protocols count it: what random characters pass by chance (the
            # sync byte 8, the PID's parity 2, the checksum 8); three whole frames are 54 bits, not a count of 3
            # (headers of one identifier over and over are one: any line that repeats itself gives the same again)
            silent = len({f["id"] for f in r["frames"]
                          if f.get("answered") is False or (f.get("complete") is False and not f["data"])})
            info = 8 * ck["sync"] + 2 * ck["pid_parity"] + 8 * ck["checksum"] + 10 * silent
            # frames of 0x55 alone are what a clock's bursts give as well: no evidence of LIN
            score = passed * (1 - 0.5 ** (info / EVIDENCE_BITS)) * (1 - ck["alternating"] / (ck["frames"] + ck["silent"]))
            out.append(Node("lin", {"baud": c.cap.rate / u, "idle": rb.idle}, {"data": rb.pin},
                            Stream("lin.frames", r["frames"]), dict(ck), layer_score=score, total=score))
        return out[:1]


CAN_FORBIDDEN_RUNS = 0.05  # runs of 6 to 10 bits, this share of a line's at most for CAN at a bit time
CAN_MAX_NOMINAL = 1.05e6  # a nominal bit rate above this is no CAN's
CAN_FD_SAME = 0.01        # a bit time fit twice over, within this share of one tried: the same
CAN_FD_GIVE_UP = 2        # errors with no frame read, at a nominal rate tried, before the next (a line of no CAN)
CAN_SHORT_PCT = 5         # the shortest runs' percentile: a data phase's bit, a base for the nominal one
CAN_FD_CHECK_BITS = 4     # a CAN FD frame's stuff count (three bits Gray-coded and a parity) checked, beside its CRC


class CanFdPlugin:
    """CAN FD (ISO 11898-1:2015) on one line: its frames read as a receiving node does (canbus.read), each FD frame's
    data phase at the first data rate its stuff count and CRC hold at. Classic CAN alone is the declared plugin's
    (decl/can.toml): this one claims a line only where an FD frame is read, and then reads its classic frames too."""
    name = "can"
    consumes = ("nrzbits",)

    def run(self, c: Ctx, nb, g):
        from . import canbus
        if not nb.units:
            return []
        ch = c.cap.channel(nb.pin)
        u0 = float(np.median(nb.units))
        given = nb.given_rate          # the hints' bit rate: the nominal bit time, read at it alone (as it is)
        # the bit time the line's runs give is the data phase's where its bits are the most (a switched rate): the
        # nominal one is a whole multiple of it, tried in turn; a line read as classic CAN at the first is no FD's
        _, length, _ = ch.runs(c.cap.n_samples)
        inner = length[1:-1].astype(np.float64)
        # where classic frames are many and FD ones few, the line's bit time falls between the two rates (2026-11-21,
        # synth-protocols-35: 1.25 nominal bits): the shortest runs (a data phase's bit) are a base too
        bases = [u0]
        if len(inner) and not given:
            short = float(np.percentile(inner, CAN_SHORT_PCT))
            if abs(short / u0 - 1) > 0.1:
                bases.append(short)
            # and the commonest run (a nominal bit, where most bits are nominal ones: 2026-11-21, synth-protocols-593
            # at 20 MS/s, 20 samples a bit, the median giving 24 and the shortest runs 8 where the data phase's are 4)
            r = np.round(inner[inner < 64 * u0]).astype(np.int64)
            if len(r):
                mode = float(np.argmax(np.bincount(r)))
                if mode >= 2 and all(abs(mode / b - 1) > 0.1 for b in bases):
                    bases.append(mode)
        tried = []
        # each multiple twice: of the base fit as a bit of its own (a data phase's: both phases' intervals are whole
        # ones of it), and fit itself (a data phase's intervals of 0.75 and 1.25 nominal bits pull it 5 % off: a clean
        # line of two or three long frames went unread)
        fits = {} if given else {b: canbus.bit_time(ch, b, nb.idle) or b for b in bases}
        for b0, m, whole in [(b, m, w) for b in bases for m in canbus.FD_RATIOS for w in (True, False)]:
            # a CAN bus's nominal rate is 1 Mb/s at most (FD's data phase alone goes faster)
            if c.cap.rate / (b0 * m) > CAN_MAX_NOMINAL or (given and m != 1):
                continue
            u = b0 if given else fits[b0] * m if whole else canbus.bit_time(ch, b0 * m, nb.idle) or b0 * m
            if any(abs(u / v - 1) < (0.03 if whole else CAN_FD_SAME) for v in tried):
                continue
            tried.append(u)
            # stuffing keeps a frame's runs to 5 bits, the bus's idle 11 or more: runs between (an error flag's
            # alone) in more than a few of them are no CAN at this bit time
            if len(inner) and float(np.mean((inner > 5.5 * u) & (inner < 10.5 * u))) > CAN_FORBIDDEN_RUNS:
                continue
            r = canbus.read(ch, c.cap.n_samples, u, nb.idle, fd_ratios=canbus.FD_RATIOS, give_up=CAN_FD_GIVE_UP)
            # (with those an error flag cut after their CRC, which held)
            frames = sorted(r["frames"] + r["flagged"], key=lambda f: f["tick"])
            errors = len(r["errors"]) - len(r["flagged"])
            if any(f.get("fd") for f in frames):
                break
            if b0 == u0 and m == 1 and len(frames) >= 2 and len(frames) >= 4 * errors:
                return []
        else:
            return []
        if not given:
            u = canbus.nominal_refit(ch, nb.idle, u, r["frames"], r["ends"])
        # the evidence in bits, each distinct frame once (a frame sent again tells nothing new): its CRC, and an FD
        # frame's stuff count
        seen, info = set(), 0.0
        for f in frames:
            key = (f["id"], f["ext"], f["dlc"], f["data"], f.get("fd", False), f.get("brs", False))
            if key in seen:
                continue
            seen.add(key)
            info += ((17 if canbus.FD_LENGTHS[f["dlc"]] <= 16 else 21) + CAN_FD_CHECK_BITS) if f.get("fd") else 15
        # (a frame an error flag ended is the bus's error, not the reading's: as many as were read)
        rate = len(frames) / (len(frames) + errors - min(len(r["broken"]), len(frames)))
        score = rate ** 2 * (1 - 0.5 ** (info / EVIDENCE_BITS))
        items = [{"start": f["tick"], "id": f["id"], "ide": int(f["ext"]), "dlc": f["dlc"], "data": f["data"],
                  "ack": f["ack"], "ok": "error" not in f, **({"error": f["error"]} if "error" in f else {}),
                  **({"fd": True, "brs": f["brs"], "esi": f["esi"]} if f.get("fd") else {}),
                  **({"data_ratio": f["data_ratio"]} if "data_ratio" in f else {}),
                  **({"end": f["e"]} if "e" in f else {})} for f in frames]
        ratios = sorted({f["data_ratio"] for f in frames if "data_ratio" in f})
        params = {"bitrate": c.cap.rate / u, "fd": True, "idle": nb.idle,
                  **({"data_bitrate": c.cap.rate / u * ratios[0]} if len(ratios) == 1 else {})}
        m = {"frames": len(frames), "fd_frames": sum(bool(f.get("fd")) for f in frames), "errors": errors,
             "ok_rate": rate, "evidence_bits": info}
        return [Node("can", params, {"data": nb.pin}, Stream("can.frames", items), m, layer_score=score, total=score,
                     broken=r["broken"])]


class DmxPlugin:
    name = "dmx512"
    consumes = ("chars",)

    def run(self, c: Ctx, rb, blocks):
        out = []
        for (s0, s1, u), cands, ch in blocks:
            if ch is None or len(ch.breaks) < 1:
                continue
            if ch.bits != DMX_CHAR_BITS:
                # a slot is 8 data bits and its stop: the shortest length the line's runs fit (a clock's burst of
                # lows 7 bits long fits 6 data bits, every slot 0) is no slot
                ch = typed.chars(c.cap, typed.async_symbols_segment(c.cap, c.sv, rb.pin, s0, s1, u, rb.idle),
                                 DMX_CHAR_BITS)
            r = UL.dmx512(ch, u, c.cap.n_samples)
            ck = r["checks"]
            # packets of a slot or two (a USB line's keep-alives between its idle gaps read as breaks) are no DMX512:
            # its controllers send a universe's channels, 24 and more a packet as a rule
            slots = [len(pk["data"]) // 2 for pk in r["packets"]]
            if not slots or float(np.median(slots)) < DMX_MIN_SLOTS:
                continue
            baud = c.cap.rate / u
            rate_ok = 1.0 if abs(baud / DMX_BAUD - 1) < DMX_RATE_TOL else 0.3
            # two packets at least; one alone where the capture is short, at DMX512's rate and with the slots of a
            # packet (a break a spike makes on another line holds two or three characters)
            if ck["packets"] < 2 and not (ck["packets"] == 1 and rate_ok == 1.0 and ck["chars"] >= DMX_ONE_PACKET):
                continue
            # a slot is active 9 bits at most (its start and eight 0s), a break 22 or more (88 us): a run between is no
            # DMX512 (the character reader takes any run of a character or more for a break: a DHT sensor's 50 us lows
            # read as slots of 0, every one framed)
            _, length, level = c.cap.channel(rb.pin).runs(c.cap.n_samples)
            # a square wave between the breaks (every run at both levels one length: a clock's bursts, gen's
            # burst_clock at 13.9 kHz is 9 bits a half period at 250 kbaud) reads as slots of 0 with a mark of 7 bits
            # between; DMX512's slots of 0 are 9 bits low and their stops 2 high
            inner_l, inner_v = length[1:-1] / u, level[1:-1]
            keep = inner_l < DMX_BREAK_S * DMX_BAUD * 0.97
            if _square(inner_l[keep & (inner_v == 1)], inner_l[keep & (inner_v == 0)]):
                continue
            act = length[1:-1][level[1:-1] != rb.idle] / u
            between = int(np.sum((act > DMX_SLOT_ACTIVE + 0.5) & (act < DMX_BREAK_S * DMX_BAUD * 0.97)))
            ck["between"] = between
            # the evidence in bits: a start code of 0 is 8 a packet, an RDM message's checksum 16 more
            # the slots' changes on the grid of 4 us: a UART of another rate read at 250 kbaud (its idle a break of the
            # other level) frames nine characters in ten by luck, its changes anywhere in the bits
            grid = _on_grid(c.cap.channel(rb.pin), [((s0, s1, u), cands, ch)])
            ck["on_grid"] = grid
            gridded = float(np.clip((grid - DMX_GRID_CHANCE) / DMX_GRID_SPAN, 0, 1)) if grid is not None else 1.0
            info = 8 * ck["start_code_0"] + 16 * ck["rdm"] + (DMX_RATE_BITS if rate_ok == 1.0 else 0)
            # and slots in them: a packet carries up to 512 (the bench's lines 30 or more a packet); breaks that
            # spikes make on another line hold two or three characters each
            score = ((ck["start_code_0"] / ck["packets"]) * (max(0, ck["framing_ok"] - between) / max(1, ck["chars"])) * rate_ok
                     * (1 - 0.5 ** (info / EVIDENCE_BITS)) * q(ck["chars"], 4) * gridded)
            out.append(Node("dmx512", {"baud": baud, "idle": rb.idle}, {"data": rb.pin},
                            Stream("dmx.packets", r["packets"]), dict(ck), layer_score=score, total=score))
        return out[:1]


# the plugins written in Python (state across frames, search, upper layers), then the frame-local protocols
# declared in decl/*.toml (docs/design.ja.md §3.2)
PLUGINS = ([SyncUnknownPlugin(), UartPlugin(), LinPlugin(), DmxPlugin(), CanFdPlugin(), SwioPlugin(), RgbLedPlugin(), DshotPlugin(), OokPlugin(),
            OneWirePlugin(), NecPlugin(), I2sPlugin(), JtagPlugin(), CjtagPlugin(), DhtPlugin(), SwimPlugin(), CecPlugin(), UsbPdPlugin(), SpdifPlugin(), DaliPlugin(), DccPlugin(), SentPlugin(), J1850Plugin(), SdmmcPlugin()]
           + load_all(["i2c", "spi", "rvswd"]) + load_all(["swd", "can", "mdio"]))
def _slow_at(edges: np.ndarray, k: int, rises: np.ndarray, raw_rises: np.ndarray | None = None,
             clock: np.ndarray | None = None, noise: np.ndarray | None = None,
             broken: np.ndarray | None = None, periods: float | None = None) -> np.ndarray:
    """Per edge, whether the clock around it is slow enough to filter pulses of k (its period 4k or more, the median
    of the periods before and after: a clock's own glitches do not make it look fast). With the clock as it is
    (raw_rises; its changes, and views.noise_runs of them): the cleaned clock's period counts where NOISY_RUNS of its runs
    around (NOISY_WINDOW each side) are a noise's, the period as it is elsewhere - decided around each edge, so that
    a piece of a long capture decides as the whole does. periods: that many times k instead of SLOW_PERIODS (the Rust
    core's slowat::slow_at_periods)."""
    edges = np.asarray(edges, np.int64)
    allow = np.zeros(len(edges), bool)
    near = np.flatnonzero(np.diff(edges) < k) + 1
    if len(near):
        t = edges[near]
        want = (SLOW_PERIODS if periods is None else periods) * k
        slow = K.local_period(rises, t, q=50) >= want
        if raw_rises is not None and clock is not None and noise is not None and len(clock) > 2:
            i = np.searchsorted(clock, t)
            a, b = np.maximum(i - NOISY_WINDOW, 0), np.minimum(i + NOISY_WINDOW, len(clock) - 1)
            noisy = (noise[b] - noise[a]) >= NOISY_RUNS * np.maximum(b - a, 1)
            if broken is not None:
                a, b = np.maximum(i - NOISY_WIDE, 0), np.minimum(i + NOISY_WIDE, len(clock) - 1)
                noisy |= (broken[b] - broken[a]) >= NOISY_RUNS * np.maximum(b - a, 1)
            slow = np.where(noisy, slow, K.local_period(raw_rises, t, q=50) >= want)
        allow[near] = slow
    return allow


SLOW_PERIODS = 4     # a clock this many times k a period or more: slow enough to filter pulses of k
NOISY_RUNS = 0.12    # a clock's runs around this share a noise's at least (views.noise_runs): its periods from it cleaned
NOISY_WINDOW = 64    # runs each side of an edge, for that share
NOISY_WIDE = 2048    # runs each side, for the share of runs breaking the clock's period (views.broken_runs)
CLEAN_NOISE_SHARE = 0.3   # a clock's runs this share a noise's (views.noise_runs): its typical run from it cleaned
I2C_INPUT_PASSES = 3      # timing.i2c_input run again on its output while it changes, at most this many times
GLITCH_SHARE_CLEANED = 0.9   # ... and where its typical run is its cleaned one's (crosstalk from a fast clock)
GLITCH_SHARE = 0.6    # a clock's runs this short a share or less: a view with them taken out
REBUILD_SHORT = 0.02  # a clock's runs half its median or less, this share or more: views with the clock rebuilt
REBUILD_FEW = 4       # ... and this many of them at least (one short run of a few dozen is no bounce)
REBUILD_MAX = 200_000  # changes of the clock: more is a line of pulses (an LED chain), not a bus's clock to rebuild
REBUILD_DATA = 4      # ticks (of each line's step): the data and select lines' bounces merged in those views
REBUILD_BELOW = 0.85  # a group read under this on the width views: its rebuilt views read too


def rebuilt_views(cap, sv, g, memo: dict | None = None):
    """Where the clock's runs hold short ones (REBUILD_SHORT of them half its median or less), the clock rebuilt from
    its period each way of views.REBUILDS, its data and select lines' bounces merged (REBUILD_DATA ticks): a bounce as
    long as the clock's half period (bouncing through it, or cancelling its next change) is no width a filter tells
    from the clock's own runs. Read only where the width views (glitch_views) read the group under REBUILD_BELOW: a
    rebuilt view that reads a bus as well as they do, with a word or two otherwise, would stand beside theirs as a
    rival and leave it ambiguous."""
    memo = {} if memo is None else memo
    ch = cap.channel(g.clock)
    r = np.diff(np.asarray(ch.edges, np.int64))
    short = int(np.count_nonzero(r <= 0.5 * np.median(r))) if len(r) else 0
    if len(r) < 16 or len(r) > REBUILD_MAX or short < REBUILD_FEW or short < REBUILD_SHORT * len(r):
        return
    if not V.bounces_paired(r, 0.5 * float(np.median(r)) + 1):
        # a spike's short runs stand alone amid long ones, a bounce's come side by side (the gap after the edge, the
        # pulse back): spikes are the width views' (rebuilt for them, a capture of spikes and crosstalk took 30 times
        # as long, nothing more read)
        return
    pins = {*g.data, *([g.select] if g.select else [])}
    others = {x.name: K.debounce(np.asarray(x.edges, np.int64), REBUILD_DATA * max(1, x.step))
              for x in cap.channels if x.name in pins}
    made = []
    for name, rebuild in V.REBUILDS:
        key = ("rebuilt", g.clock, name)
        if key not in memo:
            memo[key] = rebuild(ch.edges, ch.initial, cap.n_samples)
        ce = memo[key]
        if len(ce) < 16 or any(np.array_equal(ce, m) for m in made):
            continue
        made.append(ce)
        yield Capture(cap.rate, cap.n_samples, [replace(x, edges=ce) if x.name == g.clock else
                                                replace(x, edges=others[x.name]) if x.name in others else x
                                                for x in cap.channels]), name


def glitch_views(cap, sv, g, memo: dict | None = None):
    """The capture as is, plus a sibling view with short pulses (reflections)
    removed from the clock and data pins when the clock shows such pulses:
    runs of <= 4 samples that are rare compared with the clock's own half period.
    A clock whose edges ring (views.ringing) in one view only, each edge with its ringing one: as it is, every bit
    is read as often as its edge crosses, a reading as regular as the bus's own.
    memo: one analysis' store (a clock's groups share its runs and each pin's filtered edges)."""
    memo = {} if memo is None else memo
    ch = cap.channel(g.clock)
    if ("rung", g.clock) not in memo:
        memo[("rung", g.clock)] = V.ringing(ch.edges, ch.step, cap.rate)
    if rung := memo[("rung", g.clock)]:
        pins = {g.clock, *g.data, *([g.select] if g.select else [])}
        yield replace(cap, channels=[replace(x, edges=V.ringing_out(x.edges, rung)) if x.name in pins else x
                                     for x in cap.channels]), rung
        return
    yield cap, 0
    _, length, _ = ch.runs(cap.n_samples)
    inner = length[1:-1]
    if len(inner) < 16:
        return
    step = max(x.step for x in cap.channels if x.name in {g.clock, *g.data, *([g.select] if g.select else [])})
    # the clock's typical run, also with its pulses under BOUNCE_TICKS taken out: a bounce makes two short runs, so
    # with bounces at half the edges most runs are short and their median is a bounce's
    key = ("med", g.clock, step)
    if key not in memo:
        med = float(np.median(inner))
        clean = np.diff(np.asarray(V.spikes_out(ch.edges, BOUNCE_TICKS * step), np.int64))
        # (where most runs are left: a clock with runs under BOUNCE_TICKS loses them all, and its bursts are no run)
        # (crosstalk from a fast clock beside it can make three in four of its runs a spike's: a tenth left, 64 runs
        # and more, is still the clock's: 2026-11-21, spivar-14 with crosstalk, 563 of 2482)
        # (or, where most of its short runs are a noise's - a pulse beside a long run, views.noise_runs: crosstalk from a
        # free clock over a mostly idle bus, 12000 spikes beside an SWD clock's 482 changes, protomix-12; a LinkE's
        # clock's own short highs sit beside short lows and do not count)
        noisy = len(inner) and V.noise_runs(ch.edges, BOUNCE_TICKS * step)[-1] >= CLEAN_NOISE_SHARE * len(inner)
        if len(clean) >= 16 and (len(clean) >= 0.25 * len(inner) or (len(clean) >= 64 and len(clean) >= 0.1 * len(inner))
                                 or (len(clean) >= 64 and noisy)):
            med = max(med, float(np.median(clean)))
        memo[key] = med
        memo[("cleaned", g.clock, step)] = med > float(np.median(inner))
    med = memo[key]
    # (a clock whose typical run came from it cleaned has its short runs a noise's, however many: a share up to
    # GLITCH_SHARE_CLEANED of them still gives the views)
    share_max = GLITCH_SHARE_CLEANED if memo[("cleaned", g.clock, step)] else GLITCH_SHARE
    # Short pulses relative to the clock's own runs (reflections last a few ns,
    # i.e. more samples at higher rates; single-sample spikes at any rate).
    lim = max(float(step), 0.25 * med)
    short = inner <= lim
    pins = {g.clock, *g.data, *([g.select] if g.select else [])}
    seen = inner[short]
    if not short.any():
        # a clean clock, its data or select lines with short pulses (crosstalk onto SDA from a line beside it: a
        # pulse while SCL is high reads as a START or STOP): those lines' rare short runs decide alike
        for x in cap.channels:
            if x.name in pins and x.name != g.clock and len(x.edges) > 2:
                r = np.diff(np.asarray(x.edges, np.int64))
                s = r <= lim
                if 0 < s.mean() < GLITCH_SHARE:
                    seen = np.concatenate((seen, r[s]))
    # (bounces at half the edges make a third of the runs short: still a view; the widths stay under half a run)
    if med >= 3 and len(seen) and short.mean() < share_max:
        # the filter width is undecidable here: fixed small widths and one from
        # the observed short pulses are siblings; plugins' checks pick. A width
        # never exceeds half the clock's typical run.
        k_rel = int(max(2 * step, min(0.3 * med, np.quantile(seen, 0.95) + step)))
        made = [[x.edges for x in cap.channels if x.name in pins]]      # the lines as they are: yielded above
        for k in sorted({2 * step, 3 * step, 5 * step, k_rel}):
            if k > 0.5 * med:
                continue
            # only where the clock around is slow enough for k (its period 4k or more): a capture whose clock
            # changes speed (a LinkE connecting slowly, then reading fast) keeps its fast clock's short highs. The
            # period from the clock with its pulses of k taken out where a share of its runs around are a noise's
            # (NOISY_RUNS or more, short beside a long one: bounces, spikes, crosstalk split its periods, and the
            # median of them was a noise's); else as it is (a LinkE's clock, its fast stretches' highs of a sample
            # its own) - _slow_at, views.noise_runs
            if ("rises", g.clock, k) not in memo:
                raw = np.asarray(ch.edges, np.int64)
                ce = V.spikes_out(raw, k)
                memo[("rises", g.clock, k)] = (ce[K.edge_levels(ce, ch.initial) == 1],
                                               raw[K.edge_levels(raw, ch.initial) == 1])
            rises = memo[("rises", g.clock, k)]

            def filtered(x):
                kx = ("pin", g.clock, x.name, k)
                if kx not in memo:
                    if ("noise", g.clock) not in memo:
                        memo[("noise", g.clock)] = V.noise_runs(ch.edges, BOUNCE_TICKS * step)
                        memo[("broken", g.clock)] = V.broken_runs(ch.edges, BOUNCE_TICKS * step)
                    memo[kx] = V.spikes_out(x.edges, k, _slow_at(x.edges, k, rises[0], rises[1],
                                                                np.asarray(ch.edges, np.int64),
                                                                memo[("noise", g.clock)], memo[("broken", g.clock)]))
                return memo[kx]
            chans = [replace(x, edges=filtered(x)) if x.name in pins else x for x in cap.channels]
            # a width that takes out nothing more than a smaller one gives the same lines: read once
            lines = [x.edges for x in chans if x.name in pins]
            if any(all(np.array_equal(p, q) for p, q in zip(m, lines)) for m in made):
                continue
            made.append(lines)
            yield Capture(cap.rate, cap.n_samples, chans), k
    if 2 * med >= survey_mod.SPIKE_PERIOD * step and 2 * step > 0.5 * med and short.mean() < share_max:
        # a clock too fast for the widths above (its runs under 4 samples: 2 is over half of one) but with halves of
        # two samples or more: its lines with their pulses of a sample taken out (spikes, crosstalk; each with its
        # own two changes), as the survey's view of such a clock (survey.gated_view), where the clock's own pulses of
        # a sample are a noise's (most break its period; a LinkE's V203 at 50 MS/s has highs of a sample, its own)
        # (the clock's own runs of a sample kept as they are, its data lines still cleaned: views.own_short_runs)
        own = V.own_short_runs(ch.edges, step)
        chans = [replace(x, edges=V.pulses_out(x.edges, 2 * x.step, middle=x.name == g.clock))
                 if x.name in pins and not (own and x.name == g.clock) else x for x in cap.channels]
        if any(len(a.edges) != len(b.edges) for a, b in zip(chans, cap.channels)):
            yield Capture(cap.rate, cap.n_samples, chans), 2 * step


I2C_SETTLE = 7      # ticks: a change's bounces within this of it taken as one (kernels.settled)
I2C_SETTLE_PERIODS = 2   # the clock around this many times I2C_SETTLE a period or more: bounces merged there


def i2c_rests_high(cap, sv, pin: str) -> bool:
    """Whether a line may be an I2C bus's: pulled up, it idles high (its idle level, its level as the capture starts -
    a bus left held low at its end - or its longest run's: a piece of a busy bus, SDA low more than high). A clock
    idling low (an SPI's in mode 0 or 1) is no SCL, nor a line low at rest an SDA; the Rust core's i2c::candidates."""
    ch = cap.channel(pin)
    if sv.features[pin].idle_level == 1 or int(ch.initial) == 1:
        return True
    _, length, level = K.runs(np.asarray(ch.edges), int(ch.initial), int(cap.n_samples))
    # (of runs as long, the last: Rust's max_by_key)
    return bool(level[len(length) - 1 - int(np.argmax(length[::-1]))] == 1)


I2C_REST_HIGHS = 2.0     # SCL's longest high this many times its usual one: the bus at rest, not a bit


def i2c_rest_together(cap, scl: str, sda: str) -> bool:
    """Whether the two rest high together: SDA high in the middle of SCL's longest high, one far longer than a bit's. A
    piece of a busy bus that starts inside a transfer rests high for a shorter time than SDA is low for a byte's zeros
    (`i2c_rests_high` finds neither line at rest); the Rust core's i2c::rest_together."""
    a, b = cap.channel(scl), cap.channel(sda)
    start, length, level = K.runs(np.asarray(a.edges), int(a.initial), int(cap.n_samples))
    start, high = start[level == 1], length[level == 1]
    if len(high) < 4:
        return False
    k = int(np.argmax(high))
    if high[k] < I2C_REST_HIGHS * float(np.sort(high)[len(high) // 2]):
        return False
    at = int(start[k] + high[k] // 2)
    return (int(b.initial) ^ (int(np.searchsorted(np.asarray(b.edges), at, "right")) & 1)) == 1


def i2c_fewer_clock(cap, scl: str, sda: str) -> bool:
    """Whether a "SCL" changes less than half as often as its "SDA", as the lines are and as they settle (pulses under
    4 samples out: spikes, crosstalk): no I2C's, whose clock changes twice a bit and its data once at most."""
    a, b = np.asarray(cap.channel(scl).edges), np.asarray(cap.channel(sda).edges)
    return 2 * len(K.deglitch(a, 4)) < len(K.deglitch(b, 4)) and 2 * len(a) < len(b)


STOPPED_AFTER = 16       # SDA's changes after SCL's last one, for SCL to have stopped part way


def to_the_clocks_end(cap, scl: str, sda: str):
    """The two lines to where SCL stopped, where it did: SCL silent from some point to the end, longer than ever before
    in its life, SDA going on (a glitch filter locked up, a wire come off). The bus is read up to there; what SDA does
    after it, no clock tells. None where SCL did not stop; the Rust core's i2c::to_the_clock_s_end."""
    a, b = cap.channel(scl), cap.channel(sda)
    ea, eb = np.asarray(a.edges, np.int64), np.asarray(b.edges, np.int64)
    if len(ea) < 2 or not len(eb):
        return None
    last = int(ea[-1])
    k = int(np.searchsorted(eb, last, "right"))
    if len(eb) - k < STOPPED_AFTER or int(eb[-1]) - last <= int(np.diff(ea).max()):
        return None
    k += (int(b.initial) ^ (k & 1)) == 0       # (the STOP that ends the last transfer: SDA's next change where it is low)
    n = max(last, int(eb[k - 1]) if k else 0) + 1
    return Capture(cap.rate, n, [a, replace(b, edges=eb[:k])])


def _i2c_clock_stopped(cap, sv, hints: dict | None, group_ok, have: list) -> list:
    """The I2C readings of the pairs whose clock stopped part way, each of its lines up to there: the survey, looking
    at the whole, finds a "SDA" that keeps to no clock (and a UART reads it, a bus's bits framed by luck). Pairs read as
    I2C whole (`have`) are left as they are."""
    read = {(n.roles.get("scl"), n.roles.get("sda")) for n in have if n.analyzer == "i2c"}
    out = []
    for scl in sv.active:
        for sda in sv.active:
            if scl == sda or (scl, sda) in read or not group_ok(Group("sync", clock=scl, data=(sda,))):
                continue
            cut = to_the_clocks_end(cap, scl, sda)
            if cut is not None and not i2c_fewer_clock(cut, scl, sda):
                out += [n for n in analyze(cut, {**(hints or {}), "protocols": ["i2c"]}).roots
                        if n.analyzer == "i2c" and (n.roles.get("scl"), n.roles.get("sda")) == (scl, sda)]
    return out


def same_time(a, b, n: int) -> float:
    """The share of the capture's n samples in which line b (a view of a) is at the level a is: the level differs
    between every other change of the changes not both have. (The Rust core's spi::same_time.)"""
    if n <= 0:
        return 1.0
    sym = np.setxor1d(np.asarray(a.edges, np.int64), np.asarray(b.edges, np.int64))
    points = np.clip(np.concatenate(([0], sym, [n])), 0, n)
    first = int(int(a.initial) != int(b.initial))
    w = np.diff(points)
    return 1.0 - float(w[(np.arange(len(w)) + first) % 2 == 1].sum()) / n


def _spi_data_kept(nodes, cap, view_cap, data) -> None:
    """An SPI reading of a view is as sure as its least kept data line: each data line as the view cleaned it against
    the line as captured, the share of the time it is that line. Cleaning takes out noise, pulses of little time; a
    line made of runs that short (a free clock faster than the bus's half) is rubbed out to a flat line the bus clock's
    crosstalk leaves a few changes on, read as one more data line (the Rust core's evidence.data_kept, rust plan notes
    §68, §69)."""
    if not nodes:
        return
    kept = min((same_time(cap.channel(d), view_cap.channel(d), int(cap.n_samples)) for d in data), default=1.0)
    if kept < 1.0:
        for n in nodes:
            n.layer_score *= kept
            n.total *= kept
            n.metrics["data_kept"] = kept


def _spi_select_kept(nodes, cap, view_cap, select) -> None:
    """And as sure as its select is kept the same way: a free clock rubbed out at the clock's pace holds every transfer
    in one window as a select of a session does (spixtalk/multi-277: a 2 MHz clock's burst over most of the capture
    beside a bus at 100 kHz; the Rust core's evidence.select_kept, rust plan notes §75)."""
    if not nodes or select is None:
        return
    kept = same_time(cap.channel(select), view_cap.channel(select), int(cap.n_samples))
    if kept < 1.0:
        for n in nodes:
            n.layer_score *= kept
            n.total *= kept
            n.metrics["select_kept"] = kept


def spi_flat_data(cap, t, bounds, data) -> bool:
    """Whether a reading has a data line its frames read as no line: busy through the frames as captured (ROLE_MIN
    changes or more between a frame's first and last sampling edges) and flat there in a data line's view at the
    reading's pace (its runs under ROLE_DATA of the period out, shortest first: fewer than ROLE_MIN changes left) - a
    free clock rubbed out, its crosstalk taken out with it, read as a line holding one level through every word
    (spixtalk/multi-94, 147: a 2 MHz clock beside a bus at 100 kHz, rust plan notes §75). t: the reading's sampling
    edges, bounds: its frames ([a, b) of t). The Rust core's spi::flat_data."""
    t = np.asarray(t, np.int64)
    b = np.asarray(bounds, np.int64).reshape(-1, 2)
    b = b[b[:, 1] - b[:, 0] >= 2]
    if not len(b):
        return False
    diffs = np.concatenate([np.diff(t[x:y]) for x, y in b])
    if len(diffs) < ROLE_MIN:
        return False
    k = max(2, _half_up(ROLE_DATA * float(np.median(diffs))))
    lo, hi = t[b[:, 0]], t[b[:, 1] - 1]

    def inside(e) -> int:
        j = np.searchsorted(lo, e, side="right") - 1
        return int(np.count_nonzero((j >= 0) & (e <= hi[np.maximum(j, 0)])))

    for d in data:
        raw = np.asarray(cap.channel(d).edges, np.int64)
        if inside(raw) >= ROLE_MIN and inside(K.shortest_first(raw, k)) < ROLE_MIN:
            return True
    return False


def _spi_without_unheld(nodes, g, groups: list) -> None:
    """An SPI reading of three data lines or more of which one does not hold its level up to the sampling edges (its
    bits read from the clock's crosstalk: declarative.data_held) is read again without that line, a group of its own
    added to `groups` (the taxonomy's variants keep every line keeping to the clock together, or each alone): the
    lines that are the bus's read together, their reading weighed against the whole one's."""
    for n in nodes:
        held = getattr(n, "held", None)
        if not held or min(held.values()) >= 1.0:
            continue
        worst = min(held, key=lambda d: (held[d], d))
        rest = tuple(d for d in g.data if d != worst)
        if not any(x.kind == "sync" and x.clock == g.clock and x.data == rest and x.select == g.select for x in groups):
            groups.append(replace(g, data=rest))


ROLE_DATA = 0.75        # a data line's runs shorter than this share of the clock's period are no bit of it
ROLE_INSIDE = 0.5       # a line's changes inside the reading's frames past chance (their share of the time), this share
ROLE_PHASE = 0.75       # ... and of those, this share a quarter period or more from every sampling edge (chance: 1/2)
ROLE_Z = 3.0            # ... and that many past chance (a half) by this many standard deviations
ROLE_MIN = 8            # ... this many of them at least
ROLE_BITS = 7           # the clock's periods in the frames at least: a byte's
ROLE_FEW = 3            # ... or this many, every one at one place of the clock's period: this rarely by chance, ...
ROLE_CHANCE = 0.003
ROLE_NEAR = 0.01        # ... a line of no part in the bus moving in its frames only this often at least
ROLE_FREE = 16          # a line as captured running on outside the frames, this many runs of it or more, ...
ROLE_STEADY = 0.9       # ... this share of them of each level's middle length: a free clock, none of the bus's data
ROLE_DUTY = 0.25        # ... its shorter level this share of its period at least (a pulse coupled in is no clock's)
ROLE_BYTE = 16          # a clock's changes a byte: a line whose windows each hold another's whole bytes selects that one
ROLE_FRAMED = 0.95      # a select's windows at one level holding this share of the frames, each inside one
ROLE_SNUG = 0.5         # ... and this share of those windows snug at their start


def _half_up(x: float) -> int:
    return int(math.floor(x + 0.5))


def spi_roles(cap, t, bounds, taken, has_select: bool, own: tuple = ()) -> tuple[dict, dict, tuple]:
    """The lines a reading leaves out that its frames say are its bus's: each line read in the view of the role it is
    tried for, at the clock's scale - a data line holds a bit a period, a select a window around transfers - its
    shorter runs taken out (shortest first): a line beside a fast neighbour takes its crosstalk in pulses of a few
    samples where the bus is sampled a few times a period, which no cleaning at a share of the clock's half period
    takes out, and the line is read as faster than the clock, never as its data or select (rust plan notes §71).
    t: the reading's sampling edges, bounds: its frames ([a, b) of t), taken: its lines. A line is data where its
    changes (in that view) fall in the frames and a quarter period or more from the sampling edges, a select (where
    the reading has none) where its windows at one level hold the frames, each inside one, in two windows at least.
    (data lines, selects): {name: its changes in that view}, in the lines' order, a select's with how surely it is
    one (the share of the frames its windows hold, times the share of them snug) and its active level (the level of
    the windows holding them); and, where the selects found share the frames, of `own` (the reading's data lines)
    those no data in that view. The Rust core's spi::roles."""
    t = np.asarray(t, np.int64)
    b = np.asarray(bounds, np.int64).reshape(-1, 2)
    b = b[b[:, 1] - b[:, 0] >= 2]
    if not len(b):
        return {}, {}, ()
    diffs = np.concatenate([np.diff(t[x:y]) for x, y in b])
    if len(diffs) < ROLE_BITS:
        return {}, {}, ()
    period = float(np.median(diffs))
    k_data, k_sel = max(2, _half_up(ROLE_DATA * period)), max(2, _half_up(period))
    # (a data line changes between a frame's first and last sampling edges, a select at its ends only)
    first, last = t[b[:, 0]], t[b[:, 1] - 1]
    lo, hi = first, last
    bits = int((b[:, 1] - b[:, 0]).sum())
    # (the frames' share of the capture: the share of a line's changes falling in them by chance)
    span = np.maximum(np.minimum(hi, cap.n_samples) - np.maximum(lo, 0), 0)
    chance = min(1.0, float(span.sum()) / max(1, int(cap.n_samples)))

    def framed(e):
        """A line's changes in the frames, and whether they are there past chance and one a bit at most."""
        j = np.searchsorted(lo, e, side="right") - 1
        ins = e[(j >= 0) & (e <= hi[np.maximum(j, 0)])]
        # (a change within a period of a frame's ends is neither in it nor out: the first bit set before its sampling
        # edge, the line let go after the last)
        i, z = np.searchsorted(lo, e, side="right"), np.searchsorted(hi, e)
        n_f = len(lo) - 1
        ends = (i == z) & (((i <= n_f) & (lo[np.minimum(i, n_f)] - e <= period))
                           | ((i > 0) & (e - hi[np.maximum(i - 1, 0)] <= period)))
        n_all = len(e) - int(np.count_nonzero(ends))
        return ins, len(ins) - chance * n_all >= ROLE_INSIDE * (1 - chance) * n_all and len(ins) <= bits

    def free(raw) -> bool:
        """Whether a line as captured runs on outside the frames as a clock of its own."""
        at = np.searchsorted(lo, raw, side="right")
        out = at == np.searchsorted(hi, raw)                # (the changes in no frame, and the gap each is in)
        k = np.flatnonzero(out[:-1] & out[1:] & (at[:-1] == at[1:]))
        if len(k) < ROLE_FREE:
            return False
        w = np.diff(raw)[k]
        sides = [w[k % 2 == x] for x in (0, 1)]
        if min(len(x) for x in sides) == 0:
            return False
        mid = [float(np.median(x)) for x in sides]
        steady = sum(int(np.count_nonzero(np.abs(x - m) <= max(1.0, m / 4))) for x, m in zip(sides, mid))
        return min(mid) >= ROLE_DUTY * sum(mid) and steady >= ROLE_STEADY * len(k)

    def selects(raw) -> bool:
        """Whether a line as captured selects a bus of others: between its changes, by turns, another line stands
        still and sends whole bytes of a clock's (16 changes each), two windows of them at least."""
        if len(raw) < 4:
            return False
        for x in cap.channels:
            if x.name in taken or len(x.edges) < 2 * ROLE_BYTE:
                continue
            y = np.asarray(x.edges, np.int64)
            n = np.searchsorted(y, raw[1:]) - np.searchsorted(y, raw[:-1], side="right")
            for on, off in ((n[::2], n[1::2]), (n[1::2], n[::2])):
                if len(on) >= 2 and not off.any() and (on > 0).all() and not (on % ROLE_BYTE).any():
                    return True
        return False

    def is_data(e, raw) -> bool:
        """`e`: the line's changes in a data line's view, `raw`: as captured. (The select of another bus moves with
        that one's transfers, by chance in this one's frames: size/mixed-174 + crop:0:0.25.)"""
        return moves_as_data(e, raw) and not selects(raw)

    def moves_as_data(e, raw) -> bool:
        ins, fits = framed(e)
        if len(ins) < ROLE_FEW or not fits:
            return False
        k = np.clip(np.searchsorted(t, ins), 1, len(t) - 1)
        d = np.minimum(np.abs(ins - t[k]), np.abs(ins - t[k - 1]))
        # (and alone between their two sampling edges: a data line changes once a bit at most - a line of another bus
        # at about the pace of a slower part of the frames changes twice in many, mixed-freqhop-16)
        _, at, n = np.unique(np.searchsorted(t, ins), return_inverse=True, return_counts=True)
        away = int(np.count_nonzero((d >= period / 4) & (n[at] == 1)))
        # (half of them by chance: above it by ROLE_Z standard deviations - a few changes of another bus's line left in
        # its view fall there by chance)
        if len(ins) >= ROLE_MIN and away >= ROLE_PHASE * len(ins) \
                and away - 0.5 * len(ins) >= ROLE_Z * 0.5 * math.sqrt(len(ins)):
            # (a free clock at the bus's pace, sampled a few times a period: its halves taken out of the view but where
            # the bus's crosstalk stretched one, in the frames - spixtalk/multi-187, rust plan notes §95)
            return not free(raw)
        # (a line moving all along, faster than a data line, has few changes only in its view: a free clock's halves
        # are taken out but where crosstalk stretched one, in the frames - spimulti-174 and -736 + xtalk:0.3, rust plan
        # notes §95)
        if away < len(ins) or not framed(raw)[1]:
            return False
        # (few changes - a transfer or two of a byte or two -, every one away from the sampling edges: how likely a
        # line of no part in the bus has them all in the frames, at one place between two sampling edges. The arc they
        # gather in, from the edge before or to the edge after, as a share of the period: n points in an arc of width
        # w by chance, n w^(n-1); each in the frames by chance, their share of the time - all of them ROLE_NEAR at
        # least, a line beside a bus moving as it is used: an enable, an interrupt)
        n = len(ins)
        w = min(1.0, min(int(x.max() - x.min()) + 1 for x in (ins - t[k - 1], t[k] - ins)) / period)
        return 2.0 * n * w ** (n - 1) * max(chance ** n, ROLE_NEAR) <= ROLE_CHANCE

    data, sel = {}, {}
    held_by: dict = {}        # (line, level): the frames its windows hold at the scale holding most (_role_select_set)
    # (a select's windows hold a frame from half a period inside its first and last sampling edges: the select's own
    # change moved past the frame's first edge by crosstalk's pulses its view takes out - spicsx/lowrate-31, 11 frames
    # of 12 held, its select's change a sample after the 6th frame's first sampling edge, rust plan notes §76)
    near = int(period // 2)
    hold_first, hold_last = first + near, np.maximum(last - near, first + near)
    for x in cap.channels:
        if x.name in taken or len(x.edges) < 2:
            continue
        raw = np.asarray(x.edges, np.int64)
        e = K.shortest_first(raw, k_data)
        if is_data(e, raw):
            data[x.name] = e
            continue
        if has_select:
            continue
        # (a select's view at the clock's period, and at twice and four times that up to a frame's length: a select
        # beside a fast line takes its crosstalk in pulses so many that some run on past a period, splitting its
        # windows (spivar-1035 + xtalk:0.3, spicsx); its windows hold whole frames at every scale)
        # (the frames each level leaves between two sampling edges in the finest view, the clock idle meanwhile: a
        # deselection, which no coarser view's window holds across)
        fine = K.shortest_first(raw, k_sel)
        cut = [_idle_away(fine, int(x.initial), a, t, b) for a in (0, 1)]
        for k in _select_scales(k_sel, last - first):
            e = K.shortest_first(raw, k)
            if len(e) < 2:
                continue
            # (the share of the time the view keeps the line's level: a select's crosstalk pulses take little of it,
            # a free clock or a burst clock rubbed out at a coarse scale much - framing the frames as a slow line does)
            kept = same_time(x, replace(x, edges=e), int(cap.n_samples))
            for a in (0, 1):
                got = _select_holds(e, int(x.initial), a, hold_first, hold_last, period, cut[a])
                # (a select moves for its transfers: SELECT_USED of its windows at the level, at least, hold frames -
                # a selection with no clock in it is a select's too, a line toggling on its own frames few of its
                # windows. Once the select's changes against the frames' bits, a line changing more than an eighth
                # as often: a select of few transfers and some empty selections was none, spicsx-59, rust plan
                # notes §74)
                if got is not None and got[1] < SELECT_USED * _level_windows(len(e), int(x.initial), a):
                    got = None
                if got is not None and ((x.name, a) not in held_by
                                        or got[0].sum() > held_by[(x.name, a)][0].sum()):
                    held_by[(x.name, a)] = (*got, e, kept)
                if got is None or got[0].mean() < ROLE_FRAMED or got[1] < 2:
                    continue
                # (as sure as its windows frame, are snug and keep the line; of the scales, the surest, then the
                # finest)
                sure = float(got[0].mean()) * got[2] * kept
                if x.name not in sel or sure > sel[x.name][1]:
                    sel[x.name] = (e, sure, a)
    # (of the lines whose windows hold the frames, the surest only: the bus has one select, and a slow line idle
    # through bursts of transfers holds them as a session's select does - the other I2C's SDA, high between its
    # transactions, as sure as the bus's own select but for the time its view keeps (nack-50 + spike:0.1, a rival
    # read with each, rust plan notes §76))
    if len(sel) > 1:
        top = max(sel, key=lambda name: sel[name][1])
        sel = {top: sel[top]}
    unfit = ()
    if not has_select and not sel:
        sel = _role_select_set(held_by)
        # (where selects share the frames, the reading's own data lines that are none in a data line's view - ROLE_MIN
        # changes there or more, not in the frames past chance or not between the sampling edges: a free clock's
        # crosstalk left, a slow PWM - are left out of its readings with them: read without a select, the frames of
        # every target, such a line kept to the clock by chance, and with the selects found it would be read as the
        # bus's data (spixtalk-35, spimulti-46 + xtalk:0.3:01))
        # (a line changing ROLE_MIN times or more as captured that its data view leaves with fewer, flat through the
        # frames - a free clock's burst away from them, rubbed out at the bus's pace - is no data either: read without
        # a select, it kept a level the frames read as bits, and with the selects found it would be every target's
        # (spimulti-1053 + xtalk:0.3:01, 107 + xtalk:0.3))
        if sel:
            unfit = tuple(x.name for x in cap.channels if x.name in own and len(x.edges) >= ROLE_MIN
                          and not is_data(K.shortest_first(np.asarray(x.edges, np.int64), k_data),
                                          np.asarray(x.edges, np.int64)))
    return data, sel, unfit


ROLE_SCALES = 3          # a select's views: at the clock's period, and twice and four times it (up to a frame)
ROLE_SET_MAX = 8         # select-like lines tried in sets at most (a target on each: _role_select_set)


def _level_windows(changes: int, initial: int, a: int) -> int:
    """A line's windows at level `a` (its runs, the capture's first and last included) where it changes `changes`
    times from `initial`."""
    n = changes + 1
    return (n + 1) // 2 if initial == a else n // 2


def _select_scales(k: int, spans: np.ndarray) -> list[int]:
    """The run lengths a select's views take out below: the clock's period, then doubled up to the frames' middle
    length (a select's window holds a whole frame), ROLE_SCALES at most."""
    top = int(np.median(spans)) if len(spans) else k
    out = [k]
    while len(out) < ROLE_SCALES and 2 * out[-1] <= top:
        out.append(2 * out[-1])
    return out


def _idle_away(e, initial: int, a: int, t, b) -> np.ndarray:
    """The frames (b: [a, b) of the sampling edges t) a line's view e leaves level `a` in between two of their sampling
    edges, a run at the other level with no sampling edge in it: the clock idle while the select let go, a deselection.
    A coarser view rubs such a run out with crosstalk's pulses and holds the selections on either side as one window, a
    frame of the transfers in them (tests/test_spi_select_toggling: 16 selections of a bit each read as a 16-bit
    transfer); a select's run let go under crosstalk while the clock runs on holds a sampling edge (its view's runs are
    a period long at least, rust plan notes §75). The Rust core's spi::idle_away."""
    e = np.asarray(e, np.int64)
    out = np.zeros(len(b), bool)
    for i, (x, y) in enumerate(b):
        if y - x < 2:
            continue
        lo = np.searchsorted(e, t[x:y - 1], side="right")
        hi = np.searchsorted(e, t[x + 1:y], side="left")
        for p, q in zip(lo, hi):
            # (a run between changes p..q, all strictly between the two edges, at the other level)
            if any((initial ^ ((m + 1) & 1)) != a for m in range(p, q - 1)):
                out[i] = True
                break
    return out


def _select_holds(e, initial: int, a: int, first, last, period: float, cut=None):
    """The frames a line's windows at level `a` hold, each whole inside one (a mask), how many windows hold them, and
    the share of those windows snug at their start (made active just before the first frame it holds - a margin no
    longer than that frame and two periods; another target's select holds the frames in its idle level, as a slow
    line does in its levels, its windows starting anywhere before them). None where they hold none or are not snug.
    `cut`: the frames a deselection splits (_idle_away), held by none."""
    w = np.searchsorted(e, first, side="right")
    held = (w == np.searchsorted(e, last, side="left")) & ((initial ^ (w & 1)) == a)
    if cut is not None:
        held &= ~np.asarray(cut, bool)
    if not held.any():
        return None
    ws, at = np.unique(w[held & (w > 0)], return_index=True)
    snug = 1.0
    if len(ws):
        f0, l0 = first[held & (w > 0)][at], last[held & (w > 0)][at]
        # (or all of them the same time before it: scoring.steady)
        lead = f0 - e[ws - 1]
        snug = 1.0 if steady(lead) else float(np.mean(lead <= (l0 - f0) + 2 * period))
    if snug < ROLE_SNUG:
        return None
    return held, len(np.unique(w[held])), snug


def _role_select_set(held_by: dict) -> dict:
    """A target on each select (one clock and its data lines, a CS a target, rust plan notes §72): where no line's
    windows hold the frames, the lines whose windows hold them between them - each frame in one line's only, the
    lines two at least, together ROLE_FRAMED of the frames; of such sets the one holding the most, then of the fewest
    lines, then the surest (spimulti + xtalk, spivar-1037: a select under crosstalk read by no reading, the frames of
    its target read without one). held_by: {(line, level): (frames held, windows, snug, view, the time the view keeps
    the line)}, in the lines' order. {name: (its view, the share they hold times its windows' snug share and the time
    its view keeps it, its active level)}, in the lines' order."""
    order = list(dict.fromkeys(name for name, _ in held_by))
    cands = sorted(held_by.items(), key=lambda kv: (-int(kv[1][0].sum()), order.index(kv[0][0]), kv[0][1]))
    cands = cands[:ROLE_SET_MAX]
    if len(cands) < 2:
        return {}
    n = len(cands[0][1][0])
    best: list = [(0, 0, 0.0), ()]

    def dfs(i, used, chosen):
        if i == len(cands):
            if len(chosen) >= 2:
                key = (int(used.sum()), -len(chosen), sum(cands[j][1][2] for j in chosen))
                if key > best[0]:
                    best[:] = [key, tuple(chosen)]
            return
        dfs(i + 1, used, chosen)
        h = cands[i][1][0]
        if not (h & used).any() and all(cands[j][0][0] != cands[i][0][0] for j in chosen):
            dfs(i + 1, used | h, chosen + [i])
    dfs(0, np.zeros(n, bool), [])
    if best[0][0] < ROLE_FRAMED * n:
        return {}
    share = best[0][0] / n
    got = {cands[j][0][0]: (cands[j][1][3], share * cands[j][1][2] * cands[j][1][4], cands[j][0][1])
           for j in best[1]}
    return {name: got[name] for name in order if name in got}


def _as_whole(n, framed: float | None = None) -> float:
    """A reading's score had its select's framing counted `framed` words (all of them where None is given), where it
    counted fewer, a line left out that may be its bus's (declarative.FRAMED_PART). The Rust core's spi as_whole."""
    counted = getattr(n, "counted", None)
    if counted is None or "cs" not in n.roles or not counted[0]:
        return n.total
    words, lines, own, scale = counted
    framed = lines if framed is None else framed
    return n.total * q(words + framed, scale) / q(words + own, scale) if framed > own else n.total


def _spi_role_groups(nodes, g, view_cap, cap, groups: list) -> None:
    """The groups of an SPI reading's lines with the lines its frames say are its bus's (spi_roles) - every data line
    found, each alone, and each select found - read on the reading's view with those lines in their roles' views."""
    for n in nodes:
        # (its select's framing counted whole: what holds it back may be the line looked for)
        if _as_whole(n) <= ROLE_FLOOR or getattr(g, "role_view", None) is not None:
            continue
        fr = n.layers.get("frames") if isinstance(getattr(n, "layers", None), dict) else None
        if fr is None:
            continue
        taken = {g.clock, *g.data, *([g.select] if g.select else [])}
        data, sel, unfit = spi_roles(cap, fr.source.t, fr.bounds, taken, g.select is not None, g.data)
        if not data and not sel:
            continue
        # (the reading's data lines, those no data in their role's view out: read with what was found, they would be
        # the bus's too)
        own = tuple(x for x in g.data if x not in unfit)
        sets = [(tuple(sorted({*own, *data})), s) for s in ([g.select] if g.select else [None]) + list(sel)]
        sets += [(tuple(sorted({*own, d})), g.select) for d in data if len(data) > 1]
        sets += [(own, s) for s in sel if data]
        for d, s in dict.fromkeys(sets):
            if not d or (d == g.data and s == g.select):
                continue
            chans = []
            for x in view_cap.channels:
                if x.name in data and x.name in d:
                    x = replace(x, edges=data[x.name])
                elif x.name == s and s in sel:
                    x = replace(x, edges=sel[s][0])
                chans.append(x)
            ng = Group("sync", clock=g.clock, data=d, select=s, score=g.score)
            ng.role_view = replace(view_cap, channels=chans)
            ng.role_edge = n.params.get("sample_edge")       # (read on the reading's own edge only)
            # (a select found read at the level of its windows holding the frames: read again, its level decided anew
            # by how much of each window the clock fills, one window idle round the other targets' six transfers
            # filled as much of itself as two one-byte selections did of theirs - spixtalk/multi-280, rust plan
            # notes §78)
            ng.role_cs_active = sel[s][2] if s in sel else None
            ng.role_base = (float(n.total) * (sel[s][1] if s in sel else 1.0), _fit(n.metrics),
                            tuple(x for x in d if x not in g.data), s if s != g.select else None)
            ng.role_of = n
            groups.append(ng)


def _fit(m: dict) -> float | None:
    """A reading's frames of whole words, of those the capture holds whole (its read fit; 1.0 where it tells none,
    None where it holds no frame whole)."""
    if "frames_fit" not in m:
        return 1.0
    whole = m.get("frames_whole", m.get("frames", 0))
    return float(m["frames_fit"]) / whole if whole else None


def _spi_role_scores(nodes, g, cap) -> None:
    """A reading of an SPI reading's lines with the lines its frames found (_spi_role_groups) is as sure as that
    reading (times how surely a select added is one: spi_roles), times the share of the time each data line added is
    as captured (its pulses taken out: the Rust core's data_kept) and its frames' fit against that reading's (a
    select's windows framing words otherwise: worse, never better; none whole: 0). Its lines' relations as captured
    do not count: the frames found them (the Rust core's spi::roles)."""
    base, base_fit, added, select = g.role_base
    for n in nodes:
        view = getattr(n.layers.get("bits"), "view", None)
        kept = min((same_time(cap.channel(d), view.channel(d), int(cap.n_samples)) for d in added
                    if view is not None), default=1.0)
        own = _fit(n.metrics)
        fit = 0.0 if own is None else min(1.0, own / base_fit) if base_fit else own
        # (the select's framing as this reading counts it, the lines found no longer left out)
        whole = 1.0
        if select is None and getattr(n, "counted", None) and g.role_of.total > 0:
            whole = _as_whole(g.role_of, n.counted[2]) / g.role_of.total
        n.total = n.layer_score = base * whole * kept * fit
        n.metrics["data_kept"] = kept
        n.metrics["roles_found"] = sorted([*added, *([select] if select else [])])
        n.role_added = tuple(added)


ROLE_FLOOR = 0.3          # readings scoring over this (a claim's cost) have their lines' roles looked for


def role_view(cap, t, bounds, line: str) -> np.ndarray:
    """A line in a data line's view at a reading's pace: its runs under ROLE_DATA of the period out, shortest first
    (t: the reading's sampling edges, bounds: its frames, [a, b) of t). The Rust core's spi::role_view."""
    t = np.asarray(t, np.int64)
    b = np.asarray(bounds, np.int64).reshape(-1, 2)
    b = b[b[:, 1] - b[:, 0] >= 2]
    diffs = np.concatenate([np.diff(t[x:y]) for x, y in b]) if len(b) else np.zeros(0, np.int64)
    raw = np.asarray(cap.channel(line).edges, np.int64)
    if not len(diffs):
        return raw
    return K.shortest_first(raw, max(2, _half_up(ROLE_DATA * float(np.median(diffs)))))


def role_past(cap, t, bounds, e) -> float:
    """How far a line's changes `e` keep to a reading's frames past chance: the share of them between a frame's first
    and last sampling edges over the frames' share of the capture's time (chance), in a change's standard deviations
    at chance ((share - chance) / sqrt(chance (1 - chance)), 0 at chance or under): frames over most of the capture
    hold a line's changes by chance, few frames over a little of it do not. t: the reading's sampling edges, bounds:
    its frames ([a, b) of t). The Rust core's spi::role_past."""
    t = np.asarray(t, np.int64)
    b = np.asarray(bounds, np.int64).reshape(-1, 2)
    b = b[b[:, 1] - b[:, 0] >= 2]
    if not len(b):
        return 0.0
    lo, hi = t[b[:, 0]], t[b[:, 1] - 1]
    span = np.maximum(np.minimum(hi, cap.n_samples) - np.maximum(lo, 0), 0)
    chance = min(1.0, float(span.sum()) / max(1, int(cap.n_samples)))
    e = np.asarray(e, np.int64)
    if not len(e) or chance <= 0.0 or chance >= 1.0:
        return 0.0
    j = np.searchsorted(lo, e, side="right") - 1
    share = int(np.count_nonzero((j >= 0) & (e <= hi[np.maximum(j, 0)]))) / len(e)
    return max(0.0, (share - chance) / math.sqrt(chance * (1.0 - chance)))


def _role_owned(roots: list, cap) -> list:
    """No SPI reading (scoring past a claim's cost) with a data line its frames found (_spi_role_scores) that another
    clock's reading (scoring past a claim's cost) has as its data, is data of by the same test (spi_roles: in its
    frames past chance, between its sampling edges) and keeps to its frames further past chance (role_past, the
    line's changes in the view the role step read it in, for both): two buses at one pace whose transfers overlap in
    part, the role step found each one's data lines changing between the other's sampling edges, as data changes,
    and read them as its too (mixed-baudhop-10, rust plan notes §76). (A line under a fast free clock's crosstalk is
    that clock's "data" in one frame over most of the capture: spimulti-132 + xtalk:0.3:01's MOSI under a 12 MHz
    clock.) The Rust core's spi `owned`."""
    def frames(n):
        fr = n.layers.get("frames") if isinstance(getattr(n, "layers", None), dict) else None
        return (fr.source.t, fr.bounds) if fr is not None else None

    spi = [n for n in roots if n.analyzer == "spi" and n.total > ROLE_FLOOR and frames(n) is not None]
    memo: dict = {}

    def data_of(q, d) -> bool:
        if (id(q), d) not in memo:
            rest = tuple(x.name for x in cap.channels if x.name != d)
            memo[(id(q), d)] = d in spi_roles(cap, *frames(q), rest, True)[0]
        return memo[(id(q), d)]

    out = []
    for n in roots:
        added = getattr(n, "role_added", ()) if n.analyzer == "spi" else ()
        clk, own = n.roles.get("clk"), frames(n)
        if own is not None and added and n.total > ROLE_FLOOR:
            lost = False
            for d in added:
                e = role_view(cap, *own, d)
                mine = role_past(cap, *own, e)
                if any(q.roles.get("clk") != clk and d in _data_of(q)
                       and role_past(cap, *frames(q), e) > mine
                       and data_of(q, d) for q in spi):
                    lost = True
                    break
            if lost:
                continue
        out.append(n)
    return out


def _data_of(n) -> tuple:
    return tuple(v for k, v in n.roles.items() if k.startswith("data") or k in ("mosi", "miso", "dc"))


def _role_best(roots: list) -> list:
    """Of the SPI readings of lines their frames found (_spi_role_scores), only the best of each set of roles, and only
    where it reads them better than every other reading of those roles: one more reading of the same lines, as sure as
    another view's on the other edge, is no rival of its own (the Rust core keeps the best reading of each set of
    roles)."""
    best: dict = {}
    for n in roots:
        if n.analyzer == "spi" and "roles_found" not in n.metrics:
            k = tuple(sorted(n.roles.items()))
            best[k] = max(best.get(k, 0.0), n.total)
    out, seen = [], {}
    for n in roots:
        if n.analyzer == "spi" and "roles_found" in n.metrics:
            k = tuple(sorted(n.roles.items()))
            if n.total <= best.get(k, 0.0) or (k in seen and seen[k].total >= n.total):
                continue
            if k in seen:
                out.remove(seen[k])
            seen[k] = n
        out.append(n)
    return out


def i2c_settled_view(cap, g, memo: dict):
    """I2C's lines with each change's bounces within I2C_SETTLE ticks of its first change taken as one
    (kernels.settled), where the clock around is slow enough (I2C_SETTLE_PERIODS times the window a period: its half
    longer than the window; _slow_at) and SCL's half overall is longer than the window: a fast bus whose bounces ring
    on near its next change, which no width tells from its own runs, and which pairing a bounce with the edge before
    (a width view) moves by the bounce (2026-12-02, bench/notes/2026-11-24-rust-plan.ja.md §63: generated I2C at 400
    kHz taken at 8-10 MS/s with bounces, read by none of the views before; the Rust core's i2c::settled_view). None
    where it changes nothing."""
    ch = cap.channel(g.clock)
    raw = np.asarray(ch.edges, np.int64)
    if len(raw) < 17 or V._half(raw) <= I2C_SETTLE:
        return None
    if ("noise", g.clock) not in memo:
        memo[("noise", g.clock)] = V.noise_runs(ch.edges, BOUNCE_TICKS)
        memo[("broken", g.clock)] = V.broken_runs(ch.edges, BOUNCE_TICKS)
    ce = V.spikes_out(raw, I2C_SETTLE)
    rises = ce[K.edge_levels(ce, ch.initial) == 1]
    raw_rises = raw[K.edge_levels(raw, ch.initial) == 1]
    pins = {g.clock, *g.data}
    changed = False
    chans = []
    for x in cap.channels:
        if x.name not in pins:
            chans.append(x)
            continue
        e = np.asarray(x.edges, np.int64)
        allow = _slow_at(e, I2C_SETTLE, rises, raw_rises, raw, memo[("noise", g.clock)], memo[("broken", g.clock)],
                         periods=I2C_SETTLE_PERIODS)
        m = K.settled(e, I2C_SETTLE, allow)
        changed |= len(m) != len(e) or not np.array_equal(m, e)
        chans.append(replace(x, edges=m))
    return Capture(cap.rate, cap.n_samples, chans) if changed else None


BYTE_REST = 1.4           # from one byte's last clock to the next's first, this many clocks at least where every byte
BYTES_REST = 8            # ... has a rest, so many at least (the Rust core's spi::BYTE_REST, in half periods)
I2C_TOGETHER = 2          # SDA's changes in the very sample SCL changes, this many or more: a view for them
I2C_TOGETHER_REST = 3.0   # an SCL high this many times the runs beside it is a rest: a STOP or a START there


def i2c_together_view(cap, g):
    """I2C's lines with SDA's changes in the very sample SCL rises put a sample earlier: a capture of a few samples a
    clock shows SDA set up under a sample before the rise as moving with it, and read in the other order each is a
    START or a STOP that is not there. Not a rise of SDA the clock then rests high after: a STOP. And a fall of SDA
    with the fall of SCL that ends such a rest is the START before it. None where fewer than I2C_TOGETHER are. (The
    Rust core's i2c::together_view.)"""
    c, d = cap.channel(g.clock), cap.channel(g.data[0])
    ce, de = np.asarray(c.edges, np.int64), np.asarray(d.edges, np.int64)
    if c.step != 1 or d.step != 1 or len(ce) < 2 or not len(de):
        return None
    i = np.searchsorted(ce, de)
    same = (i < len(ce)) & (ce[np.minimum(i, len(ce) - 1)] == de)
    rises = i % 2 == (1 if c.initial == 1 else 0)
    up = K.edge_levels(de, d.initial) == 1
    # run[k]: from the change before change k to it (the capture's start counts as a rest, its end too)
    end = np.iinfo(np.int64).max
    run = np.concatenate(([end], np.diff(ce), [end] * 3))

    def rests(high, a, b):
        return run[high] > I2C_TOGETHER_REST * np.minimum(run[a], run[b])

    k = np.minimum(i, len(ce) - 1)
    stop = up & rests(k + 1, k, np.maximum(k - 1, 0))       # the high after it, beside the low and the high before
    start = ~up & rests(k, k + 1, k + 2)                    # the high before it, beside the low and the high after
    apart = np.concatenate(([True], np.diff(de) > 1))
    move = same & apart & np.where(rises, ~stop, start)
    if np.count_nonzero(move) < I2C_TOGETHER:
        return None
    return replace(cap, channels=[replace(x, edges=de - move) if x.name == d.name else x for x in cap.channels])


def cut_stubs(length, level, idle) -> int:
    """The pulses away from `idle` right before a pause (ten times the shorter runs or more) that are too short to be
    a bit, four fifths of the shortest of the other runs at most: one tick more than the longest of them (0: none)."""
    length, level = np.asarray(length, np.int64), np.asarray(level)
    inner = np.sort(length[1:-1])
    pause = 10 * int(inner[len(inner) // 4])
    last = np.zeros(len(length), bool)
    last[1:-1] = (level[1:-1] != idle) & (length[2:] >= pause)
    others = length[1:-1][~last[1:-1]]
    if not last.any() or not len(others):
        return 0
    stubs = length[last & (5 * length < 4 * int(others.min()))]
    return int(stubs.max()) + 1 if len(stubs) else 0


ASYNC_LEAST = 0.2           # a line with this much of an async line's is read as one, however like a clock it looks too


def _maybe_async(cap, sv, pin) -> bool:
    """A line with an async line's runs that the survey took for something else: a few characters like a clock's
    beat ("EVU"), or a bit time taken from its bounces (pulses under BOUNCE_TICKS) - looked at again without them."""
    from .features import channel_features
    f, ch = sv.features[pin], cap.channel(pin)
    if f.scores.get("async", 0.0) >= ASYNC_LEAST:
        return True
    kb = BOUNCE_TICKS * ch.step
    if not f.units or f.units[0].samples >= kb:
        return False
    e = V.spikes_out(ch.edges, kb)
    if len(e) < 16 or np.quantile(np.diff(np.asarray(e, np.int64)), 0.1) < 2 * kb:
        return False
    return channel_features(cap, replace(ch, edges=e)).scores.get("async", 0.0) >= ASYNC_LEAST


def single_views(cap, sv, pin):
    """An async pin as is, plus a sibling with single-sample spikes removed when
    such spikes are rare and the bit time is long enough to keep real bits."""
    yield cap, 0
    ch = cap.channel(pin)
    _, length, _ = ch.runs(cap.n_samples)
    inner = length[1:-1]
    f = sv.features[pin]
    ks = set()
    if f.units and len(inner) >= 16 and f.units[0].samples >= 4 * ch.step:
        unit = f.units[0].samples
        spikes = inner <= ch.step
        if 0 < spikes.mean() < 0.1:
            ks.add(int(max(2 * ch.step, min(0.3 * unit, 3 * ch.step))))
    # bounces at the edges (pulses back of a tick to three): with many of them the bit time estimated from the line
    # is a bounce's, so the view is made on its own: the pulses under 4 ticks taken out, where the line left keeps
    # its runs (the shortest tenth) twice that long or more
    kb = BOUNCE_TICKS * ch.step
    bounced = None
    if len(inner) >= 16 and kb not in ks and np.any(inner < kb):
        paired = V.bounces_paired(inner, kb)

        def merged(w, least):
            """Changes within `w` of each other are one, at the first: where the line left keeps runs of `least` or
            more, and is no clock with bounces (its cleaned edges read as 0x55 characters; UARTs keep 0.64 at most)."""
            d = V.bounces_merged(ch.edges, w)
            dl = np.diff(np.asarray(d, np.int64))
            steady = float(np.mean(np.abs(dl / np.median(dl) - 1) <= 0.15)) if len(dl) else 1.0
            return d if len(dl) >= 16 and np.quantile(dl, 0.1) >= least and steady < 0.7 else None

        e = V.spikes_out(ch.edges, kb)
        left = np.diff(np.asarray(e, np.int64))
        if len(left) >= 16 and np.quantile(left, 0.1) >= 2 * kb:
            ks = {kb}           # it takes out the spikes too (one view, not two: a long capture reads each)
            # bounces come as two short runs side by side (a gap after the edge, the pulse back), a spike as one
            # amid long runs: pairing a bounce with the edge before it moves the edge by the bounce, so bounces are
            # merged at their first change instead (where the line crossed); spikes stay paired off
            if paired:
                # (bits of two bounces or three: merged no wider than a bounce, nor than the half of a bit a spike cuts)
                bounced = merged(V.BOUNCE_MERGE_WIDE * ch.step, 3 * kb)
                if bounced is None:
                    bounced = merged(kb - ch.step, 2 * kb)
        elif paired and (bounced := merged(kb - ch.step, 2 * kb)) is not None:
            # (taking the pulses out moves such a bit's edges by half of it; merged, they stay where they were)
            ks = {kb}
    # the stub a driver let go too soon leaves of its last character, before each pause (RS-485's DE)
    if len(inner) >= 16 and (k := cut_stubs(length, ch.runs(cap.n_samples)[2], f.idle_level)) > 4 * ch.step:
        ks.add(k)
    for k in sorted(ks):
        edges = bounced if bounced is not None and k == kb else V.spikes_out(ch.edges, k)
        chans = [replace(x, edges=edges) if x.name == pin else x for x in cap.channels]
        yield Capture(cap.rate, cap.n_samples, chans), k


PROTOCOL_TABLES: list = []    # directories of protocol tables this engine reads besides decl/ (engine-internal: tests)


def _external_plugins() -> list:
    """Declarative protocols from directories of protocol tables given to this engine (PROTOCOL_TABLES: an engine-
    internal hook, no extension point - docs/protocols.md §5); a name of WireSkein's own is refused."""
    from .declarative import load_dir
    out = []
    own = {p.name for p in PLUGINS} | {"ps2"}
    for d in PROTOCOL_TABLES:
        for p in load_dir(d):
            if p.name in own:
                raise ValueError(f"{d / (p.name + '.toml')}: {p.name!r} is a protocol of WireSkein's own")
            out.append(p)
    return out


def value(n: Node) -> float:
    return len(n.roles) * (n.total - CLAIM_COST)


def twin_lines(cap) -> set:
    """Pairs of lines changing together (as many changes, 95 % of them within 2 samples of the other's: a JTAG
    adapter's TCK and the RTCK it returns), as frozensets: a reading on one is the reading on the other."""
    chans = [c for c in cap.channels if len(c.edges) >= 32]
    out = set()
    for i, a in enumerate(chans):
        ea = np.asarray(a.edges, np.int64)
        for b in chans[i + 1:]:
            eb = np.asarray(b.edges, np.int64)
            # (and the same level: a differential pair - USB's D+ and D-, opposite - changes together too, and
            # which line is which is a reading of its own)
            if a.initial != b.initial or abs(len(ea) - len(eb)) > TWIN_COUNT * max(len(ea), len(eb)):
                continue
            j = np.clip(np.searchsorted(eb, ea), 1, len(eb) - 1)
            d = np.minimum(np.abs(eb[j] - ea), np.abs(eb[j - 1] - ea))
            if float(np.mean(d <= TWIN_TICKS)) >= TWIN_SHARE:
                out.add(frozenset((a.name, b.name)))
    return out


TWIN_COUNT, TWIN_TICKS, TWIN_SHARE = 0.05, 2, 0.95


def equivalent(a: Node, b: Node, twins: set | None = None) -> bool:
    if a.analyzer != b.analyzer:
        return False
    if a.roles != b.roles:
        # (the same roles but for a line and its twin: no other reading - a JTAG read with TCK or with RTCK)
        if not twins or a.roles.keys() != b.roles.keys() or not all(
                a.roles[k] == b.roles[k] or frozenset((a.roles[k], b.roles[k])) in twins for k in a.roles):
            return False
    if a.analyzer == "uart":
        return a.params["idle"] == b.params["idle"] and abs(a.params["baud"] / b.params["baud"] - 1) <= 0.03
    if a.analyzer in ("spi", "i2c", "sync_unknown", "rvswd"):
        return a.params.get("sample_edge") == b.params.get("sample_edge") or _same_bits(a, b)
    return True


def _same_bits(a: Node, b: Node) -> bool:
    """Two SPI readings of the same lines on the clock's two edges, the same bits read on both: one reading, not two
    rivals (data that changes away from both edges of a clock high for a small part of its period)."""
    if a.analyzer != "spi" or a.roles != b.roles:
        return False
    x, y = a.layers.get("bits"), b.layers.get("bits")
    return x is not None and y is not None and x.data == y.data and np.array_equal(x.bits, y.bits)


@dataclass
class StagedResult:
    roots: list[Node]
    explanations: list
    claims: list[Claim]
    seconds: dict
    features: dict
    taxonomy: object
    runs: int = 0


SCAN_COVER = 0.95         # a declared protocol's frames explaining this share of the bits ...
SCAN_EVIDENCE = 32        # ... and these bits of fixed fields checked: the SPI reading of the same bits is no rival
SCAN_BELOW = 0.1          # ... where it scores no more than this over the declared one (fewer frames, less evidence)
UNKNOWN_FIT = 0.9         # a known word reading's length fit and check rate this high: its frames are no unknown's
UNKNOWN_KNOWN_MIN = 0.5   # ... scoring this at least
UNKNOWN_EVIDENCE = 16     # ... and against the unknown reading (frames of one length, nothing checked) these
SYNC_PROTOCOLS = {"i2c", "spi", "rvswd", "swd", "mdio", "i2s", "jtag", "sync_unknown", "ps2", "sdmmc", "hx711",
                  "microwire", "caliper", "sht1x", "hd44780", "lcd8080", "parallel"}
ASYNC_PROTOCOLS = {"uart", "lin", "dmx512", "can", "usb", "wiegand", "joybus"}
# the readers of a line's own timing whose readings are checked, and the readers of any lines' bits (the Rust core's
# lib.rs `own` and GENERIC): a reading of the first this sure (SPECIFIC) leaves the second off its lines
OWN_TIMING = {"cec", "dali", "dcc", "j1850", "sent", "spdif", "swim", "usb_pd", "wiegand", "onewire", "ir_nec", "dht",
              "rvswd", "swio", "can", "hx711", "microwire", "dshot", "ook", "hd44780", "lcd8080",
              "parallel", "caliper", "sht1x", "joybus", "hub75", "ssi", "i3c"}
GENERIC_READERS = {"uart", "i2c", "spi"}
OWN_TIMING_SURE = 0.6
PULSE_PROTOCOLS = {"swio", "rgb_led", "onewire", "ir_nec", "dht", "swim", "cec", "usb_pd", "spdif", "dali", "dcc", "sent", "j1850",
                   "dshot", "ook"}
# (an SPI's data lines by direction, or by number as a claim whose direction was not told names them)
SYNC_ROLES = {"i2c": {"scl": "clock", "sda": "data"},
              "spi": {"clk": "clock", "mosi": "data", "miso": "data", "dc": "data", "cs": "select",
                      **{f"data{k}": "data" for k in range(8)}},
              "rvswd": {"clk": "clock", "dio": "data"}}


SHARED_COVER = 0.95    # the targets' selections together hold this share of the clock's bursts or more
SHARED_SNUG = 0.5       # a captured select's windows holding a burst snugly, this share or more, for the rest to be a target
SHARED_FREE = 2        # transfers outside every captured select: a target of its own, read without its CS
SHARED_MAX = 8         # select lines on one clock tried in sets for one bus of targets (2^n sets)


WAKE_CLOCKS = 74        # an SD card's before its first command


def _woken_bursts(cap, clk: str, data, bursts, at: int) -> int:
    """How many of the clock's bursts wake an SD card (74 clocks or more before the first select, at `at`, the data at
    rest, high)."""
    n = 0
    while n < len(bursts) and bursts[n, 1] < at:
        n += 1
    if not n:
        return 0
    a, b = int(bursts[0, 0]), int(bursts[n - 1, 1])
    if changes_in(cap.channel(clk), a, b) + 1 < 2 * WAKE_CLOCKS:
        return 0
    # (the data is put to rest as the clock begins: looked at from the clock's second change on)
    ce = np.asarray(cap.channel(clk).edges, np.int64)
    a = int(ce[np.searchsorted(ce, a) + 1])
    for c in map(cap.channel, data):
        if changes_in(c, a, b) or (int(c.initial) + changes_in(c, 0, a - 1)) % 2 == 0:
            return 0
    return n


def changes_in(c, a: int, b: int) -> int:
    """A line's changes from tick a to tick b, both counted."""
    e = np.asarray(c.edges, np.int64)
    return int(np.searchsorted(e, b, side="right") - np.searchsorted(e, a))


def shared_buses(roots: list[Node], sv, cap=None) -> list[Node]:
    """One clocked bus with a target on each select line (SPI with a CS per device: CLK and the data lines shared).
    Each select's own reading counts the other targets' transfers, which fall in its idle level, against it
    (select_boundary); together, selections that never overlap and hold the clock's bursts between them are the
    bus. A hypothesis of the whole (roles: the shared lines and every select) enters the packing; its targets'
    claims come out of it (`members`: (node, score with the others' transfers not counted against it))."""
    by: dict[tuple, dict[str, Node]] = {}
    nocs: dict[tuple, Node] = {}        # the lines read without a select: a target whose CS is not captured
    for n in roots:
        if n.analyzer != "spi" or n.output is None or "frames" not in getattr(n, "layers", {}):
            continue
        data = tuple(sorted(v for k, v in n.roles.items() if k.startswith("data")))
        if "cs" not in n.roles:
            k0 = (n.roles["clk"], data)
            if k0 not in nocs or n.total > nocs[k0].total:
                nocs[k0] = n
            continue
        key = (n.roles["clk"], data)
        cs = n.roles["cs"]
        if cs not in by.setdefault(key, {}) or n.total > by[key][cs].total:
            by[key][cs] = n
    out = []
    for (clk, data), per in by.items():
        # (one whose transfers a latch tells apart has no select: no target of a select's bus)
        free = nocs.get((clk, data))
        free = None if free is not None and free.metrics.get("latched") else free
        if len(per) < (1 if free is not None else 2) or clk not in sv.clocks:
            continue
        ci = sv.clocks[clk]
        real = ci.bits >= 2
        mid = ((ci.bursts[real, 0] + ci.bursts[real, 1]) // 2) if real.any() else np.zeros(0, np.int64)
        # (the bursts as the clock's gated view has them too (its changes closer than a quarter period one: survey's
        # gated_view, the Rust core's spi::shared the same): a burst made of pulses only - crosstalk coupled into the
        # clock outside every transfer - is no transfer of anyone, and outside every select it made a target read
        # without its select out of nothing, spimulti-717 + xtalk:0.3 and -137 + xtalk:0.3:01, rust plan notes §94; the
        # other bursts stay as the survey has them: the gated view's bursts in their place joined an I2S's SCK, cut by
        # spikes, into a few that two lines' windows held between them, a bus of no one beside the I2S, divclk-86 +
        # spike:0.02)
        vc = sv.gated.get(clk, (None, ci))[1]
        if len(mid) and vc is not ci:
            gb = vc.bursts[vc.bits >= 2].astype(np.int64)
            rb = ci.bursts[real].astype(np.int64)
            k = np.searchsorted(gb[:, 0], rb[:, 1], side="right") - 1
            kk = np.maximum(k, 0)
            keep = (k >= 0) & (gb[kk, 1] >= rb[:, 0]) if len(gb) else np.zeros(len(rb), bool)
            real = real.copy()
            real[np.flatnonzero(real)[~keep]] = False
            mid = mid[keep]
        if not len(mid):
            continue

        def spans(n):
            fr = n.layers["frames"]
            t = np.asarray(fr.source.t, np.int64)
            b = np.asarray(fr.bounds, np.int64).reshape(-1, 2)
            b = b[b[:, 1] > b[:, 0]]
            return np.stack([t[b[:, 0]], t[b[:, 1] - 1]], 1) if len(b) else np.zeros((0, 2), np.int64)

        def adjusted(n):
            sb = n.metrics.get("select_boundary")
            return float(min(0.99, n.total / sb)) if sb else float(n.total)
        cands = [(n, spans(n), adjusted(n)) for n in sorted(per.values(), key=lambda n: -adjusted(n))]
        # (a target is a reading: a select whose reading scores nothing, the others' transfers not counted, is none -
        # with the sets taken in turn, a busy line's no reading made a bus of one select and the lines read without
        # one: spixtalk-54, rust plan notes §83)
        cands = [x for x in cands if len(x[1]) and x[2] > 0][:SHARED_MAX]

        # (an SD card's waking clocks, before any select: nobody's transfers)
        starts = [int(sp[:, 0].min()) for sp in map(spans, per.values()) if len(sp)]
        if starts and cap is not None:
            mid = mid[_woken_bursts(cap, clk, data, ci.bursts[real].astype(np.int64), min(starts)):]
            if not len(mid):
                continue

        def holds(sp):
            sp = sp[np.argsort(sp[:, 0])]
            k = np.searchsorted(sp[:, 0], mid, side="right") - 1
            return (k >= 0) & (mid <= sp[np.maximum(k, 0), 1])

        def apart(a, b):
            return not any(((a[:, 0] <= e) & (a[:, 1] >= s)).any() for s, e in b)

        # (a frame inside one burst of the clock, a period or more from both its ends, is a pulse on the select - a
        # neighbour's edge coupled in - no selection: it overlapped the frames of the target the burst is and kept that
        # target out of the bus, its transfers read without a select: spimulti-519 + xtalk:0.3:01, holdout 1125's
        # shape, rust plan notes §89; the Rust core's spi::shared the same on its windows)
        bb = ci.bursts[real].astype(np.int64)
        per = max(1, int(round(ci.period)))

        def no_pulses(sp):
            if not len(sp) or not len(bb):
                return sp
            k = np.searchsorted(bb[:, 0], sp[:, 0], side="right") - 1
            kk = np.maximum(k, 0)
            pulse = (k >= 0) & (bb[kk, 0] + per < sp[:, 0]) & (sp[:, 1] + per < bb[kk, 1])
            return sp[~pulse]

        def tight(n):
            return _tight_windows(cap.channel(n.roles["cs"]), sv.features[n.roles["cs"]].idle_level, sv,
                                  cap.n_samples) >= SHARED_SNUG

        def ranked(cands):
            """Every set of targets whose selections never overlap, as a reading of the bus: the one holding the most
            bursts first, then scoring best (a decoy select-like line taken first would keep the real ones out):
            [((bursts held, score), the set)], best first (the first set of a key as found)."""
            held_by = [holds(sp) for _, sp, _ in cands]
            sets: list = []

            def dfs(i, chosen, held):
                if i == len(cands):
                    if len(chosen) >= (1 if free is not None else 2):
                        sets.append(((int(held.sum()), sum(cands[j][2] for j in chosen)), tuple(chosen)))
                    return
                dfs(i + 1, chosen, held)
                if all(apart(no_pulses(cands[j][1]), no_pulses(cands[i][1])) for j in chosen):
                    dfs(i + 1, chosen + [i], held | held_by[i])
            dfs(0, [], np.zeros(len(mid), bool))
            # (stable: of equal keys the one found first, as the one best set kept before)
            order = sorted(range(len(sets)), key=lambda i: (-sets[i][0][0], -sets[i][0][1], i))
            return [sets[i] for i in order], held_by

        def bus_of(cands, best, held_by, retry):
            """The bus a set makes, or None: its selects together holding SHARED_COVER of the bursts, two targets or
            more with the one read without its select: (chosen, cover) | None, or "retry" where only the snug
            selects should be tried again."""
            cover = best[0][0] / len(mid)
            # (each captured select snug round its bursts, as a CS is: a line toggling on its own - a decoy, a tied
            # or slow line - frames some bursts by chance, and the rest read without it was a second target of no one)
            snug = cap is not None and all(tight(cands[j][0]) for j in best[1])
            if cover < SHARED_COVER and free is not None and cap is not None and not snug and retry:
                # (the sets again of the snug selects only: a decoy line whose wide windows held more bursts than the
                # real select was chosen in its place, and the bus, its select not snug, was none - the lines read
                # without a select kept the captured target's transfers too: spi-shapes' uncaptured)
                return "retry"
            chosen = [(cands[j][0], cands[j][2]) for j in best[1]]
            if cover < SHARED_COVER and free is not None and snug:
                # the bursts no captured select holds, read by the lines without one: a target whose CS is not on the
                # probe (two or more of its transfers, all of them framed by that reading)
                held = np.zeros(len(mid), bool)
                for j in best[1]:
                    held |= held_by[j]
                rest = ~held & holds(spans(free)) if len(spans(free)) else np.zeros(len(mid), bool)
                # (the bursts left are no target's of its own where a captured select outside the set holds every
                # one of them snugly, as a CS does (`_tight_windows`): they are that select's transfers - the Rust
                # core's spi::shared the same, rust plan notes §94: odslow nack-73's I2C SDA as the set's select)
                theirs = any(j not in best[1] and tight(cands[j][0]) and held_by[j][rest].all()
                             for j in range(len(cands)))
                if int(rest.sum()) >= SHARED_FREE and (held | rest).mean() >= SHARED_COVER and not theirs:
                    # (its claim the transfers outside the captured selections only: the others are their targets')
                    taken = np.concatenate([cands[j][1] for j in best[1]])
                    chosen.append((_outside(free, taken), float(free.total)))
                    cover = float((held | rest).mean())
            if cover < SHARED_COVER or len(chosen) < 2:
                return None
            return chosen, cover

        # the sets in turn, best first, the first that makes a bus taken: a set that does not - a line whose wide
        # windows hold every burst, alone - leaves the next one its place (rust plan notes §83: spimultimix-1022's
        # targets of one and two windows)
        got = None
        sets, held_by = ranked(cands)
        for best in sets:
            got = bus_of(cands, best, held_by, True)
            if got == "retry":
                snug_c = [x for x in cands if tight(x[0])]
                got = None
                sets2, held2 = ranked(snug_c)
                for b2 in sets2:
                    got = bus_of(snug_c, b2, held2, False)
                    if got is not None:
                        break
                break
            if got is not None:
                break
        if got is None:
            continue
        chosen, cover = got
        w = np.array([max(1, n.metrics.get("frames", 1)) for n, _ in chosen], float)
        total = float(np.dot(w, [a for _, a in chosen]) / w.sum()) * cover
        sel = [n for n, _ in chosen if "cs" in n.roles]
        roles = {"clk": clk, **{f"data{i}": d for i, d in enumerate(data)},
                 **{("cs" if i == 0 else f"cs{i}"): n.roles["cs"] for i, n in enumerate(sel)}}
        bus = Node("spi", {"bus": f"spi:{clk}"}, roles, None, {"targets": len(chosen), "cover": cover},
                   layer_score=total, total=total)
        bus.members = chosen
        out.append(bus)
    return out


PART_SCALE = 5.0       # a left-out line's changes in a reading's windows counted as 1 - exp(-n / PART_SCALE)
PART_KEEPS = 0.5       # ... and its keeping to the clock as data, at full weight from this


def _spans(n: Node) -> np.ndarray:
    """A reading's transfers' spans (first to last sampling edge of each frame)."""
    fr = n.layers["frames"]
    t = np.asarray(fr.source.t, np.int64)
    b = np.asarray(fr.bounds, np.int64).reshape(-1, 2)
    b = b[b[:, 1] > b[:, 0]]
    return np.stack([t[b[:, 0]], t[b[:, 1] - 1]], 1) if len(b) else np.zeros((0, 2), np.int64)


def _left_out(n: Node, line: str, sv, cap) -> float:
    """How surely a line a reading does not read is its bus's (the Rust core's spi `unexplained`): its changes, its
    runs shorter than a clock period out, gathering in the reading's transfers (each a period wider at both ends) past
    chance - their share of the capture - weighed by how many fall inside and by how the line keeps to the clock."""
    from .kernels import deglitch
    clk = n.roles["clk"]
    period = max(2, int(round(sv.clocks[clk].period)))
    sp = _spans(n)
    if not len(sp):
        return 0.0
    w = np.stack([sp[:, 0] - period, sp[:, 1] + period], 1)
    total = int(np.clip(w[:, 1], 0, cap.n_samples).sum() - np.clip(w[:, 0], 0, cap.n_samples).sum())
    chance = total / max(1, cap.n_samples)
    if chance >= 1.0:
        return 0.0
    e = deglitch(np.asarray(cap.channel(line).edges, np.int64), period)
    if not len(e):
        return 0.0
    k = int(_inside(e, w).sum())
    lift = max(0.0, (k / len(e) - chance) / (1.0 - chance))
    pair = sv.pairs.get((clk, line))
    keeps = pair.data_score if pair is not None else 0.0
    return lift * (1.0 - math.exp(-k / PART_SCALE)) * min(1.0, keeps / PART_KEEPS)


def _whole_readings(roots: list[Node], sv, cap) -> list[Node]:
    """The readings without those that are another reading with a line less: an SPI reading whose transfers gather a
    line it does not read past chance, keeping to its clock (`_left_out`, past a claim's cost), where a reading of the
    same clock and select reads that line too, as surely, is that reading of a part of the bus. Left in, it frees the
    line for a protocol on another clock that finds its frames there by chance - a PWM's line as MDC, a free clock's
    as SWCLK - and the pair of them tied the whole bus (rust plan notes §89: spimulti-653; the Rust core's
    spi::whole_readings). Where no reading reads the line, the reading of a part stays."""
    if cap is None:
        return roots
    spi = [n for n in roots if n.analyzer == "spi" and n.output is not None and "frames" in getattr(n, "layers", {})
           and n.roles.get("clk") in sv.clocks]

    def data(n):
        return {v for k, v in n.roles.items() if k.startswith("data")}

    def key(n):
        return tuple(sorted(n.roles.items()))
    # (each set of lines once, its best reading: a set of lines is a part or not, all its readings with it - the Rust
    # core keeps one reading of a set of lines; a part's other readings, kept, made a bus of the part's lines
    # elsewhere, spimulti-870 + xtalk:0.3:01)
    best: dict = {}
    for n in spi:
        if key(n) not in best or n.total > best[key(n)].total:
            best[key(n)] = n
    gone = set()
    for k, s in best.items():
        ds = data(s)
        extra = {x for t in best.values() if t is not s and t.roles["clk"] == s.roles["clk"]
                 and t.roles.get("cs") == s.roles.get("cs") and t.total >= s.total and data(t) > ds
                 for x in data(t) - ds}
        if any(s.total * _left_out(s, x, sv, cap) > CLAIM_COST for x in sorted(extra)):
            gone.add(k)
    ids = {id(n) for n in spi}
    return [n for n in roots if not (id(n) in ids and key(n) in gone)]


def _outside(free: Node, taken: np.ndarray) -> Node:
    """A reading without a select (a target whose CS is not captured) as its claim on a shared bus: its frames inside
    the captured targets' selections (`taken`: their spans) left out - those transfers are the other targets', read
    by their own claims. Its frame counts (frames, frames_whole, frames_fit: decode.read_fit) of the frames kept; the
    reading itself (bits, score) as it is."""
    import copy
    from .declarative import _lengths_ok
    fr, sb = free.layers["frames"], free.layers["bits"]
    b = np.asarray(fr.bounds, np.int64).reshape(-1, 2)
    t = np.asarray(sb.t, np.int64)
    real = b[:, 1] > b[:, 0]
    mid = np.zeros(len(b), np.int64)
    mid[real] = (t[b[real, 0]] + t[b[real, 1] - 1]) // 2
    gone = real.copy()
    gone[real] = _inside(mid[real], taken)
    if not gone.any():
        return free
    nb = b.copy()
    nb[gone, 1] = nb[gone, 0]                        # an empty frame: not exported, the frames' order kept
    fr2 = copy.copy(fr)
    fr2.bounds = nb
    out = copy.copy(free)
    out.layers = {**free.layers, "frames": fr2}
    m = dict(free.metrics)
    lens = np.diff(nb, axis=1).ravel()
    keep = lens > 0
    fits = _lengths_ok("8n", lens[keep])
    m["frames"] = int(keep.sum())
    cut = getattr(fr, "cut", None)
    if "frames_whole" in m and cut is not None and len(cut) == len(keep):
        whole = ~np.asarray(cut, bool)[keep]
        m["frames_whole"], m["frames_fit"] = int(whole.sum()), int(fits[whole].sum())
    elif "frames_fit" in m:
        m["frames_fit"] = int(fits.sum())
    out.metrics = m
    return out


def _inside(x: np.ndarray, spans: np.ndarray) -> np.ndarray:
    """Whether each of x lies inside one of spans ([s, e], any order)."""
    if not len(spans):
        return np.zeros(len(x), bool)
    sp = spans[np.argsort(spans[:, 0])]
    k = np.searchsorted(sp[:, 0], x, side="right") - 1
    return (k >= 0) & (x <= sp[np.maximum(k, 0), 1])


def _hinted(hints: dict | None):
    """Normalize hints: allowed protocols, per-pin protocol/role/baud, excluded pins."""
    h = hints or {}
    allowed = set(h.get("protocols") or [])
    pins = h.get("pins") or {}
    for info in pins.values():
        if info.get("protocol"):
            allowed.add(info["protocol"]) if h.get("protocols") else None
    return allowed, pins, set(h.get("exclude_pins") or [])


def _refused(hints: dict | None):
    """The readings the hints refuse ([(protocol, lines)]: `reject`'s, each with `lines` or a reading's `pins`) and
    the lines they name one bus ([lines]: `groups`)."""
    h = hints or {}
    rejects = []
    for r in h.get("reject") or []:
        pins = r.get("pins")
        lines = set(pins.values()) if isinstance(pins, dict) else set(r.get("lines") or [])
        if r.get("protocol") and lines:
            rejects.append((r["protocol"], lines))
    return rejects, [set(g) for g in h.get("groups") or [] if g]


def _hint_keeps(protocol: str, lines: set, rejects: list, groups: list) -> bool:
    """Whether a reading of `protocol` on `lines` keeps to the refusals and groups (`_refused`)."""
    if any(p == protocol and ls == lines for p, ls in rejects):
        return False
    return not any(g & lines and not lines <= g for g in groups)


def _settings(hints: dict | None) -> list:
    """The settings the hints give a protocol on some lines ([(protocol, {role: line}, {key: value})]): each named
    bus's `params`, and each pin hint's keys besides its protocol and role (`baud`, and a decode spec's params). They
    narrow the readings of that protocol on those lines (docs/analysis-format.md §4.1)."""
    h = hints or {}
    out = []
    for b in h.get("buses") or []:
        if b.get("protocol") and isinstance(b.get("pins"), dict) and b.get("params"):
            out.append((b["protocol"], dict(b["pins"]), dict(b["params"])))
    for line, i in (h.get("pins") or {}).items():
        rest = {k: v for k, v in i.items() if k not in ("protocol", "role")}
        if i.get("protocol") and rest:
            out.append((i["protocol"], {i.get("role") or "": line}, rest))
    return out


def _given(settings: list, protocol: str, lines) -> dict:
    """The settings of `protocol` on any of `lines`, merged (a bus's params, then its pins' keys)."""
    out: dict = {}
    for p, roles, params in settings:
        if p == protocol and set(roles.values()) & set(lines):
            out.update(params)
    return out


def spi_edge(params: dict) -> str | None:
    """The sampling edge a hint's SPI settings give: `sample_edge`, else `mode` (0-3), else `cpol` and `cpha`; the
    leading edge where CPHA is 0 (rise for mode 0 and 3, as decode's)."""
    e = params.get("sample_edge")
    if e in ("rise", "fall"):
        return e
    try:
        if params.get("mode") is not None:
            cpol, cpha = int(params["mode"]) >> 1 & 1, int(params["mode"]) & 1
        elif params.get("cpol") is not None and params.get("cpha") is not None:
            cpol, cpha = int(params["cpol"]), int(params["cpha"])
        else:
            return None
    except (TypeError, ValueError):
        return None
    return "rise" if cpol == cpha else "fall"


SPI_WORD_BITS = (2, 64)   # the bits of an SPI's word a hint may give


NINE_WINDOWS = 3          # a select's windows of nines of clocks, this many at least


def spi_given(params: dict) -> dict:
    """An SPI bus's settings as the reading takes them: `edge` (its mode's sampling edge: spi_edge), `cs_active` (the
    select's active level, 0 / 1), `word_bits` (the bits of a word, a whole number of SPI_WORD_BITS)."""
    out: dict = {}
    e = spi_edge(params)
    if e is not None:
        out["edge"] = e
    a = params.get("cs_active")
    if isinstance(a, (int, float)) and not isinstance(a, bool) and a in (0, 1):
        out["cs_active"] = int(a)
    w = params.get("word_bits")
    if (isinstance(w, (int, float)) and not isinstance(w, bool) and int(w) == w
            and SPI_WORD_BITS[0] <= w <= SPI_WORD_BITS[1]):
        out["word_bits"] = int(w)
    return out


def nine_bits(fr) -> bool:
    """Whether a select's windows hold the clock in nines: a display on three wires, each byte after a bit that tells a
    command from data (the Rust core's spi::nine_bits)."""
    cut = getattr(fr, "cut", None)
    lens = [int(b - a) for i, (a, b) in enumerate(fr.bounds) if b > a and not (cut is not None and cut[i])]
    nines = sum(k % 9 == 0 for k in lens)
    return len(lens) >= NINE_WINDOWS and nines >= 0.9 * len(lens) and any(k % 8 for k in lens)


def i2c_ten_bit(settings: list, roles: dict) -> bool:
    """An I2C reading the hints say addresses its targets with 10 bits (`addr_bits`: 10): its transactions read so
    (export.ten_bit)."""
    return _given(settings, "i2c", roles.values()).get("addr_bits") == 10


def uart_given(params: dict) -> dict:
    """A UART line's settings as the reading takes them: `idle` (0 / 1), `parity` (none / even / odd), `data_bits`
    with it the character's `lengths` (start, data, parity, one stop; both with and without a parity where none is
    given), `stop_bits` (more than one: a character's next one starts no sooner), `baud`."""
    out: dict = {}
    if params.get("idle") in (0, 1):
        out["idle"] = int(params["idle"])
    if params.get("parity") in ("none", "even", "odd"):
        out["parity"] = params["parity"]
    d = params.get("data_bits")
    if isinstance(d, (int, float)) and 5 <= d <= 9 and int(d) == d:
        out["data_bits"] = int(d)
        par = out.get("parity")
        out["lengths"] = [2 + int(d) + (par != "none")] if par else [2 + int(d), 3 + int(d)]
    s = params.get("stop_bits")
    if isinstance(s, (int, float)) and 1 <= s <= 2:
        out["stop_bits"] = float(s)
    if isinstance(params.get("baud"), (int, float)) and params["baud"] > 0:
        out["baud"] = float(params["baud"])
    return out


def can_bitrate(params: dict) -> float | None:
    """CAN's nominal bit rate a hint's settings give (`bitrate`): its lines read at it."""
    b = params.get("bitrate")
    return float(b) if isinstance(b, (int, float)) and b > 0 else None


SETTING_RATE_TOL = 0.03   # a reading's rate (a UART's baud, CAN's bitrate) this near the one given is that one


def setting_keeps(protocol: str, roles: dict, params: dict, settings: list) -> bool:
    """Whether a reading of `protocol` on `roles` with `params` keeps to the settings the hints give it: a UART's idle
    level, parity, data bits and baud; an SPI's sampling edge (its mode); CAN's bitrate. A setting narrows what is
    read: a reading of another mode, parity, ... is not one of the bus the hint names."""
    g = _given(settings, protocol, roles.values())
    if not g:
        return True
    near = lambda a, b: a is not None and b and abs(float(a) / float(b) - 1) <= SETTING_RATE_TOL
    if protocol == "uart":
        u = uart_given(g)
        if "idle" in u and params.get("idle") != u["idle"]:
            return False
        if "parity" in u and (params.get("parity") or "none") != u["parity"]:
            return False
        if "data_bits" in u and params.get("data_bits", (params.get("L") or 0) - 2) != u["data_bits"]:
            return False
        if "baud" in u and not near(params.get("baud"), u["baud"]):
            return False
    elif protocol == "spi":
        s = spi_given(g)
        if "edge" in s and params.get("sample_edge") != s["edge"]:
            return False
        # (a reading with no select has no active level to keep to)
        if "cs_active" in s and params.get("cs_active") not in (None, s["cs_active"]):
            return False
        if "word_bits" in s and params.get("word_bits", 8) != s["word_bits"]:
            return False
    elif protocol == "can":
        if isinstance(g.get("bitrate"), (int, float)) and not near(params.get("bitrate"), g["bitrate"]):
            return False
    return True


def lsb_first(settings: list, roles: dict) -> bool:
    """An SPI reading the hints say sends each word least significant bit first (`bit_order`: lsb): its words read so
    (the lines do not tell the order of random data)."""
    return _given(settings, "spi", roles.values()).get("bit_order") == "lsb"


def _hinted_groups(pin_hint: dict, sv, have: list, buses: list | None = None) -> list:
    """A bus whose clock and data pins are all named by the hints is tried even
    when the survey did not group it (a few clocks only: one byte, a transfer cut
    short). Nothing more is assumed; the plugins score it like any other group.
    buses: the hinted buses as given ({protocol, pins}), each tried as its own group: buses sharing lines (one SPI
    bus, a target on each CS) are not merged by pin (a pin's hint names one role only)."""
    from .taxonomy import Group
    keys = {(g.clock, g.data, g.select) for g in have if g.kind == "sync"}
    out = []
    given = [(b["protocol"], {p: {"protocol": b["protocol"], "role": r} for r, p in b["pins"].items()})
             for b in buses or [] if b.get("protocol") in SYNC_ROLES]
    if not given:
        given = [(proto, pin_hint) for proto in SYNC_ROLES]
    for proto, hint in given:
        roles = SYNC_ROLES[proto]
        by = {}
        for pn, i in hint.items():
            if i.get("protocol") == proto and i.get("role") in roles and pn in sv.active:
                by.setdefault(roles[i["role"]], []).append(pn)
        clk, data = by.get("clock", []), tuple(sorted(by.get("data", [])))
        if len(clk) != 1 or clk[0] not in sv.clocks or not data:
            continue
        sel = by.get("select", [None])[0]
        if (clk[0], data, sel) not in keys:
            keys.add((clk[0], data, sel))
            out.append(Group("sync", clock=clk[0], data=data, select=sel))
    return out


def analyze(cap: Capture, hints: dict | None = None) -> StagedResult:
    """hints (all optional): {"protocols": [...], "pins": {pin: {"protocol", "role", "baud"}},
    "buses": [{"protocol", "pins": {role: pin}}], "exclude_pins": [...], "devices": ["i2c/**", ...],
    "reject": [{"protocol", "lines": [...]}], "groups": [[...]]} restrict what is tried; nothing is decided by a hint alone,
    the plugins' checks still score every hypothesis."""
    t = {}
    allowed, pin_hint, excluded = _hinted(hints)
    settings = _settings(hints)
    if excluded:
        cap = Capture(cap.rate, cap.n_samples, [x for x in cap.channels if x.name not in excluded])
    # (a counter's upper bits, or all of them where nothing is beside them, no hint naming anything to be read: no bus
    # is looked for on them)
    if not (allowed or pin_hint or (hints or {}).get("buses") or (hints or {}).get("groups")):
        gone = halved.upper_bits(cap.channels)
        gone = [c.name for c in cap.channels] if halved.one_counter(cap.channels) else gone
        if gone:
            cap = Capture(cap.rate, cap.n_samples, [c for c in cap.channels if c.name not in gone])
    pre = methods.get("preclean", None)       # none of the engine's own: the lines as captured
    if pre is not None:
        cap = pre(cap)
    ext = _external_plugins()
    # a protocol added from outside runs where its input is made: on clock and data, or on one NRZ line
    SYNC = SYNC_PROTOCOLS | {p.name for p in ext if any(k.startswith("frames") for k in p.consumes)}
    ASYNC = ASYNC_PROTOCOLS | {p.name for p in ext if set(p.consumes) & {"nrzbits", "chars"}}
    t0 = time.perf_counter()
    from .survey import survey as _survey
    tx = classify(cap, _survey(cap, asyncs=not allowed or bool(allowed & ASYNC)))
    t["classify"] = time.perf_counter() - t0
    c = Ctx(cap, tx, tx.survey)
    by_type: dict[str, list] = {}
    for p in PLUGINS + ext:
        if allowed and p.name not in allowed:
            continue
        for k in p.consumes:
            by_type.setdefault(k, []).append(p)
    async_pins = {pn for pn, i in pin_hint.items() if i.get("protocol") in ASYNC | PULSE_PROTOCOLS}
    sync_pins = {pn for pn, i in pin_hint.items() if i.get("protocol") in SYNC}

    def group_ok(g) -> bool:
        pins = {g.clock, *g.data, *([g.select] if g.select else [])}
        if pins & async_pins:
            return False
        for pn, i in pin_hint.items():
            role = SYNC_ROLES.get(i.get("protocol", ""), {}).get(i.get("role", ""))
            if role == "clock" and pn != g.clock and pn in pins:
                return False
            if role == "clock" and g.clock in pin_hint and SYNC_ROLES.get(pin_hint[g.clock].get("protocol", ""), {}).get(pin_hint[g.clock].get("role", "")) != "clock":
                return False
            if role == "select" and pn in pins and pn != g.select:
                return False
        return True
    roots: list[Node] = []
    runs = 0
    t0 = time.perf_counter()
    seen = set()
    gv_memo: dict = {}          # the glitch views' shared work, this analysis only
    run_sync = not allowed or bool(allowed & SYNC)
    groups = [*tx.groups, *_hinted_groups(pin_hint, c.sv, tx.groups, (hints or {}).get("buses"))]
    for g in groups:        # (groups added on the way: an SPI's data lines without the one least held, below)
        if g.kind != "sync" or not run_sync or not group_ok(g):
            continue
        role_view = getattr(g, "role_view", None)
        key = (g.clock, g.data, g.select, id(g) if role_view is not None else None)
        if key in seen:
            continue
        seen.add(key)
        # (a group of lines an SPI reading's frames found, read in their roles' views only: _spi_role_groups)
        views = [(role_view, "role")] if role_view is not None else list(glitch_views(cap, c.sv, g, gv_memo))
        # I2C reads the lines as an I2C input sees them (its spike filter, its hysteresis: timing.i2c_input), the
        # only reading such a device makes of them; the other plugins the views above
        i2c_view, i2c_only = None, False
        # (I2C's lines idle high, pulled up, and SCL changes twice a bit where SDA changes once at most: a group of a
        # line at rest low, or of a "SDA" changing more than twice as often as its "SCL", as they are and as they
        # settle, is read by the other plugins only; the Rust core's i2c::candidates)
        i2c_lines = (not g.select and len(g.data) == 1
                     and (all(i2c_rests_high(cap, c.sv, p) for p in (g.clock, g.data[0]))
                          or i2c_rest_together(cap, g.clock, g.data[0]))
                     and not i2c_fewer_clock(cap, g.clock, g.data[0]))
        if i2c_lines and any(p.name == "i2c" for p in by_type.get("frames.startstop", [])):
            hint = {**_given(settings, "i2c", [g.clock, g.data[0]]), **pin_hint.get(g.clock, {})}
            spike = float(hint.get("spike_max_s") or timing.I2C_SPIKE_S)       # a check's spike_max_s
            iv, changed = timing.i2c_input(cap, g.clock, g.data[0], spike, freq_hz=hint.get("freq_hz"))
            # (again on its own output while that changes something: two bounces at an edge leave a pulse the first
            # pass's spike filter takes only once the burst beside it is one change; 2026-11-21, synth-mixed-146 at
            # bounce 0.5: length fit 0.3 after one pass, 1.0 after two)
            for _ in range(I2C_INPUT_PASSES - 1):
                if not changed:
                    break
                iv2, more = timing.i2c_input(iv, g.clock, g.data[0], spike, freq_hz=hint.get("freq_hz"))
                if not more:
                    break
                iv = iv2
            if changed:
                i2c_view = iv
                views.append((iv, "i2c_input"))
            # at a rate that shows t_SP (2 samples or more in it) the input view is the whole reading: no view with
            # short pulses dropped by width (it would drop clocks clipped short, and restored ones); slower, the
            # views as for any clocked bus
            i2c_only = spike * float(cap.rate) >= 2
            # and each change's bounces merged at its first change, where the clock is slow enough for it
            settled = None if i2c_only else i2c_settled_view(cap, g, gv_memo)
            if settled is not None:
                views.append((settled, "i2c_settled"))
            # and SDA's changes in the sample SCL rises taken as before it
            together = None if i2c_only else i2c_together_view(cap, g)
            if together is not None:
                views.append((together, "i2c_together"))
        # the edges the lines say in any view (a view with its short pulses left out may say the other), and the one
        # the spec (or a long capture's first piece) gives: every view read on each, so that the same reading is
        # there whatever the view (a piece of a long capture reads as the whole does)
        edges = []
        for view_cap, _ in views:
            edges += [e for e in typed.sample_edge_for(view_cap, g.clock, g.data) if e not in edges]
        # (SDA moving with SCL's rises looks like data for its falls: I2C's own edge there)
        if any(k == "i2c_together" for _, k in views) and "rise" not in edges:
            edges.append("rise")
        # (and an SPI's mode the hints give its clock: its edge read whatever the lines say, the other one's readings
        # left out below)
        sg = spi_given(_given(settings, "spi", [g.clock]))
        want = pin_hint.get(g.clock, {}).get("sample_edge") or sg.get("edge")
        # (the select's active level the hints give it, or its bus; the bits of the bus's words: the select's frames
        # and the SPI's words read under them, typed.frames_select and the declared reading)
        cs_active = spi_given(_given(settings, "spi", [g.select])).get("cs_active", sg.get("cs_active")) \
            if g.select else None
        if cs_active is None and role_view is not None:
            cs_active = getattr(g, "role_cs_active", None)
        if want in ("rise", "fall") and want not in edges:
            edges.append(want)
        # a clock given as a protocol (a check's or a spec's pins) is read on that protocol's own edge too, whatever
        # the lines suggest: a device that moves SDA well before SCL's rise looks like data on the falling edge
        given = pin_hint.get(g.clock, {}).get("protocol")
        for p in (p for ps in by_type.values() for p in ps if p.name == given):
            own = getattr(p, "edge", None)
            if own in ("rise", "fall") and own not in edges:
                edges.append(own)
        # the width views first; a group they read under REBUILD_BELOW is read on its rebuilt views as well
        start, queue, qi, rebuilt = len(roots), list(views), 0, False
        while True:
            if qi >= len(queue):
                if rebuilt:
                    # a rebuilt view's reading is kept only where it reads the group better than the width views
                    # did: one as good, a word or two otherwise, is a rival to theirs and leaves it ambiguous
                    # (and of them the best one per set of roles: two edges read on one rebuilt clock tie, a bit apart)
                    keep: dict = {}
                    for n in roots[mid:]:
                        r = (n.analyzer, tuple(sorted(n.roles.items())))
                        if n.total > best and (r not in keep or n.total > keep[r].total):
                            keep[r] = n
                    roots[mid:] = list(keep.values())
                    break
                best = max((n.total for n in roots[start:]), default=0.0)
                if best >= REBUILD_BELOW or role_view is not None:
                    break
                rebuilt, mid = True, len(roots)
                more = list(rebuilt_views(cap, c.sv, g, gv_memo))
                for view_cap, _ in more:
                    edges += [e for e in typed.sample_edge_for(view_cap, g.clock, g.data) if e not in edges]
                queue += more
                continue
            view_cap, k = queue[qi]
            qi += 1
            for edge in edges:
                if role_view is not None and edge != getattr(g, "role_edge", edge):
                    continue
                sb = typed.sync_bits(view_cap, c.sv, g.clock, g.data, g.select, edge)
                sb.deglitched = k
                sb.view = view_cap
                if cs_active is not None:
                    sb.cs_active = cs_active
                if "word_bits" in sg:
                    sb.words_given = {"spi": sg["word_bits"]}
                streams = []
                if g.select:
                    framed = methods.get("select_frames", typed.frames_select)(view_cap, c.sv, sb)
                    streams.append(("frames.select", framed))
                    if "word_bits" not in sg and len(g.data) == 1 and nine_bits(framed):
                        sb.words_given = {"spi": 9}
                else:
                    # gap threshold is undecidable here (a slow clock with short idle
                    # gaps between frames): both views are siblings, deduplicated
                    g3, g18 = typed.frames_gap(sb, n=view_cap.n_samples), typed.frames_gap(sb, 1.8, view_cap.n_samples)
                    streams.append(("frames.gap", g3))
                    if len(g18.bounds) != len(g3.bounds):
                        streams.append(("frames.gap", g18))
                    # (and less than a clock after each byte of many: a controller that sends word by word)
                    rests = typed.frames_gap(sb, BYTE_REST, view_cap.n_samples)
                    lens = rests.bounds[:, 1] - rests.bounds[:, 0]
                    if len(lens) >= BYTES_REST and len(lens) > len(g18.bounds) \
                            and not (lens % 8).any() and np.mean(lens == 8) >= 0.9:
                        streams.append(("frames.gap", rests))
                    streams.append(("frames.startstop", typed.frames_startstop(view_cap, sb)))
                for kind, fr in streams:
                    for p in by_type.get(kind, []):
                        # where t_SP shows, I2C reads its input view (timing.i2c_input) or, when that changed
                        # nothing, the lines as they are: never a view with short pulses dropped by width, which would
                        # drop clocks clipped short and restored ones; slower, the views as for any clocked bus too
                        # (a sample is longer than the spike filter: a pulse of one is crosstalk as much as a clipped
                        # clock, and the input view keeps it). The other plugins every view but I2C's
                        if p.name == "i2c" and i2c_only and k != ("i2c_input" if i2c_view is not None else 0):
                            continue
                        if p.name != "i2c" and k in ("i2c_input", "i2c_settled", "i2c_together"):
                            continue
                        if p.name == "i2c" and not i2c_lines:
                            continue
                        if role_view is not None and p.name != "spi":
                            continue
                        runs += 1
                        got = p.run(c, fr if getattr(p, "open_tail", False) else fr.closed(), g)
                        # (no reading with a data line its frames read as none: spi_flat_data)
                        if p.name == "spi" and role_view is None \
                                and spi_flat_data(cap, fr.source.t, fr.bounds, g.data):
                            got = []
                        if p.name == "spi" and view_cap is not cap:
                            _spi_data_kept(got, cap, view_cap, g.data)
                            _spi_select_kept(got, cap, view_cap, g.select)
                        if p.name == "spi" and len(g.data) >= 3:
                            _spi_without_unheld(got, g, groups)
                        if p.name == "spi":
                            for n in got:
                                n.layers = {"bits": fr.source, "frames": typed.spi_frames(fr)}
                            if role_view is not None:
                                _spi_role_scores(got, g, cap)
                            else:
                                _spi_role_groups(got, g, view_cap, cap, groups)
                        for n in got:
                            # the engine keeps the typed inputs (references) for
                            # consumers that want intermediate layers (GUI)
                            n.layers = {"bits": fr.source, "frames": typed.spi_frames(fr) if p.name == "spi" else fr}
                            roots.append(n)
    # (an I2C's transactions are clocked in nines as well: no display's on its clock)
    i2c_clocks = {n.roles.get("scl") for n in roots if n.analyzer == "i2c" and n.total >= OWN_TIMING_SURE}
    roots = [n for n in roots if not (n.analyzer == "spi" and n.params.get("dc") and n.roles.get("clk") in i2c_clocks
                                      and "word_bits" not in spi_given(_given(settings, "spi", [n.roles["clk"]])))]
    roots = _role_best(_role_owned(roots, cap))
    if run_sync and (not allowed or "i2c" in allowed):
        roots += _i2c_clock_stopped(cap, c.sv, hints, group_ok, roots)
    t["sync"] = time.perf_counter() - t0
    t0 = time.perf_counter()
    run_async = not allowed or bool(allowed & ASYNC)
    run_pulse = not allowed or bool(allowed & PULSE_PROTOCOLS)
    # the lines a clocked reading takes, read well (an RVSWD's DIO): a line only keeping to some clock
    # (an S/PDIF or 1-Wire line beside an LED string, a clock to the survey) is still tried by the pulse readers
    bus_read = {p for n in roots if n.total >= DATA_OF_BUS_READ
                for p in n.roles.values() if isinstance(p, str)}
    for g in tx.groups:
        if g.kind != "single" or g.pin in sync_pins:
            continue
        pc = tx.pins[g.pin]
        # the pulse-width protocols read any lone line (an LED chain or a carrier looks like a clock to the survey)
        # but a bus's clock (another line keeps to it as data) is none of them, unless a hint names it
        # (nor a bus's data line: an RVSWD's DIO tried as CEC, S/PDIF, USB PD ... took 2.4 s of a LinkE write)
        if (run_pulse and pin_hint.get(g.pin, {}).get("protocol") not in ASYNC
                and (pin_hint.get(g.pin, {}).get("protocol")
                     or not (_clocks_a_bus(c.sv, g.pin)
                             or (g.pin in bus_read and _data_of_a_bus(c.sv, cap.channel(g.pin)))))):
            ch0 = cap.channel(g.pin)
            for ch, k in _line_views(ch0, cap.n_samples):
                for p in by_type.get("line", []):
                    runs += 1
                    for n in p.run(c, ch, g):
                        if k:
                            n.params["deglitch"] = k
                        roots.append(n)
        if (not ({"data", "sparse"} & set(pc.candidates)) and g.pin not in async_pins
                and not (run_async and _maybe_async(cap, c.sv, g.pin))):
            # (a DMX512 line of slots of one value is a train of like pulses to the survey: a "clock")
            if run_async and not _clocks_a_bus(c.sv, g.pin):
                runs += dmx_at_rate(c, cap, g.pin, 0, None, by_type, roots)
            continue
        hinted = pin_hint.get(g.pin, {})
        if hinted.get("protocol") in ASYNC and not run_pulse:
            pass
        want_pulse = run_pulse and hinted.get("protocol") not in ASYNC
        ps = typed.pulse_symbols(cap, c.sv, g.pin) if want_pulse and ("pulse" in pc.candidates or "data" in pc.candidates) else None
        if ps is not None:
            for p in by_type.get("pulses", []):
                runs += 1
                for n in p.run(c, ps, g):
                    n.layers = {"pulses": ps}
                    roots.append(n)
        if not run_async or hinted.get("protocol") in PULSE_PROTOCOLS:
            continue
        if not hinted.get("protocol") and _clocks_a_bus(c.sv, g.pin, CLOCKS_A_BUS_ASYNC):
            continue            # a clock other lines keep to as data: a bus's clock, not a UART line (not tried)
        # the line's UART settings the hints give (its idle level, character, stop bits, baud): read under them only
        ug = uart_given(_given(settings, "uart", [g.pin]))
        baud = ug.get("baud") or hinted.get("baud")
        # (and CAN's bit rate, read at it as a UART's baud: the line's bits for the CAN readers at that bit time)
        if not baud and (br := can_bitrate(_given(settings, "can", [g.pin]))):
            baud = br
            ug = {**ug, "can_bitrate": br}
        for view_cap, k in single_views(cap, c.sv, g.pin):
            if baud:
                # a given baud rate replaces rate segmentation and unit estimation
                rb = typed.RateBlocks(g.pin, ug.get("idle", c.sv.features[g.pin].idle_level),
                                      [(0, cap.n_samples, cap.rate / baud)])
            elif "idle" in ug:
                rb = typed.rate_blocks(view_cap, c.sv, g.pin, idle=ug["idle"], least=k)
            else:
                rb = typed.rate_blocks(view_cap, c.sv, g.pin, least=k)
            if not rb.blocks:
                continue
            rb.given = ug or None
            n0 = len(roots)
            runs += _async_at(c, view_cap, g, k, rb, by_type, roots)
            framing = [float(n.metrics.get("framing_rate", 0.0)) for n in roots[n0:] if n.analyzer == "uart"]
            chars = [x for n in roots[n0:] if n.analyzer == "uart" for _, _, x in n.layers["chars"] if x is not None]
            poor = max(framing, default=0.0) < UART_OTHER_IDLE
            in_stream = False
            if ("idle" not in ug
                    and (not baud and poor and _rests_at(view_cap, g.pin, 1 - rb.idle, rb)
                         or _upside_down(view_cap, g.pin, rb, chars)
                         or (in_stream := poor and _rests_nowhere(view_cap, g.pin, rb)))):
                # the idle level the survey took is the line's level most of the time: a line undriven between
                # transmissions (RS-485 floating low, sigrok-dumps' wizmodbus) rests at the other between its
                # characters; where its characters frame poorly, read under the other too (the checks choose)
                rb2 = typed.RateBlocks(g.pin, 1 - rb.idle, rb.blocks) if baud else \
                    typed.rate_blocks(view_cap, c.sv, g.pin, idle=1 - rb.idle, least=k)
                if rb2.blocks:
                    rb2.given = ug or None
                    n1 = len(roots)
                    runs += _async_at(c, view_cap, g, k, rb2, by_type, roots)
                    if in_stream and _uarts(roots[n1:])[0] < UART_IN_STREAM:
                        del roots[n1:]
                    _drop_upside_down(roots, n0, n1)
            if not baud:
                runs += dmx_at_rate(c, view_cap, g.pin, k, rb, by_type, roots)
            # the line with its bits evened out, where its changes one way come late by a tenth of a bit or more
            # (at the other idle level too, where its characters look read upside down)
            first = None                                 # (where the first idle's readings began)
            for idle in (rb.idle, 1 - rb.idle):
                got = _straightened(c, view_cap, g.pin, idle, cap.rate / baud if baud else None)
                if got is None:
                    break
                c3, view3, share = got
                rb3 = typed.RateBlocks(g.pin, idle, rb.blocks) if baud else \
                    typed.rate_blocks(view3, c3.sv, g.pin, idle=idle)
                if not rb3.blocks:
                    break
                rb3.given = ug or None
                n0 = len(roots)
                runs += _async_at(c3, view3, g, k, rb3, by_type, roots)
                for n in roots[n0:]:
                    n.metrics["uneven"] = share
                chars = [x for n in roots[n0:] if n.analyzer == "uart" for _, _, x in n.layers["chars"]
                         if x is not None]
                if first is not None:
                    _drop_upside_down(roots, first, n0)
                    break
                first = n0
                if "idle" in ug or not _upside_down(view3, g.pin, rb3, chars):
                    break
    t["async"] = time.perf_counter() - t0
    # USB low / full speed: two lines changing together, opposite at rest (a differential pair)
    if run_async:
        from .usb import UsbPlugin, usb_pair
        from .wiegand import WiegandPlugin
        usb, wiegand = UsbPlugin(), WiegandPlugin()
        names = [ch.name for ch in cap.channels if len(ch.edges) >= 16]
        for i, a in enumerate(names):
            for b in names[i + 1:]:
                for vcap, k in _pair_views(cap, a, b):
                    vc = c if vcap is cap else Ctx(vcap, c.tx, c.sv)
                    if usb_pair(vcap.channel(a), vcap.channel(b), vcap.n_samples, vcap.rate):
                        runs += 1
                        got = usb.run(vc, a, b)
                    elif vcap.channel(a).initial == 1 and vcap.channel(b).initial == 1:
                        runs += 1
                        got = wiegand.run(vc, a, b)
                    else:
                        got = []
                    for n in got:
                        if k:
                            n.params["deglitch"] = k
                        roots.append(n)
    # a keyboard's or a mouse's port: two lines resting high, the clock changing more
    if run_sync and (not allowed or "ps2" in allowed):
        from .ps2 import Ps2Plugin
        names = [ch.name for ch in cap.channels if ch.initial == 1 and len(ch.edges) >= 4]
        for a in names:
            for b in names:
                if a == b:
                    continue
                best = None
                for vcap, k in _pair_views(cap, a, b):
                    if len(vcap.channel(a).edges) < max(22, len(vcap.channel(b).edges)):
                        continue
                    runs += 1
                    for n in Ps2Plugin().run(c if vcap is cap else Ctx(vcap, c.tx, c.sv), a, b):
                        if k:
                            n.params["deglitch"] = k
                        if best is None or n.total > best.total:
                            best = n
                roots += [best] if best is not None else []
    # a load cell's converter: a clock resting low in groups of 25 to 27, and its data line
    if run_sync and (not allowed or "hx711" in allowed):
        from .hx711 import Hx711Plugin, clocks_so, together
        plugin = Hx711Plugin()
        for a in [ch.name for ch in cap.channels if len(ch.edges) >= 50]:
            of = []
            for b in [ch.name for ch in cap.channels if ch.name != a and len(ch.edges) >= 2]:
                best = None
                for vcap, k in _pair_views(cap, a, b):
                    if not clocks_so(vcap.channel(a), float(vcap.rate)):
                        continue
                    runs += 1
                    for n in plugin.run(c if vcap is cap else Ctx(vcap, c.tx, c.sv), a, b):
                        if k:
                            n.params["deglitch"] = k
                        if best is None or n.total > best.total:
                            best = n
                # (a bus of one of a clock's lines alone, where the hints name it)
                if best is not None and _hint_keeps(best.analyzer, {a, b}, *_refused(hints)):
                    of.append(best)
            # (the lines of one clock together, but where the hints name a bus of some of them: those, and the others)
            named = [set(b["pins"].values()) for b in (hints or {}).get("buses") or []
                     if b.get("protocol") == "hx711" and (b.get("pins") or {}).get("clk") == a]
            bus = {n.roles["data"]: next((i for i, s in enumerate(named) if n.roles["data"] in s), -1) for n in of}
            for i in sorted(set(bus.values())):
                roots += together([n for n in of if bus[n.roles["data"]] == i])
    # an EEPROM on a clock with its select, high around each command
    if run_sync and (not allowed or "microwire" in allowed):
        from . import microwire
        roots += microwire.nodes(cap)
    # a character display on four data lines, RS and E
    if run_sync and (not allowed or "hd44780" in allowed):
        from . import lcdbus
        roots += lcdbus.nodes(cap, hints)
    # a display on eight data lines, WR and D/C
    if run_sync and (not allowed or "lcd8080" in allowed):
        from . import lcd8080
        roots += lcd8080.nodes(cap, hints)
    # a bus of eight lines or more that a clock takes together
    if run_sync and (not allowed or "parallel" in allowed):
        from . import parallel
        strobe = {"lcd8080": "wr", "hd44780": "e"}
        taken = {n.roles[strobe[n.analyzer]] for n in roots if n.analyzer in strobe}
        roots += parallel.nodes(cap, hints, taken)
    # readings refused by the hints ("reject": that protocol on exactly those lines, a viewer's "not this") and lines
    # named one bus ("groups": a reading takes all its lines from inside a group or none)
    rejects, groups = _refused(hints)
    if rejects or groups:
        roots = [n for n in roots if _hint_keeps(n.analyzer, set(n.roles.values()), rejects, groups)]
    # and the settings they give (a UART's character, an SPI's mode, CAN's bitrate: readings of others left out; an
    # SPI's bit order: its words read so)
    if settings:
        roots = [n for n in roots if setting_keeps(n.analyzer, n.roles, n.params, settings)]
        for n in roots:
            if n.analyzer == "spi" and lsb_first(settings, n.roles):
                n.params["bit_order"] = "lsb"
            if n.analyzer == "i2c" and i2c_ten_bit(settings, n.roles):
                n.params["addr_bits"] = 10
    # the readers of a line's own timing, each reading checked (presence pulses, CRC, parity, fixed framing, inverse
    # bytes): a line one of them reads surely (OWN_TIMING_SURE) carries that protocol, and a generic reading using it
    # (a UART of a 1-Wire line's slots, an I2C or SPI taking it as data beside some clock) is left out (the Rust
    # core's candidates_of `taken`: a 1-Wire line through bounces at 1 MS/s read as a UART of 13-bit characters
    # beside its 1-Wire reading of 0.86, rust plan notes §70)
    taken = {p for n in roots if n.analyzer in OWN_TIMING and n.total >= OWN_TIMING_SURE
             for p in n.roles.values() if isinstance(p, str)}
    if taken:
        roots = [n for n in roots if not (n.analyzer in GENERIC_READERS
                                          and any(p in taken for p in n.roles.values() if isinstance(p, str)))]
    # an I2C bus's own evidence beyond its frames: a real bus talks to few addresses, repeatedly, acknowledged
    # (i2c_addresses); it lifts a weak reading before the claims are chosen. The upper stage (upper layers, a UART
    # pair's exchanges, device packs, SD on SPI, RISC-V's DM, protocols of others) reads the claims chosen here,
    # apart from this engine (wireskein._upper, wireskein._engines)
    # (a bus the hints say addresses with 10 bits counts its targets so: a target's two address bytes one address, not
    # the 11110xx0 every 10-bit target shares; the Rust core's the same)
    for n in roots:
        if n.analyzer == "i2c" and n.output is not None:
            d = i2c_addresses(ten_bit_items(n.output.items) if n.params.get("addr_bits") == 10 else n.output.items)
            if d is not None:
                n.metrics["addresses"] = round(d, 4)
                n.total = n.layer_score + 0.5 * (1 - n.layer_score) * d * n.layer_score
    # and an SPI bus's with no select: a line of no other use that pulses once between every two of its transfers, a
    # shift register's latch, says where they end as a select does
    for n in roots:
        if n.analyzer == "spi" and "cs" not in n.roles and n.output is not None:
            clk, own = cap.channel(n.roles["clk"]), set(n.roles.values())
            if any(beside.latched(c, clk) for c in cap.channels if c.name not in own):
                n.metrics["latched"] = True
                n.total = max(n.total, n.layer_score + 0.5 * (1 - n.layer_score) * n.layer_score)
    t0 = time.perf_counter()
    # unknown-sync only explains what no known protocol explains better: a
    # free-running clock "sampling" a known bus's pins must not win by pin count
    known = [n for n in roots if n.analyzer != "sync_unknown" and n.output is not None]
    # and a known protocol reading the very lines in frames whose fixed fields hold (PS/2's start, parity and stop:
    # 9 frames of 11 bits, 27 bits checked) is that unknown bus with its structure, no rival to it however near
    # (both held by the same pair's keeping: 2026-11-21, synth-protocols-187 at 0.884 beside 0.895)
    sure = [k for k in known if k.metrics.get("bit_coverage", 0) >= SCAN_COVER
            and k.metrics.get("evidence_bits", 0) >= UNKNOWN_EVIDENCE]
    # and an unknown reading of more lines, a known one's among them on its clock, whose frames that one reads with
    # its lengths and checks holding (an I2C's 37-clock transactions, a GPIO expander's outputs that change once a
    # write taken as more data lines: sigrok-dumps' mcp23017 captures, unknown 0.9 beside I2C 0.72)
    words_sure = [k for k in known if k.metrics.get("length_fit", 0) >= UNKNOWN_FIT and k.metrics.get("check_rate", 0)
                  >= UNKNOWN_FIT and k.metrics.get("frames", 0) >= 4 and k.total >= UNKNOWN_KNOWN_MIN]

    def _clock_of(x):
        return x.roles.get("clk") or next(iter(x.roles.values()), None)
    roots_pack = [n for n in roots if n.analyzer != "sync_unknown" or not (
        any(k.total >= n.total and set(k.roles.values()) & set(n.roles.values()) for k in known)
        or any(k.total >= n.total - SCAN_BELOW and set(k.roles.values()) == set(n.roles.values()) for k in sure)
        or any(_clock_of(k) == n.roles.get("clk") and set(k.roles.values()) <= set(n.roles.values())
               for k in words_sure))]
    # an SPI reading of the very bits a declared protocol of fixed fields reads (the same clock, edge and data lines:
    # MDIO's frames are 64 bits, 8 SPI words) is the same reading without its structure, no rival to it
    framed = [n for n in roots_pack if n.output is not None and n.metrics.get("bit_coverage", 0) >= SCAN_COVER
              and n.metrics.get("evidence_bits", 0) >= SCAN_EVIDENCE and "sample_edge" in n.params]
    if framed:
        def same_bits(sp, k):
            r = list(k.roles.values())
            # (or those bits and other lines beside: a free clock's line taken as a second SPI data line by a spike's
            # chance keeping, 2026-11-21, synth-protomix-45: the SPI reading holds MDIO's frames and a line no frame needs)
            # (on either edge: the other edge's reading of the same lines is garbage the declared frames explain)
            return (sp.roles.get("clk") == r[0] and {v for kk, v in sp.roles.items() if kk.startswith("data")} >= set(r[1:])
                    and k.total >= sp.total - SCAN_BELOW)
        roots_pack = [n for n in roots_pack if n.analyzer != "spi" or "cs" in n.roles
                      or not any(same_bits(n, k) for k in framed)]
    # an SPI of the two lines that an I2C reads surely, alone or with a third as its select, is no rival of it: its
    # STARTs and STOPs change the data while the clock is high, as no SPI does, and a line that marks the exchange (a
    # trigger's) is around its clocks whatever they are, eight at a time once in eight (the Rust core's `choose`)
    # (either of them taken for the clock)
    buses = [{n.roles.get("scl"), n.roles.get("sda")} for n in roots_pack
             if n.analyzer == "i2c" and n.total >= I2C_SURE]
    roots_pack = [n for n in roots_pack if not (n.analyzer == "spi" and len(n.roles) == 2 + ("cs" in n.roles)
                                                and {n.roles.get("clk"), n.roles.get("data0")} in buses)]
    roots_pack = _whole_readings(roots_pack, tx.survey, cap)
    roots_pack += shared_buses(roots_pack, tx.survey, cap)
    twins = twin_lines(cap)
    exps = explanations(roots_pack, value)
    claims = []
    if exps:
        best_score, best = exps[0]
        for n in best:
            if getattr(n, "members", None):
                # one bus of several targets: a claim per target, on the bus's lines and its own select
                alt = explanations(roots_pack, value, top=1, exclude=lambda r, n=n: r is n)
                alt_score, alt_set = alt[0] if alt else (0.0, [])
                margin = (best_score - alt_score) / max(1, changed_channels(best, alt_set))
                ru = max((r for r in alt_set if set(n.roles.values()) & set(r.roles.values())),
                         key=lambda r: r.total, default=None)
                # the lines are the bus's whoever is selected: its strongest target says they are SPI, and what a
                # target's own claim asks besides is whether its line is a select of that bus - chosen above as one
                # of the selects that never overlap and hold the bursts between them (its own select_boundary counts
                # the other targets' transfers against it), its frames whole words. A target of one short transfer
                # is not left to its own few words (spimulti: a target of 3 bytes ambiguous beside one confirmed)
                bus_sure = max(a for _, a in n.members)
                for m, adj in n.members:
                    adj = max(adj, bus_sure * float(m.metrics.get("length_fit", 0)))
                    # (a target's own reading outside the bus is no rival of it: the lower bars over a rival are for a
                    # reading that beat another one - the target read without its select had its reading on the same
                    # lines alone as its rival and was confirmed at 0.71 over it, spimulti-473 + xtalk:0.3, rust plan
                    # notes §94; the non-member claims leave their equivalents out of the alternative likewise)
                    rm = max((r for r in alt_set if set(n.roles.values()) & set(r.roles.values())
                              and not equivalent(r, m, twins)), key=lambda r: r.total, default=None)
                    v = _verdict(adj, margin, rm is not None)
                    claims.append(Claim(m.analyzer, dict(m.roles), dict(m.params), adj, margin, v, m, ru,
                                        bus=n.params["bus"]))
                continue
            alt = explanations(roots_pack, value, top=1, exclude=lambda r, n=n: equivalent(r, n, twins))
            alt_score, alt_set = alt[0] if alt else (0.0, [])
            margin = (best_score - alt_score) / max(1, changed_channels(best, alt_set))
            chans = set(n.roles.values())
            ru = max((r for r in alt_set if chans & set(r.roles.values())), key=lambda r: r.total, default=None)
            v = _verdict(n.total, margin, ru is not None)
            if n.analyzer == "sync_unknown":
                v = "unknown-sync"
            held = n.analyzer == "spi" and "cs" not in n.roles and n.roles.get("clk") in tx.survey.select_ambiguous
            if v == "confirmed" and held:
                v = "likely"            # selects are there but which lines are open: the bus without them is not sure
            claims.append(Claim(n.analyzer, dict(n.roles), dict(n.params), n.total, margin, v, n, ru, held=held))
    t["pack"] = time.perf_counter() - t0
    res = StagedResult(roots, exps, claims, t, tx.survey.features, tx, runs)
    res.relations = []
    return res

